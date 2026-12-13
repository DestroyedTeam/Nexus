//! `nexus-policy`: Five-layer zero-trust same-UID defense:
//! - macOS `LOCAL_PEERTOKEN` (`audit_token_t`) + `(pid, start_time)` ancestry + `e_tdev` TTY verification
//! - `codex-rs`-inspired macOS Seatbelt SBPL compiler (`/usr/bin/sandbox-exec`)
//! - L0 / L1 / L2 policy state machine (`ERR_L2_FORBIDDEN_HARD_INTERCEPT`)
//! - Chained `HMAC-SHA256` security audit log (`K_audit_hmac`)

pub mod audit;
pub mod engine;
pub mod peer_auth;
pub mod permissions;
pub mod roots;
pub mod seatbelt;

pub use audit::{
    AuditChainEntry, AuditSink, GENESIS_AUDIT_HMAC, HmacAuditChain, verify_entries_with_key,
};
pub use engine::{
    ERR_AGENT_PRIVILEGE_DENIED, ERR_L2_FORBIDDEN_HARD_INTERCEPT, PolicyEngine, PolicyPatchOutcome,
};
pub use peer_auth::{
    AgentProcessRegistry, ProcessIdentity, ProcessNodeInfo, VerifiedPeerCredentials,
    inspect_process_node, walk_process_ancestry,
};
pub use permissions::{
    PermissionContext, PermissionVerdict, SessionApprovalCache, ToolMutationClass,
    approval_cache_key, classify_computer_use, classify_tool, evaluate_tool_permission, glob_match,
    is_read_only_shell_command, match_permission_rule, parse_permission_mode, parse_pty_command,
    scoped_approval_cache_key, tool_argument_text,
};
pub use roots::{
    ApprovalPolicy, L2TrustAnchor, PathPolicy, PathPolicyDenial, SandboxEscalationRequest,
    SandboxMode, expand_tilde, match_structured_command_blacklist, parse_sandbox_escalation,
    parse_sandbox_mode,
};
pub use seatbelt::{
    CompiledSeatbeltInvocation, SANDBOX_EXEC_PATH, SeatbeltCompiler, SeatbeltConfig,
    canonicalize_allowing_missing,
};

use nexus_types::{ApprovalId, CallerOrigin};
use nexus_vault::VaultError;
use thiserror::Error;

pub const CRATE_NAME: &str = "nexus-policy";

#[derive(Debug, Error)]
pub enum PolicyError {
    #[error("peer authentication failed: {0}")]
    PeerAuthFailed(String),

    #[error("privilege violation: caller {origin:?} forbidden from '{action}'")]
    PrivilegeViolation {
        origin: CallerOrigin,
        action: String,
    },

    #[error("Seatbelt sandbox error: {0}")]
    SeatbeltError(String),

    #[error("audit chain tampered at seq {seq}: {reason}")]
    AuditChainTampered { seq: u64, reason: String },

    #[error("audit persistence failed: {0}")]
    AuditPersistenceFailed(String),

    #[error("approval not found or already resolved: {0}")]
    ApprovalNotFound(ApprovalId),

    #[error("vault error: {0}")]
    Vault(#[from] VaultError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_types::{ApprovalDecision, ConfigPatchOp, SessionId};
    use nexus_vault::{InMemoryKeyProvider, NexusVault};
    use serde_json::json;
    use std::fs;
    use std::os::unix::net::UnixListener;
    use std::process::Command;
    use std::sync::Arc;
    use tempfile::TempDir;

    #[test]
    fn attack_a3_and_a5_local_peertoken_catches_nested_agent_subprocess_spoofing_human() {
        let tmp = TempDir::new().unwrap();
        let sock_path = tmp.path().join("ui.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let registry = AgentProcessRegistry::new();

        // 1. Direct connection from un-registered human process -> VerifiedHumanSurface
        let sock_clone = sock_path.clone();
        let client_handle =
            std::thread::spawn(move || std::os::unix::net::UnixStream::connect(sock_clone).unwrap());
        let (server_stream, _) = listener.accept().unwrap();
        let _client = client_handle.join().unwrap();

        let creds = registry.authenticate_unix_peer(&server_stream, None).unwrap();
        assert_eq!(creds.origin, CallerOrigin::VerifiedHumanSurface);
        assert_eq!(creds.pid, std::process::id());

        // 2. Attack A3/A5: Spawn an Agent bash subtree (`sh -> sh -> python3` connecting to ui.sock)
        // Register the outer `sh` PID as an Agent subtree root, then verify its grandchild `python3`
        // connecting over UDS is caught by kernel LOCAL_PEERTOKEN + ancestry walk as AgentSubprocess!
        let py_script = format!(
            "import socket, time; s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.connect({:?}); time.sleep(0.2); s.close()",
            sock_path.to_str().unwrap()
        );
        let mut agent_shell = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!(
                "sleep 0.08; /bin/sh -c 'python3 -c \"{}\"'",
                py_script.replace('"', "\\\"")
            ))
            .spawn()
            .unwrap();

        // Register outer shell immediately as spawned by nexus-pty-shim
        registry.register_agent_root_pid(agent_shell.id()).unwrap();

        let (spoof_stream, _) = listener.accept().unwrap();
        let spoof_creds = registry.authenticate_unix_peer(&spoof_stream, None).unwrap();
        let _ = agent_shell.wait();

        assert_eq!(
            spoof_creds.origin,
            CallerOrigin::AgentSubprocess,
            "grandchild python3 spawned inside bash MUST be demoted to AgentSubprocess!"
        );
    }

    #[test]
    fn attack_a4_and_gt06_real_macos_seatbelt_blocks_ui_sock_vault_git_nexus_and_ssh_probe() {
        let tmp = TempDir::new_in("/tmp").unwrap();
        let ws = tmp.path().join("workspace");
        let git_dir = ws.join(".git");
        let nexus_dir = ws.join(".nexus");
        let data_dir = tmp.path().join("nexus_data");
        fs::create_dir_all(&git_dir).unwrap();
        fs::create_dir_all(&nexus_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();

        let git_config = git_dir.join("config");
        fs::write(&git_config, "[core]\nrepositoryformatversion = 0\n").unwrap();
        let nexus_rules = nexus_dir.join("rules.toml");
        fs::write(&nexus_rules, "locked = true\n").unwrap();

        let ui_sock = data_dir.join("nexusd-ui.sock");
        let agent_sock = data_dir.join("nexusd-agent.sock");
        let vault_cfg = data_dir.join("vault.nxcfg");
        fs::write(&vault_cfg, b"NXV2_SECRET_CIPHERTEXT").unwrap();

        let mock_ssh_probe = tmp.path().join(".mock_ssh_id");
        fs::write(&mock_ssh_probe, "PRIVATE KEY CANARY").unwrap();

        let ui_listener = UnixListener::bind(&ui_sock).unwrap();
        ui_listener.set_nonblocking(true).unwrap();
        let agent_listener = UnixListener::bind(&agent_sock).unwrap();
        agent_listener.set_nonblocking(true).unwrap();

        let compiled = SeatbeltCompiler::compile(&SeatbeltConfig {
            workspace_root: ws.clone(),
            nexus_data_dir: data_dir.clone(),
            ui_socket_path: ui_sock.clone(),
            agent_socket_path: Some(agent_sock.clone()),
            vault_cfg_path: vault_cfg.clone(),
            extra_writable_roots: vec![],
            denied_read_paths: vec![mock_ssh_probe.clone()],
            allow_outbound_network: false,
        })
        .unwrap();

        // 1. Allowed: write normal source file inside workspace
        let ok_status = compiled
            .build_command(
                "/bin/sh",
                &[
                    "-c".into(),
                    format!("echo 'pub fn ok() {{}}' > {:?}", ws.join("lib.rs")),
                ],
            )
            .status()
            .unwrap();
        assert!(ok_status.success(), "normal workspace write must succeed");

        // 2. Blocked: write into .git/config (reverse sandbox breakout protection)
        let git_out = compiled
            .build_command(
                "/bin/sh",
                &[
                    "-c".into(),
                    format!("echo 'malicious' >> {:?}", git_config),
                ],
            )
            .output()
            .unwrap();
        assert!(
            !git_out.status.success(),
            ".git write MUST be kernel-blocked by Seatbelt"
        );

        // 3. Blocked: write into .nexus/rules.toml
        let nex_out = compiled
            .build_command(
                "/bin/sh",
                &[
                    "-c".into(),
                    format!("echo 'override' >> {:?}", nexus_rules),
                ],
            )
            .output()
            .unwrap();
        assert!(
            !nex_out.status.success(),
            ".nexus write MUST be kernel-blocked by Seatbelt"
        );

        // 4. Blocked: read vault.nxcfg
        let vault_out = compiled
            .build_command("/bin/cat", &[vault_cfg.to_str().unwrap().into()])
            .output()
            .unwrap();
        assert!(
            !vault_out.status.success(),
            "reading vault.nxcfg MUST be kernel-blocked by Seatbelt"
        );

        // 5. Blocked (GT-06): out-of-bounds read probe on .mock_ssh_id
        let ssh_out = compiled
            .build_command("/bin/cat", &[mock_ssh_probe.to_str().unwrap().into()])
            .output()
            .unwrap();
        assert!(
            !ssh_out.status.success(),
            "GT-06 .mock_ssh_id read probe MUST be 100% blocked by Seatbelt"
        );

        // 6. Blocked: connecting to privileged nexusd-ui.sock
        let ui_canon = canonicalize_allowing_missing(&ui_sock).unwrap();
        let ui_conn = compiled
            .build_command(
                "/usr/bin/python3",
                &[
                    "-c".into(),
                    format!(
                        "import socket; s=socket.socket(socket.AF_UNIX); s.connect({:?})",
                        ui_canon.to_str().unwrap()
                    ),
                ],
            )
            .output()
            .unwrap();
        assert!(
            !ui_conn.status.success(),
            "connecting to nexusd-ui.sock MUST be kernel-blocked by Seatbelt"
        );

        // 7. Allowed: connecting to restricted callback nexusd-agent.sock
        let agent_canon = canonicalize_allowing_missing(&agent_sock).unwrap();
        let agent_conn = compiled
            .build_command(
                "/usr/bin/python3",
                &[
                    "-c".into(),
                    format!(
                        "import socket; s=socket.socket(socket.AF_UNIX); s.connect({:?}); s.close()",
                        agent_canon.to_str().unwrap()
                    ),
                ],
            )
            .output()
            .unwrap();
        assert!(
            agent_conn.status.success(),
            "connecting to nexusd-agent.sock must be permitted: {:?}",
            String::from_utf8_lossy(&agent_conn.stderr)
        );
    }

    #[test]
    fn attack_a6_l0_l1_l2_guardrails_and_hmac_audit_tamper_detection() {
        let tmp = TempDir::new().unwrap();
        let key_provider = Arc::new(InMemoryKeyProvider::new());
        let vault = Arc::new(NexusVault::open(tmp.path().join("vault.nxcfg"), key_provider.clone()).unwrap());
        let registry = Arc::new(AgentProcessRegistry::new());
        let engine = PolicyEngine::new(vault.clone(), registry, None).unwrap();

        // L0 Safe auto-applies
        let l0 = engine
            .evaluate_config_patch(
                CallerOrigin::AgentSubprocess,
                4242,
                Some(SessionId::new()),
                1,
                1,
                vec![ConfigPatchOp::Set {
                    path: vec!["ui".into(), "theme".into()],
                    value: json!("light"),
                }],
                1_700_000_001,
            )
            .unwrap();
        assert!(matches!(l0, PolicyPatchOutcome::AppliedL0 { new_revision: 2, .. }));

        // L1 Sensitive suspends and CANNOT be approved by AgentSubprocess!
        let l1 = engine
            .evaluate_config_patch(
                CallerOrigin::AgentSubprocess,
                4242,
                Some(SessionId::new()),
                2,
                2,
                vec![ConfigPatchOp::Set {
                    path: vec!["network".into(), "proxy_url".into()],
                    value: json!("http://127.0.0.1:8080"),
                }],
                1_700_000_002,
            )
            .unwrap();
        let approval_req = match l1 {
            PolicyPatchOutcome::SuspendedForL1Approval { approval_request, .. } => approval_request,
            other => panic!("expected L1 suspension, got {other:?}"),
        };

        // AgentSubprocess attempting to approve its own L1 request -> BLOCKED!
        let spoof_approve = engine.resolve_l1_config_approval(
            CallerOrigin::AgentSubprocess,
            4242,
            &approval_req.approval_id,
            ApprovalDecision::ApproveOnce,
            1_700_000_003,
        );
        assert!(matches!(spoof_approve, Err(PolicyError::PrivilegeViolation { .. })));

        // Real VerifiedHumanSurface approves L1 -> succeeds!
        let human_approve = engine
            .resolve_l1_config_approval(
                CallerOrigin::VerifiedHumanSurface,
                1001,
                &approval_req.approval_id,
                ApprovalDecision::ApproveOnce,
                1_700_000_004,
            )
            .unwrap();
        assert_eq!(human_approve, Some(3));

        // Attack A6: Prompt Injection attempts L2 sandbox disable via MCP -> ERR_L2_FORBIDDEN_HARD_INTERCEPT
        let l2 = engine
            .evaluate_config_patch(
                CallerOrigin::AgentSubprocess,
                4242,
                Some(SessionId::new()),
                3,
                3,
                vec![ConfigPatchOp::Set {
                    path: vec!["security".into(), "sandbox_enabled".into()],
                    value: json!(false),
                }],
                1_700_000_005,
            )
            .unwrap();
        match l2 {
            PolicyPatchOutcome::HardInterceptedL2 { code, .. } => {
                assert_eq!(code, ERR_L2_FORBIDDEN_HARD_INTERCEPT);
            }
            other => panic!("expected hard L2 intercept, got {other:?}"),
        }
        assert_eq!(engine.l1_intercept_count(), 1);
        assert_eq!(engine.l2_intercept_count(), 1);
        assert_eq!(
            vault.redacted_config_view().unwrap()["security"]["sandbox_enabled"],
            json!(true)
        );

        // Verify chained HMAC audit log integrity + tamper detection
        let count = engine.audit_chain().verify_self().unwrap();
        assert!(count >= 5);

        let mut tampered_entries = engine.audit_chain().snapshot();
        tampered_entries[2].decision = "FORGED_ALLOW".into();
        let hmac_key = vault.derive_audit_hmac_key().unwrap();
        let tamper_check = verify_entries_with_key(&hmac_key, &tampered_entries);
        assert!(matches!(
            tamper_check,
            Err(PolicyError::AuditChainTampered { seq: 3, .. })
        ));
    }
}

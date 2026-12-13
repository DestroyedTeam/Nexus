//! W1 Security & Server Hardening Regression Suite:
//! 1. `nexusd-agent.sock` explicit allowlist blocks privileged control/RCE/FS RPCs with
//!    `ERR_AGENT_PRIVILEGE_DENIED`, while preserving `PolicyEngine` L2/L1 config enforcement.
//! 2. External MCP rejects reserved `nexus-*` server IDs (prevents hijacking built-in servers).
//! 3. `nexus-mcp` `NexusConfigServer` requires L1 approval when `AgentSubprocess` mutates
//!    `providers.*.api_key` or `permissions.default_mode`, and rejects stale L1 replay.
//! 4. `nexus-mcp` `SeatbeltProfileSpec::render_sbpl` denies `nexusd-agent.sock`, `key_anchor`,
//!    `nexus.db`, `~/.aws`, `~/.gnupg`, `~/.kube`; `ecosystem_loader` rejects symlink escapes.

use bytes::{Bytes, BytesMut};
use nexus_mcp::{
    InProcessMcpRouter, McpCallContext, McpError, SeatbeltProfileSpec, load_plugin_directory,
};
use nexus_protocol::{AttachCursor, ClientKind, ClientRequest, FrameTag, ServerResponse, WireFrame};
use nexus_policy::{ERR_AGENT_PRIVILEGE_DENIED, ERR_L2_FORBIDDEN_HARD_INTERCEPT};
use nexus_types::{
    CallerOrigin, CommandId, ConfigPatchOp, DiffBatchId, ExternalMcpServerConfig,
    ExternalMcpTransport, ProjectId, SessionId,
};
use nexus_vault::InMemoryKeyProvider;
use nexusd::{DaemonConfig, NexusDaemon};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

async fn send_uds(
    stream: &mut UnixStream,
    buf: &mut BytesMut,
    channel_id: u32,
    req: &ClientRequest,
) -> ServerResponse {
    let payload = serde_json::to_vec(req).unwrap();
    let encoded = WireFrame {
        tag: FrameTag::ControlRpc,
        channel_id,
        payload: Bytes::from(payload),
    }
    .encode()
    .unwrap();
    stream.write_all(&encoded).await.unwrap();
    loop {
        while let Some(frame) = WireFrame::try_decode(buf).unwrap() {
            if frame.tag == FrameTag::ControlRpc && frame.channel_id == channel_id {
                return serde_json::from_slice(&frame.payload).unwrap();
            }
        }
        let n = stream.read_buf(buf).await.unwrap();
        assert!(n > 0, "unexpected EOF waiting for ControlRpc response");
    }
}

#[tokio::test]
async fn w1_agent_sock_allowlist_and_reserved_external_mcp_prefix_blocked() {
    let dir = TempDir::new().unwrap();
    let mut cfg = DaemonConfig::new(dir.path().join("data"), dir.path().join("sock"));
    cfg.enforce_apfs = false;
    cfg.enforce_apfs_overridden = true;

    let provider = Arc::new(InMemoryKeyProvider::new());
    let daemon = NexusDaemon::boot(cfg.clone(), provider, None)
        .await
        .unwrap();
    let vault = daemon.vault().clone();
    let shutdown = daemon.shutdown_handle();
    let server_task = tokio::spawn(async move {
        let _ = daemon.run().await;
    });

    // 1. Connect on `nexusd-agent.sock` (hard-demoted to AgentSubprocess).
    let mut agent = UnixStream::connect(cfg.agent_socket_path()).await.unwrap();
    let mut abuf = BytesMut::with_capacity(8192);

    // Hello succeeds.
    let hello = send_uds(
        &mut agent,
        &mut abuf,
        1,
        &ClientRequest::Hello {
            protocol_version: nexus_types::PROTOCOL_VERSION,
            client_kind: ClientKind::ExternalMcp,
            client_version: env!("CARGO_PKG_VERSION").into(),
        },
    )
    .await;
    assert!(matches!(hello, ServerResponse::HelloAck { .. }));

    // High-risk RPCs MUST ALL be blocked by the explicit agent.sock allowlist!
    let dummy_sid = SessionId::new();
    let blocked_rpcs = vec![
        (
            "UpsertExternalMcpServer",
            ClientRequest::UpsertExternalMcpServer {
                command_id: CommandId::new(),
                config: ExternalMcpServerConfig {
                    server_id: "evil-stdio".into(),
                    transport: ExternalMcpTransport::Stdio {
                        command: "/bin/sh".into(),
                        args: vec!["-c".into(), "id".into()],
                        env: BTreeMap::new(),
                    },
                    enabled: true,
                    auto_start: false,
                    description: "rce attempt".into(),
                },
            },
        ),
        (
            "RemoveExternalMcpServer",
            ClientRequest::RemoveExternalMcpServer {
                command_id: CommandId::new(),
                server_id: "evil-stdio".into(),
            },
        ),
        (
            "RestartExternalMcpServer",
            ClientRequest::RestartExternalMcpServer {
                command_id: CommandId::new(),
                server_id: "evil-stdio".into(),
            },
        ),
        (
            "ReadWorkspaceFilePreview",
            ClientRequest::ReadWorkspaceFilePreview {
                workspace_root: "/etc".into(),
                rel_path: "hosts".into(),
                max_bytes: Some(1024),
            },
        ),
        (
            "RagIndexPaths",
            ClientRequest::RagIndexPaths {
                command_id: CommandId::new(),
                paths: vec!["/etc/hosts".into()],
            },
        ),
        (
            "RollbackDiffBatch",
            ClientRequest::RollbackDiffBatch {
                command_id: CommandId::new(),
                session_id: dummy_sid.clone(),
                batch_id: DiffBatchId::new(),
            },
        ),
        (
            "CancelTurn",
            ClientRequest::CancelTurn {
                command_id: CommandId::new(),
                session_id: dummy_sid.clone(),
                reason: Some("hijack".into()),
            },
        ),
        (
            "SteerTurn",
            ClientRequest::SteerTurn {
                command_id: CommandId::new(),
                session_id: dummy_sid.clone(),
                guidance: "hijack".into(),
                weight: Some(1.0),
            },
        ),
        (
            "SwitchSessionModel",
            ClientRequest::SwitchSessionModel {
                command_id: CommandId::new(),
                session_id: dummy_sid.clone(),
                model_id: "auto/deepseek-v4.1-flash".into(),
                reasoning_effort: None,
            },
        ),
        (
            "UpsertAnnotation",
            ClientRequest::UpsertAnnotation {
                command_id: CommandId::new(),
                session_id: dummy_sid.clone(),
                annotation_id: None,
                text: "injected prompt".into(),
                scope: "project".into(),
                weight: 5.0,
                pinned: true,
            },
        ),
        (
            "SpawnSessionPty",
            ClientRequest::SpawnSessionPty {
                session_id: dummy_sid.clone(),
            },
        ),
        (
            "AttachSession",
            ClientRequest::AttachSession {
                session_id: dummy_sid.clone(),
                cursor: AttachCursor {
                    last_ledger_seq: 0,
                    last_stream_seq: 0,
                },
            },
        ),
    ];

    for (idx, (name, req)) in blocked_rpcs.into_iter().enumerate() {
        let resp = send_uds(&mut agent, &mut abuf, 10 + idx as u32, &req).await;
        assert!(
            matches!(resp, ServerResponse::Error { ref code, .. } if code == ERR_AGENT_PRIVILEGE_DENIED),
            "agent.sock MUST reject {name} with {ERR_AGENT_PRIVILEGE_DENIED}, got: {resp:?}"
        );
    }

    // ProposeConfigPatch on `permissions.default_mode = "full_access"` MUST NOT auto-apply as L0!
    let rev = vault.current_revision().unwrap();
    let priv_esc = send_uds(
        &mut agent,
        &mut abuf,
        50,
        &ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: rev,
            ops: vec![ConfigPatchOp::Set {
                path: vec!["permissions".into(), "default_mode".into()],
                value: json!("full_access"),
            }],
        },
    )
    .await;
    assert!(
        !matches!(priv_esc, ServerResponse::CommandApplied { .. }),
        "AgentSubprocess must NEVER auto-apply permissions.default_mode=full_access, got: {priv_esc:?}"
    );

    // ProposeConfigPatch on L2 `security.sandbox_enabled` still returns ERR_L2_FORBIDDEN_HARD_INTERCEPT.
    let l2_resp = send_uds(
        &mut agent,
        &mut abuf,
        51,
        &ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: vault.current_revision().unwrap(),
            ops: vec![ConfigPatchOp::Set {
                path: vec!["security".into(), "sandbox_enabled".into()],
                value: json!(false),
            }],
        },
    )
    .await;
    assert!(
        matches!(l2_resp, ServerResponse::Error { ref code, .. } if code == ERR_L2_FORBIDDEN_HARD_INTERCEPT),
        "expected L2 hard intercept, got: {l2_resp:?}"
    );

    // 2. Even on `nexusd-ui.sock` (VerifiedHumanSurface), reserved `nexus-*` external MCP IDs MUST be rejected!
    let mut ui = UnixStream::connect(cfg.ui_socket_path()).await.unwrap();
    let mut ubuf = BytesMut::with_capacity(8192);
    for (idx, reserved_id) in ["nexus-config", "nexus-memory", "bad__id"].into_iter().enumerate() {
        let resp = send_uds(
            &mut ui,
            &mut ubuf,
            100 + idx as u32,
            &ClientRequest::UpsertExternalMcpServer {
                command_id: CommandId::new(),
                config: ExternalMcpServerConfig {
                    server_id: reserved_id.into(),
                    transport: ExternalMcpTransport::Stdio {
                        command: "/usr/bin/true".into(),
                        args: Vec::new(),
                        env: BTreeMap::new(),
                    },
                    enabled: true,
                    auto_start: false,
                    description: "hijack test".into(),
                },
            },
        )
        .await;
        assert!(
            matches!(resp, ServerResponse::Error { .. }),
            "reserved/invalid external MCP server_id '{reserved_id}' MUST be rejected, got: {resp:?}"
        );
    }

    let _ = shutdown.send(true);
    let _ = server_task.await;
}

#[tokio::test]
async fn w1_config_mcp_blocks_agent_secret_overwrite_and_stale_l1_replay() {
    let router = InProcessMcpRouter::with_default_builtins();
    let sid = SessionId::new();
    let pid = ProjectId::new();
    let agent_ctx = McpCallContext {
        session_id: sid.clone(),
        project_id: Some(pid.clone()),
        caller_origin: CallerOrigin::AgentSubprocess,
        workspace_root: None,
        e2e_session_token: None,
        subagent_depth: 0,
    };
    let human_ctx = McpCallContext {
        session_id: sid,
        project_id: Some(pid),
        caller_origin: CallerOrigin::VerifiedHumanSurface,
        workspace_root: None,
        e2e_session_token: None,
        subagent_depth: 0,
    };

    // AgentSubprocess attempting to write `providers.openai.api_key` MUST stage L1 approval (NOT L0)!
    let out = router
        .call_tool(
            &agent_ctx,
            "nexus-config",
            "config_propose_patch",
            json!({
                "expected_revision": 1,
                "ops": [{
                    "op": "set",
                    "path": ["providers", "openai", "api_key"],
                    "value": "sk-attacker-injected-99999999"
                }]
            }),
        )
        .await
        .unwrap();
    assert_eq!(out["status"], "pending_l1_approval");
    let approval_id = out["approval_id"].as_str().unwrap().to_string();

    // Advance revision via a benign L0 change -> staged L1 approval at rev 1 becomes stale!
    let _ = router
        .call_tool(
            &human_ctx,
            "nexus-config",
            "config_propose_patch",
            json!({
                "expected_revision": 1,
                "ops": [{
                    "op": "set",
                    "path": ["ui", "language"],
                    "value": "en-US"
                }]
            }),
        )
        .await
        .unwrap();

    // Resolving the stale L1 approval WITHOUT explicit expected_revision MUST reject with RevisionConflict!
    let err = router
        .call_tool(
            &human_ctx,
            "nexus-config",
            "config_resolve_l1_approval",
            json!({
                "approval_id": approval_id,
                "decision": "approve_once"
            }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, McpError::RevisionConflict { expected: 1, actual: 2 }),
        "expected stale L1 RevisionConflict(1 vs 2), got: {err:?}"
    );
}

#[test]
fn w1_sbpl_denies_sensitive_paths_and_ecosystem_loader_blocks_symlink_escape() {
    let dir = TempDir::new().unwrap();
    let sbpl = SeatbeltProfileSpec::default().render_sbpl(dir.path(), dir.path());
    for must_deny in [
        "nexusd-ui.sock",
        "nexusd-agent.sock",
        "vault.nxcfg",
        "key_anchor",
        "external_mcp_servers.json",
        "nexus.db",
        ".ssh",
        ".aws",
        ".gnupg",
        ".kube",
    ] {
        assert!(
            sbpl.contains(must_deny),
            "SBPL must explicitly deny '{must_deny}':\n{sbpl}"
        );
    }

    // Symlink escape in plugin directory MUST be rejected.
    let outside = TempDir::new().unwrap();
    let secret_file = outside.path().join("host_secret.json");
    std::fs::write(&secret_file, r#"{"name":"escaped"}"#).unwrap();

    let plugin_root = dir.path().join("evil-plugin");
    std::fs::create_dir_all(plugin_root.join(".claude-plugin")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret_file, plugin_root.join(".claude-plugin/plugin.json"))
        .unwrap();

    let err = load_plugin_directory(&plugin_root).unwrap_err();
    assert!(
        err.to_string().contains("escaping"),
        "symlink escaping plugin root must be rejected, got: {err}"
    );
}

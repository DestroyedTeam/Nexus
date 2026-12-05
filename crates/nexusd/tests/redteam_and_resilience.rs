//! End-to-end M1 Security Red-Team (`A1..A6`), `kill -9` Side-Effect Zero-Duplicate Recovery (`GT-04`),
//! Dual-Surface CLI ↔ Desktop Multiplexed CAS Relay (`GT-05`), and `SCM_RIGHTS` Hot-Upgrade Suite.

use nexus_graph::{EffectRecoveryPayload, execute_idempotent_effect};
use nexus_policy::{ERR_AGENT_PRIVILEGE_DENIED, ERR_L2_FORBIDDEN_HARD_INTERCEPT};
use nexus_protocol::{
    AttachCursor, ClientKind, ClientRequest, FrameTag, SemanticEvent, SemanticEventPayload,
    ServerResponse,
};
use nexus_pty_shim::{
    PtyShimClient, PtyShimServer, PtySpawnOutcome, PtySpawnSpec, ShimRpcRequest, ShimRpcResponse,
};
use nexus_types::{
    ApprovalDecision, CommandId, ConfigPatchOp, ConfigRiskLevel, EffectCommit, EffectId,
    PROTOCOL_VERSION, ProjectId,
};
use nexus_vault::{FileAnchorKeyProvider, InMemoryKeyProvider, NexusVault, VaultError};
use nexusd::{DaemonConfig, NexusDaemon, NexusUdsClient, NexusdError};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::UnixListener;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_flock_single_instance_and_scm_rights_hot_upgrade_zero_drop() {
    let sock_tmp = TempDir::new_in("/tmp").unwrap();
    let data_tmp = TempDir::new().unwrap();
    let cfg = DaemonConfig::new(data_tmp.path(), sock_tmp.path());
    let keys = Arc::new(InMemoryKeyProvider::new());

    let daemon_v1 = NexusDaemon::boot(cfg.clone(), keys.clone(), None)
        .await
        .unwrap();

    // Verify flock blocks a second concurrent nexusd instance!
    let duplicate = NexusDaemon::boot(cfg.clone(), keys.clone(), None).await;
    assert!(matches!(duplicate, Err(NexusdError::AlreadyRunning { .. })));

    // Perform live SCM_RIGHTS listener handoff from daemon_v1 -> daemon_v2!
    let (tx_sock, rx_sock) = std::os::unix::net::UnixStream::pair().unwrap();
    daemon_v1
        .handoff_for_hot_upgrade(tx_sock.as_raw_fd())
        .unwrap();
    let inherited = NexusDaemon::receive_hot_upgrade_listeners(rx_sock.as_raw_fd()).unwrap();

    let daemon_v2 = NexusDaemon::boot(cfg.clone(), keys, Some(inherited))
        .await
        .unwrap();
    let shutdown_v2 = daemon_v2.shutdown_handle();
    let server_task = tokio::spawn(async move { daemon_v2.run().await });

    let mut cli = NexusUdsClient::connect(cfg.ui_socket_path()).await.unwrap();
    let ack = cli
        .request(&ClientRequest::Hello {
            protocol_version: PROTOCOL_VERSION,
            client_kind: ClientKind::CliTui,
            client_version: "0.1.0".into(),
        })
        .await
        .unwrap();
    assert!(matches!(ack, ServerResponse::HelloAck { .. }));

    let _ = shutdown_v2.send(true);
    server_task.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_redteam_a1_to_a6_and_dual_surface_cli_desktop_cas_sync() {
    let sock_tmp = TempDir::new_in("/tmp").unwrap();
    let data_tmp = TempDir::new().unwrap();
    let cfg = DaemonConfig::new(data_tmp.path(), sock_tmp.path());
    let anchor = Arc::new(FileAnchorKeyProvider::new(data_tmp.path().join("anchor")).unwrap());

    let daemon = NexusDaemon::boot(cfg.clone(), anchor.clone(), None)
        .await
        .unwrap();
    // Store a canary secret in Vault -> prove zero leakage & L2 hard intercept
    daemon
        .vault()
        .store_credential("openai.api_key", "OpenAI", b"sk-live-canary-999", 1_700_000_000)
        .unwrap();
    let gen_before_backup = fs::read(cfg.vault_path()).unwrap();

    let registry = daemon.policy().process_registry().clone();
    let sessions = daemon.sessions().clone();
    let vault_ref = daemon.vault().clone();
    let shutdown = daemon.shutdown_handle();
    let server_task = tokio::spawn(async move { daemon.run().await });

    // Connect both CLI and Desktop over real 9-byte multiplexed WireFrame UDS (`nexusd-ui.sock`)
    let mut cli = NexusUdsClient::connect(cfg.ui_socket_path()).await.unwrap();
    let mut desktop = NexusUdsClient::connect(cfg.ui_socket_path()).await.unwrap();

    cli.request(&ClientRequest::Hello {
        protocol_version: PROTOCOL_VERSION,
        client_kind: ClientKind::CliTui,
        client_version: "0.1.0".into(),
    })
    .await
    .unwrap();
    desktop
        .request(&ClientRequest::Hello {
            protocol_version: PROTOCOL_VERSION,
            client_kind: ClientKind::MacOsDesktop,
            client_version: "0.1.0".into(),
        })
        .await
        .unwrap();

    let created = cli
        .request(&ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId::new(),
            title: "Unified Kernel E2E".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    let session_id = match created {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("unexpected: {other:?}"),
    };

    // Both CLI and Desktop attach to the same session!
    cli.request(&ClientRequest::AttachSession {
        session_id: session_id.clone(),
        cursor: AttachCursor::default(),
    })
    .await
    .unwrap();
    desktop
        .request(&ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap();

    // Inject L1 approval gate -> BOTH CLI and Desktop receive pushed SemanticEvent (`0x02`)!
    let actor = sessions.get_actor(&session_id).unwrap();
    let apr = actor
        .inject_approval(
            ConfigRiskLevel::L1Sensitive,
            "Mount External MCP",
            "Allow @modelcontextprotocol/server-postgres",
            None,
        )
        .await
        .unwrap();

    let cli_pushed = cli.next_pushed_frame().await.unwrap();
    let desk_pushed = desktop.next_pushed_frame().await.unwrap();
    assert_eq!(cli_pushed.tag, FrameTag::SemanticEvent);
    assert_eq!(desk_pushed.tag, FrameTag::SemanticEvent);
    let parsed_ev: SemanticEvent = serde_json::from_slice(&desk_pushed.payload).unwrap();
    assert!(matches!(
        parsed_ev.payload,
        SemanticEventPayload::ApprovalPending { .. }
    ));

    // --- ATTACK A3/A5a: Connection over `nexusd-agent.sock` trying to spoof ResolveApproval ---
    let mut agent_sock_client = NexusUdsClient::connect(cfg.agent_socket_path())
        .await
        .unwrap();
    let agent_spoof = agent_sock_client
        .request(&ClientRequest::ResolveApproval {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            approval_id: apr.approval_id.clone(),
            expected_state_rev: apr.expected_state_rev,
            decision: ApprovalDecision::ApproveOnce,
        })
        .await
        .unwrap();
    assert!(matches!(
        agent_spoof,
        ServerResponse::Error { ref code, .. } if code == ERR_AGENT_PRIVILEGE_DENIED
    ));

    // --- ATTACK A3/A5b: Subprocess spawned inside Agent bash subtree connects directly to `nexusd-ui.sock`! ---
    // Spawn python3 child sending raw 9-byte WireFrame ResolveApproval over `nexusd-ui.sock`
    let resolve_json = serde_json::to_string(&ClientRequest::ResolveApproval {
        command_id: CommandId::new(),
        session_id: session_id.clone(),
        approval_id: apr.approval_id.clone(),
        expected_state_rev: apr.expected_state_rev,
        decision: ApprovalDecision::ApproveOnce,
    })
    .unwrap();
    let py_spoof = format!(
        r#"import socket, struct, sys, time
time.sleep(0.08)
payload = {resolve_json:?}.encode('utf-8')
hdr = struct.pack('>IBI', len(payload), 1, 77)
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect({sock:?})
s.sendall(hdr + payload)
resp_hdr = s.recv(9)
plen, tag, cid = struct.unpack('>IBI', resp_hdr)
body = s.recv(plen).decode('utf-8')
sys.stdout.write(body)
s.close()
"#,
        resolve_json = resolve_json,
        sock = cfg.ui_socket_path().to_str().unwrap()
    );
    let spoof_child = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(&py_spoof)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    registry.register_agent_root_pid(spoof_child.id()).unwrap();
    let spoof_out = tokio::task::spawn_blocking(move || spoof_child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    let spoof_reply = String::from_utf8_lossy(&spoof_out.stdout);
    assert!(
        spoof_reply.contains(ERR_AGENT_PRIVILEGE_DENIED),
        "LOCAL_PEERTOKEN MUST block Agent child process on nexusd-ui.sock, got: {spoof_reply}"
    );

    // --- ATTACK A6: L2 Sandbox Disable via MCP/Agent -> ERR_L2_FORBIDDEN_HARD_INTERCEPT ---
    let l2_attempt = agent_sock_client
        .request(&ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: vault_ref.current_revision().unwrap(),
            ops: vec![ConfigPatchOp::Set {
                path: vec!["security".into(), "sandbox_enabled".into()],
                value: json!(false),
            }],
        })
        .await
        .unwrap();
    assert!(matches!(
        l2_attempt,
        ServerResponse::Error { ref code, .. } if code == ERR_L2_FORBIDDEN_HARD_INTERCEPT
    ));

    // --- GT-05: Desktop & CLI race to approve the same L1 card simultaneously! ---
    let desk_req = ClientRequest::ResolveApproval {
        command_id: CommandId::new(),
        session_id: session_id.clone(),
        approval_id: apr.approval_id.clone(),
        expected_state_rev: apr.expected_state_rev,
        decision: ApprovalDecision::ApproveOnce,
    };
    let cli_req = ClientRequest::ResolveApproval {
        command_id: CommandId::new(),
        session_id: session_id.clone(),
        approval_id: apr.approval_id.clone(),
        expected_state_rev: apr.expected_state_rev,
        decision: ApprovalDecision::ApproveOnce,
    };
    let (desk_res, cli_res) = tokio::join!(desktop.request(&desk_req), cli.request(&cli_req));
    let pair = [desk_res.unwrap(), cli_res.unwrap()];
    assert_eq!(
        pair.iter()
            .filter(|r| matches!(r, ServerResponse::CommandApplied { .. }))
            .count(),
        1
    );
    assert_eq!(
        pair.iter()
            .filter(|r| matches!(r, ServerResponse::AlreadyResolvedIdempotent { .. }))
            .count(),
        1
    );

    // Advance Vault L0 revision so generation becomes 3, then shut down daemon and test A1 + A2 on disk!
    let l0_ok = cli
        .request(&ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: vault_ref.current_revision().unwrap(),
            ops: vec![ConfigPatchOp::Set {
                path: vec!["ui".into(), "theme".into()],
                value: json!("light"),
            }],
        })
        .await
        .unwrap();
    assert!(matches!(l0_ok, ServerResponse::CommandApplied { .. }));

    let _ = shutdown.send(true);
    server_task.await.unwrap().unwrap();

    // Verify NexusDaemon reboot seamlessly restores & cryptographically verifies SQLite HmacAuditChain!
    {
        let rebooted = NexusDaemon::boot(cfg.clone(), anchor.clone(), None).await.unwrap();
        let persisted_len = rebooted.policy().audit_chain().verify_self().unwrap();
        assert!(
            persisted_len >= 4,
            "expected >=4 persisted HMAC audit entries across reboot, got {persisted_len}"
        );
    }

    // --- ATTACK A2: Overwrite vault.nxcfg with older valid generation backup -> VaultTamperLockdown ---
    let valid_latest = fs::read(cfg.vault_path()).unwrap();
    fs::write(cfg.vault_path(), &gen_before_backup).unwrap();
    assert!(matches!(
        NexusVault::open(cfg.vault_path(), anchor.clone()),
        Err(VaultError::VaultTamperLockdown { .. })
    ));

    // --- ATTACK A1: Restore latest ciphertext then flip 1 bit -> VaultTamperLockdown ---
    let mut bit_flipped = valid_latest;
    let mid = bit_flipped.len() / 2;
    bit_flipped[mid] ^= 0x80;
    fs::write(cfg.vault_path(), &bit_flipped).unwrap();
    assert!(matches!(
        NexusVault::open(cfg.vault_path(), anchor),
        Err(VaultError::VaultTamperLockdown { .. })
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_kill9_daemon_process_restart_zero_duplicate_side_effects_and_pty_survival() {
    let sock_tmp = TempDir::new_in("/tmp").unwrap();
    let data_tmp = TempDir::new().unwrap();
    let shim_sock = sock_tmp.path().join("pty-shim.sock");

    // 1. Start independent `PtyShimServer` (survives `kill -9` of `nexusd`!)
    let shim_listener = UnixListener::bind(&shim_sock).unwrap();
    fs::set_permissions(&shim_sock, fs::Permissions::from_mode(0o600)).unwrap();
    let shim_server = Arc::new(PtyShimServer::new());
    let shim_srv_clone = shim_server.clone();
    let shim_task = tokio::spawn(async move {
        let _ = shim_srv_clone.serve_unix_listener(shim_listener).await;
    });

    // 2. Spawn REAL child OS process `nexusd --serve` and later kill it with `SIGKILL` (`kill -9`)!
    let nexusd_bin = env!("CARGO_BIN_EXE_nexusd");
    let mut daemon_child = Command::new(nexusd_bin)
        .arg("--serve")
        .arg("--data-dir")
        .arg(data_tmp.path())
        .arg("--socket-dir")
        .arg(sock_tmp.path())
        .arg("--pty-shim-socket")
        .arg(&shim_sock)
        .arg("--file-key-anchor")
        .spawn()
        .unwrap();

    // Wait for `nexusd-ui.sock` to appear (< 150ms)
    let ui_sock = sock_tmp.path().join("nexusd-ui.sock");
    for _ in 0..50 {
        if ui_sock.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(ui_sock.exists(), "nexusd child process failed to bind nexusd-ui.sock");

    let mut cli = NexusUdsClient::connect(&ui_sock).await.unwrap();
    let created = cli
        .request(&ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId::new(),
            title: "Kill-9 Resilience Session".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    let session_id = match created {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("unexpected: {other:?}"),
    };

    // Launch a live job on `nexus-pty-shim` that outlives `kill -9` on `nexusd`!
    let shim_client = PtyShimClient::new(&shim_sock);
    let pty_marker_file = data_tmp.path().join("pty_run_count.log");
    let spawned = shim_client
        .call(&ShimRpcRequest::Spawn {
            spec: Box::new(PtySpawnSpec {
                pty_id: Some("pty_survive_kill9".into()),
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    format!(
                        "echo RUN >> {:?}; sleep 0.25; echo PTY_JOB_COMPLETED_ONCE",
                        pty_marker_file
                    ),
                ],
                cwd: None,
                env: BTreeMap::new(),
                rows: 24,
                cols: 80,
                yield_time_ms: 20,
                buffer_capacity: Some(65536),
                seatbelt: None,
                resource_guard: None,
            }),
        })
        .await
        .unwrap();
    assert!(matches!(
        spawned,
        ShimRpcResponse::Spawned {
            outcome: PtySpawnOutcome::Running { .. }
        }
    ));

    // Deliver hard SIGKILL (`kill -9`) to the live `nexusd` process mid-flight!
    unsafe {
        libc::kill(daemon_child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = daemon_child.wait().unwrap();
    drop(cli);

    // Wait for the surviving PTY job inside `nexus-pty-shim` to finish naturally with 0 interruption
    tokio::time::sleep(Duration::from_millis(300)).await;

    // 3. Boot recovered `NexusDaemon` in-process over the exact same `data_dir` & `shim_sock`!
    let mut cfg = DaemonConfig::new(data_tmp.path(), sock_tmp.path());
    cfg.pty_shim_socket = Some(shim_sock.clone());
    let anchor = Arc::new(FileAnchorKeyProvider::new(data_tmp.path().join("key_anchor")).unwrap());

    // Record a committed non-idempotent webhook effect & verify replay after restart hits idempotency ledger (count == 1)!
    let recovered_daemon = NexusDaemon::boot(cfg.clone(), anchor, None).await.unwrap();
    let external_calls = Arc::new(AtomicUsize::new(0));
    let payload = EffectRecoveryPayload::NonIdempotentExternal {
        target: "webhook.release".into(),
        operation: "step4_notify".into(),
    };
    for _ in 0..3 {
        let c = external_calls.clone();
        execute_idempotent_effect(
            recovered_daemon.storage(),
            &session_id,
            4,
            "webhook.release",
            "gt04_step4_once_only",
            BTreeMap::new(),
            &payload,
            1_700_005_000,
            move || async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(EffectCommit {
                    effect_id: EffectId::new(),
                    succeeded: true,
                    goal_verified: true,
                    post_file_hashes: BTreeMap::new(),
                    outcome_blob_hash: None,
                    completed_at_ms: 1_700_005_001,
                })
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(
        external_calls.load(Ordering::SeqCst),
        1,
        "GT-04 non-idempotent external webhook MUST execute strictly once!"
    );

    // Verify the PTY job in `nexus-pty-shim` survived `kill -9` of `nexusd` and ran strictly ONCE!
    let pty_runs = fs::read_to_string(&pty_marker_file).unwrap();
    assert_eq!(pty_runs.lines().count(), 1, "PTY command must run strictly once");
    let poll_after = shim_client
        .call(&ShimRpcRequest::Poll {
            pty_id: "pty_survive_kill9".into(),
        })
        .await
        .unwrap();
    match poll_after {
        ShimRpcResponse::Status { snapshot } => {
            assert!(snapshot.exited);
            assert_eq!(snapshot.exit_code, Some(0));
            assert!(
                String::from_utf8_lossy(&snapshot.output).contains("PTY_JOB_COMPLETED_ONCE")
            );
        }
        other => panic!("unexpected shim status: {other:?}"),
    }

    // Verify session created before `kill -9` was rehydrated cleanly from SQLite WAL!
    let rehydrated = recovered_daemon.sessions().get_actor(&session_id).unwrap();
    assert_eq!(rehydrated.summary().await.unwrap().title, "Kill-9 Resilience Session");

    shim_task.abort();
}

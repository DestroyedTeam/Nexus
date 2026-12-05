//! Integration tests for 9-byte multiplexed `WireFrame` streaming, UDS disconnect +
//! `AttachCursor` zero-loss catch-up, and `flock` + `kqueue` single-instance auto-spawn.

use bytes::Bytes;
use nexus_cli::transport::framing::{
    encode_control_response, encode_pty_chunk, encode_semantic_event, encode_token_delta,
};
use nexus_cli::transport::{
    ClientStreamItem, LoopbackUdsServer, SpawnOptions, TokenDeltaEvent, TokenLane,
    UdsClientConfig, UdsTransportClient,
};
use nexus_protocol::{
    AttachCursor, ClientKind, ClientRequest, FrameTag, LoopbackDaemon, SemanticEvent,
    SemanticEventPayload, ServerResponse, WireFrame,
};
use nexus_types::{ApprovalDecision, CommandId, PROTOCOL_VERSION, ProjectId, SessionId};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

fn short_tmp_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in("/tmp")
        .expect("short /tmp dir")
}

#[tokio::test]
async fn partial_nine_byte_frames_and_all_four_priority_lanes() {
    let dir = short_tmp_dir("nx-fr-");
    let sock_path = dir.path().join("ui.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let sid = SessionId::new();
    let sid_srv = sid.clone();

    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (mut reader, mut writer) = stream.into_split();
        let mut buf = bytes::BytesMut::new();

        // Read Hello
        let hello_frame = loop {
            if let Some(f) = WireFrame::try_decode(&mut buf).unwrap() {
                break f;
            }
            reader.read_buf(&mut buf).await.unwrap();
        };
        assert_eq!(hello_frame.tag, FrameTag::ControlRpc);

        let ack = encode_control_response(
            hello_frame.channel_id,
            &ServerResponse::HelloAck {
                protocol_version: PROTOCOL_VERSION,
                daemon_boot_id: "boot_chunked".into(),
                daemon_version: "0.1.0".into(),
            },
        )
        .unwrap()
        .encode()
        .unwrap();

        // Drip HelloAck 3 bytes at a time to exercise partial 9-byte header + payload decoding!
        for chunk in ack.chunks(3) {
            writer.write_all(chunk).await.unwrap();
            tokio::time::sleep(Duration::from_millis(2)).await;
        }

        // Now drip SemanticEvent (0x02), TokenDelta (0x03), and PtyStream (0x04) concatenated & sliced
        let sem = encode_semantic_event(
            0,
            &SemanticEvent {
                session_id: sid_srv.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::SessionCreated {
                    title: "Chunked中文测试".into(),
                },
            },
        )
        .unwrap()
        .encode()
        .unwrap();
        let tok = encode_token_delta(
            1,
            &TokenDeltaEvent {
                session_id: Some(sid_srv),
                stream_seq: 10,
                lane: TokenLane::Reasoning,
                delta: "流式推理块".into(),
            },
        )
        .unwrap()
        .encode()
        .unwrap();
        let pty = encode_pty_chunk(7, Bytes::from_static(b"\x1b[32mok\x1b[0m\r\n"))
            .encode()
            .unwrap();

        // Wait briefly so client subscriber is listening
        tokio::time::sleep(Duration::from_millis(25)).await;

        let mut combined = Vec::new();
        combined.extend_from_slice(&sem);
        combined.extend_from_slice(&tok);
        combined.extend_from_slice(&pty);

        for chunk in combined.chunks(5) {
            writer.write_all(chunk).await.unwrap();
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    });

    let client = UdsTransportClient::connect(UdsClientConfig {
        socket_path: sock_path,
        client_kind: ClientKind::CliTui,
        client_label: "nexus-cli".into(),
        spawn: SpawnOptions {
            auto_spawn: false,
            ..SpawnOptions::default()
        },
        ..UdsClientConfig::default()
    })
    .await
    .unwrap();

    let mut rx = client.subscribe();
    let mut got_sem = false;
    let mut got_tok = false;
    let mut got_pty = false;

    for _ in 0..8 {
        if got_sem && got_tok && got_pty {
            break;
        }
        if let Ok(Ok(item)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
            match item {
                ClientStreamItem::Semantic(ev) => {
                    assert_eq!(ev.session_id, sid);
                    got_sem = true;
                }
                ClientStreamItem::TokenDelta(t) => {
                    assert_eq!(t.lane, TokenLane::Reasoning);
                    assert_eq!(t.delta, "流式推理块");
                    got_tok = true;
                }
                ClientStreamItem::PtyOutput(p) => {
                    assert_eq!(p.channel_id, 7);
                    assert!(p.data.starts_with(b"\x1b[32mok"));
                    got_pty = true;
                }
                _ => {}
            }
        }
    }
    assert!(got_sem && got_tok && got_pty);
    client.shutdown().await;
}

#[tokio::test]
async fn uds_disconnect_and_reconnect_catches_up_zero_loss_via_attach_cursor() {
    let dir = short_tmp_dir("nx-rc-");
    let sock_path = dir.path().join("ui.sock");
    let daemon = Arc::new(LoopbackDaemon::new());
    let server1 = LoopbackUdsServer::bind(&sock_path, daemon.clone()).unwrap();

    let client = UdsTransportClient::connect(UdsClientConfig {
        socket_path: sock_path.clone(),
        client_kind: ClientKind::CliTui,
        client_label: "nexus-cli".into(),
        spawn: SpawnOptions {
            auto_spawn: false,
            ..SpawnOptions::default()
        },
        ..UdsClientConfig::default()
    })
    .await
    .unwrap();

    let mut rx = client.subscribe();

    // Create & attach at ledger_seq = 1
    let created = client
        .request(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId("prj_rc".into()),
            title: "Reconnect Session".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    let sid = match created {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("unexpected: {other:?}"),
    };

    let _ = client
        .request(ClientRequest::AttachSession {
            session_id: sid.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap();

    // Drain initial ledger_seq = 1
    let mut received_seqs = Vec::new();
    while let Ok(Ok(item)) = tokio::time::timeout(Duration::from_millis(40), rx.recv()).await {
        if let ClientStreamItem::Semantic(ev) = item
            && ev.session_id == sid
        {
            received_seqs.push(ev.ledger_seq);
        }
    }
    assert_eq!(received_seqs, vec![1]);

    // Simulate abrupt UDS server crash / hot-upgrade window!
    server1.force_drop_active_connections();
    server1.shutdown();
    drop(server1);

    // While client is disconnected, 3 durable events happen on daemon (ledger_seq = 2, 3, 4)
    let _ = daemon
        .handle(
            "Nexus.app",
            ClientRequest::SubmitPrompt {
                command_id: CommandId::new(),
                session_id: sid.clone(),
                expected_state_rev: 1,
                prompt: "Prompt during outage".into(),
            },
        )
        .await
        .unwrap();
    let apr = daemon
        .inject_pending_approval(&sid, "Outage Gate", "L1 gate while CLI offline")
        .await
        .unwrap();
    let _ = daemon
        .handle(
            "Nexus.app",
            ClientRequest::ResolveApproval {
                command_id: CommandId::new(),
                session_id: sid.clone(),
                approval_id: apr.approval_id,
                expected_state_rev: apr.expected_state_rev,
                decision: ApprovalDecision::ApproveOnce,
            },
        )
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(45)).await;

    // Re-bind UDS socket with same state -> client auto-reconnects with AttachCursor{1, 0}!
    let _server2 = LoopbackUdsServer::bind(&sock_path, daemon.clone()).unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while received_seqs.len() < 4 && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(item)) = tokio::time::timeout(Duration::from_millis(100), rx.recv()).await
            && let ClientStreamItem::Semantic(ev) = item
            && ev.session_id == sid
        {
            received_seqs.push(ev.ledger_seq);
        }
    }

    // Strictly monotonic 1, 2, 3, 4 with zero duplicates and zero gaps!
    assert_eq!(received_seqs, vec![1, 2, 3, 4]);
    let (_, cursor, _) = client.cursor_snapshot().await;
    assert_eq!(cursor.last_ledger_seq, 4);
    client.shutdown().await;
}

/// Helper entry invoked ONLY as a detached child process by the `flock` + `kqueue` test below.
#[test]
#[ignore]
fn mock_uds_daemon_entry() {
    let sock = PathBuf::from(std::env::var("NEXUS_UI_SOCKET").expect("NEXUS_UI_SOCKET"));
    let counter_file = PathBuf::from(std::env::var("MOCK_SPAWN_COUNTER").expect("MOCK_SPAWN_COUNTER"));

    // Atomically append one byte to prove how many times daemon binary was spawned.
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&counter_file)
            .unwrap();
        f.write_all(b"1").unwrap();
        f.sync_all().unwrap();
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        // Simulate 35ms cold start before binding socket so kqueue followers wait on VNODE event
        tokio::time::sleep(Duration::from_millis(35)).await;
        let daemon = Arc::new(LoopbackDaemon::new());
        let _srv = LoopbackUdsServer::bind(&sock, daemon).unwrap();
        tokio::time::sleep(Duration::from_millis(900)).await;
    });
}

#[tokio::test]
async fn flock_and_kqueue_auto_spawn_launches_single_daemon_under_8_way_concurrency() {
    let dir = short_tmp_dir("nx-sp-");
    let sock_path = dir.path().join("run").join("ui.sock");
    let counter_path = dir.path().join("spawns.cnt");
    let launcher_script = dir.path().join("mock-nexusd");
    let test_exe = std::env::current_exe().unwrap();

    let script_body = format!(
        "#!/bin/sh\nexport MOCK_SPAWN_COUNTER='{}'\nexec '{}' --ignored --exact mock_uds_daemon_entry --nocapture\n",
        counter_path.display(),
        test_exe.display()
    );
    std::fs::write(&launcher_script, script_body).unwrap();
    std::fs::set_permissions(&launcher_script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut handles = Vec::new();
    for i in 0..8 {
        let sp = sock_path.clone();
        let bin = launcher_script.clone();
        handles.push(tokio::spawn(async move {
            let client = UdsTransportClient::connect(UdsClientConfig {
                socket_path: sp,
                client_kind: ClientKind::CliHeadless,
                client_label: format!("client-{i}"),
                spawn: SpawnOptions {
                    auto_spawn: true,
                    daemon_bin: Some(bin),
                    startup_timeout: Duration::from_secs(3),
                },
                ..UdsClientConfig::default()
            })
            .await
            .expect("concurrent auto-spawn connect");

            let resp = client.request(ClientRequest::ListSessions).await.unwrap();
            assert!(matches!(resp, ServerResponse::SessionList { .. }));
            client.shutdown().await;
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    let spawn_bytes = std::fs::read(&counter_path).expect("counter file written");
    assert_eq!(
        spawn_bytes.len(),
        1,
        "flock must guarantee strictly 1 daemon spawn across 8 concurrent clients, got {}",
        spawn_bytes.len()
    );
}

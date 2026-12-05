//! Strict-red CLI binary tests for V4 P0-1 headless run, T13 streaming ACP, and T13 control-plane MCP server.
use bytes::{Bytes, BytesMut};
use nexus_protocol::{
    ClientRequest, FrameTag, SemanticEvent, SemanticEventPayload, ServerResponse, WireFrame,
    FRAME_HEADER_LEN,
};
use nexus_types::{
    ApprovalId, ApprovalRequest, CommandId, ConfigRiskLevel, SessionId, SessionStatus,
    SessionSummary, PROTOCOL_VERSION,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

#[test]
fn p0_1_cli_permission_mode_flag_is_parsed() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_nexus"))
        .args(["run", "--permission-mode", "full-access", "--help"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "nexus run must parse --permission-mode full-access; stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("--permission-mode"));
}

async fn read_frame(stream: &mut UnixStream, buf: &mut BytesMut) -> Option<WireFrame> {
    loop {
        if let Some(frame) = WireFrame::try_decode(buf).unwrap() {
            return Some(frame);
        }
        let n = stream.read_buf(buf).await.unwrap();
        if n == 0 {
            return None;
        }
    }
}

async fn write_frame(stream: &mut UnixStream, tag: FrameTag, channel_id: u32, payload: &[u8]) {
    let encoded = WireFrame {
        tag,
        channel_id,
        payload: Bytes::copy_from_slice(payload),
    }
    .encode()
    .unwrap();
    stream.write_all(&encoded).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn p0_1_headless_ask_approval_exits_nonzero_without_transport_error() {
    let root = tempfile::tempdir().unwrap();
    let sock_dir = tempfile::Builder::new()
        .prefix("nx-p01-")
        .tempdir_in("/tmp")
        .unwrap();
    let sock = sock_dir.path().join("nexusd-ui.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = BytesMut::with_capacity(FRAME_HEADER_LEN + 4096);
        let mut session: Option<SessionSummary> = None;
        let mut done_rx = done_rx;
        loop {
            tokio::select! {
                _ = &mut done_rx => break,
                maybe = read_frame(&mut stream, &mut buf) => {
                    let Some(frame) = maybe else { break; };
                    if frame.tag != FrameTag::ControlRpc { continue; }
                    let req: ClientRequest = serde_json::from_slice(&frame.payload).unwrap();
                    match req {
                        ClientRequest::Hello { .. } => {
                            let resp = ServerResponse::HelloAck {
                                protocol_version: PROTOCOL_VERSION,
                                daemon_boot_id: "v4-p01-mock".into(),
                                daemon_version: "0.1.0-test".into(),
                            };
                            write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&resp).unwrap()).await;
                        }
                        ClientRequest::CreateSession { project_id, title, workspace_root, .. } => {
                            let summary = SessionSummary {
                                session_id: SessionId::new(),
                                project_id,
                                title,
                                worktree_path: workspace_root.map(|p| p.display().to_string()),
                                branch: None,
                                status: SessionStatus::Idle,
                                state_rev: 1,
                                last_ledger_seq: 0,
                                last_stream_seq: 0,
                                updated_at_ms: 1,
                            };
                            session = Some(summary.clone());
                            let resp = ServerResponse::SessionCreated { summary };
                            write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&resp).unwrap()).await;
                        }
                        ClientRequest::AttachSession { .. } => {
                            let resp = ServerResponse::Attached {
                                summary: session.clone().unwrap(),
                                missed_events: Vec::new(),
                            };
                            write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&resp).unwrap()).await;
                        }
                        ClientRequest::SubmitPrompt { .. } => {
                            let summary = session.as_mut().unwrap();
                            summary.state_rev = 2;
                            let sid = summary.session_id.clone();
                            let ack = ServerResponse::CommandApplied {
                                command_id: CommandId::new(),
                                new_state_rev: 2,
                            };
                            write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&ack).unwrap()).await;
                            for (ledger_seq, state_rev, payload) in [
                                (1, 2, SemanticEventPayload::UserPromptCommitted { prompt: "request an edit".into() }),
                                (2, 3, SemanticEventPayload::ApprovalPending {
                                    request: ApprovalRequest {
                                        approval_id: ApprovalId::new(),
                                        session_id: sid.clone(),
                                        expected_state_rev: 3,
                                        risk_level: ConfigRiskLevel::L1Sensitive,
                                        title: "Approve edit".into(),
                                        summary: "edit requires approval".into(),
                                        diff_preview: None,
                                        created_at_ms: 1,
                                        expires_at_ms: None,
                                    },
                                }),
                            ] {
                                let ev = SemanticEvent { session_id: sid.clone(), ledger_seq, state_rev, payload };
                                write_frame(&mut stream, FrameTag::SemanticEvent, 0, &serde_json::to_vec(&ev).unwrap()).await;
                            }
                            // Keep stream open until the client finishes cleanly (never trigger false ERR_CLI_TRANSPORT).
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    let child = tokio::process::Command::new(env!("CARGO_BIN_EXE_nexus"))
        .args([
            "--socket",
            sock.to_str().unwrap(),
            "--no-auto-spawn",
            "--json",
            "run",
            "--idle-timeout-ms",
            "500",
            "--project",
            root.path().to_str().unwrap(),
            "request an edit",
        ])
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let output = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
        .await
        .expect("headless run must settle promptly on approval_pending")
        .unwrap();
    let _ = done_tx.send(());
    server.await.unwrap();

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !combined.contains("ERR_CLI_TRANSPORT"),
        "test server stayed open; must not fail with transport error: {combined}"
    );
    assert!(
        !output.status.success(),
        "headless Ask-mode run hitting approval_pending must exit non-zero (not silent exit 0): {combined}"
    );
    assert!(
        combined.contains("approval_pending") || combined.contains("ERR_HEADLESS_APPROVAL_REQUIRED"),
        "headless refusal must be explicit in output: {combined}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t13_acp_streaming_list_load_and_prompt() {
    let sock_dir = tempfile::Builder::new()
        .prefix("nx-acp-")
        .tempdir_in("/tmp")
        .unwrap();
    let sock = sock_dir.path().join("nexusd-ui.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let fixture_sid = SessionId::new();
    let fixture_sid_for_srv = fixture_sid.clone();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = BytesMut::with_capacity(FRAME_HEADER_LEN + 4096);
        let mut summary = SessionSummary {
            session_id: fixture_sid_for_srv.clone(),
            project_id: nexus_types::ProjectId::new(),
            title: "ACP fixture session".into(),
            worktree_path: None,
            branch: None,
            status: SessionStatus::Idle,
            state_rev: 1,
            last_ledger_seq: 0,
            last_stream_seq: 0,
            updated_at_ms: 1,
        };
        while let Some(frame) = read_frame(&mut stream, &mut buf).await {
            if frame.tag != FrameTag::ControlRpc {
                continue;
            }
            let req: ClientRequest = serde_json::from_slice(&frame.payload).unwrap();
            match req {
                ClientRequest::Hello { .. } => {
                    let resp = ServerResponse::HelloAck {
                        protocol_version: PROTOCOL_VERSION,
                        daemon_boot_id: "v4-acp-mock".into(),
                        daemon_version: "0.1.0-test".into(),
                    };
                    write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&resp).unwrap()).await;
                }
                ClientRequest::ListSessions => {
                    let resp = ServerResponse::SessionList {
                        sessions: vec![summary.clone()],
                    };
                    write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&resp).unwrap()).await;
                }
                ClientRequest::AttachSession { .. } => {
                    let resp = ServerResponse::Attached {
                        summary: summary.clone(),
                        missed_events: Vec::new(),
                    };
                    write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&resp).unwrap()).await;
                }
                ClientRequest::SubmitPrompt { prompt, .. } => {
                    summary.state_rev += 1;
                    let ack = ServerResponse::CommandApplied {
                        command_id: CommandId::new(),
                        new_state_rev: summary.state_rev,
                    };
                    write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&ack).unwrap()).await;
                    write_frame(&mut stream, FrameTag::TokenDelta, 0, b"streamed-acp-reply").await;
                    let done = SemanticEvent {
                        session_id: summary.session_id.clone(),
                        ledger_seq: 2,
                        state_rev: summary.state_rev + 1,
                        payload: SemanticEventPayload::TurnCompleted {
                            summary: format!("echo:{prompt}"),
                            usage: None,
                        },
                    };
                    write_frame(&mut stream, FrameTag::SemanticEvent, 0, &serde_json::to_vec(&done).unwrap()).await;
                }
                _ => {
                    let resp = ServerResponse::Error {
                        code: "ERR_UNHANDLED".into(),
                        message: "unexpected request".into(),
                    };
                    write_frame(&mut stream, FrameTag::ControlRpc, frame.channel_id, &serde_json::to_vec(&resp).unwrap()).await;
                }
            }
        }
    });

    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_nexus"))
        .args(["--socket", sock.to_str().unwrap(), "--no-auto-spawn", "acp"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let sid = fixture_sid.to_string();
    let payload = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{{}}}}\n\
         {{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"session/list\",\"params\":{{}}}}\n\
         {{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"session/load\",\"params\":{{\"session_id\":\"{sid}\"}}}}\n\
         {{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"session/prompt\",\"params\":{{\"session_id\":\"{sid}\",\"prompt\":\"ping\"}}}}\n"
    );
    child.stdin.take().unwrap().write_all(payload.as_bytes()).await.unwrap();

    let output = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
        .await
        .expect("ACP stdio must exit cleanly after stdin EOF")
        .unwrap();
    server.abort();

    assert!(
        output.status.success(),
        "ACP failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let msgs: Vec<serde_json::Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let init = msgs.iter().find(|m| m.get("id") == Some(&serde_json::json!(1))).expect("missing initialize response");
    assert_eq!(init["result"]["capabilities"]["streaming"], true, "ACP initialize must advertise streaming=true: {init}");
    let listed = msgs.iter().find(|m| m.get("id") == Some(&serde_json::json!(2))).expect("missing session/list response");
    assert!(listed["result"]["sessions"].is_array(), "session/list must return sessions: {listed}");
    let loaded = msgs.iter().find(|m| m.get("id") == Some(&serde_json::json!(3))).expect("missing session/load response");
    assert!(loaded.get("error").is_none() && loaded.get("result").is_some(), "session/load must succeed: {loaded}");
    assert!(
        stdout.contains("streamed-acp-reply") || msgs.iter().any(|m| m.get("method") == Some(&serde_json::json!("session/update"))),
        "session/prompt must stream live updates/completion over ACP: {stdout}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t13_mcp_server_control_plane_stdio() {
    let sock_dir = tempfile::Builder::new()
        .prefix("nx-mcp-")
        .tempdir_in("/tmp")
        .unwrap();
    let sock = sock_dir.path().join("nexusd-ui.sock");
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_nexus"))
        .args(["--socket", sock.to_str().unwrap(), "--no-auto-spawn", "mcp-server", "--stdio"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let payload = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"t3-orch\",\"version\":\"1.0\"}}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n";
    child.stdin.take().unwrap().write_all(payload).await.unwrap();

    let output = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
        .await
        .expect("nexus mcp-server --stdio must exit on stdin EOF")
        .unwrap();
    assert!(
        output.status.success(),
        "nexus mcp-server --stdio must exist and succeed; stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let list_resp = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|m| m.get("id") == Some(&serde_json::json!(2)))
        .expect("missing tools/list response");
    let names: Vec<&str> = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for required in ["config_get", "session_create", "mcp_list", "skill_list"] {
        assert!(
            names.contains(&required),
            "control-plane MCP server must expose {required}, got {names:?}"
        );
    }
}

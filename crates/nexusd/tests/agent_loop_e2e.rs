//! End-to-End Integration Suite for Track 1 Backend Reality Closure (`crates/nexusd`):
//! 1. Live `ClientRequest::SealSecret` (`openai.api_key`) + L1-approved `providers.openai.base_url`
//!    pointing at a real local `tokio::net::TcpListener` OpenAI SSE server -> `SubmitPrompt` streams
//!    live SSE `TokenDelta`s (`reasoning` + `assistant`), executes a real `fs_read` tool call on a
//!    temp workspace file, sends the file content back on Turn 2, and commits `TurnCompleted`!
//! 2. Embedded auto-boot `PtyShimServer` (`pty-shim.sock` `0600` + live `Ping` + clean shutdown).
//! 3. Bilingual (`zh-CN` vs `en-US`) zero-timeout offline fallback + deterministic `/read` and
//!    `/symbols` workspace inspection over real `nexusd` UDS.

use nexus_mcp::McpCallContext;
use nexus_protocol::{
    AttachCursor, ClientKind, ClientRequest, FrameTag, SemanticEvent, SemanticEventPayload,
    ServerResponse,
};
use nexus_pty_shim::{PtyShimClient, ShimRpcRequest, ShimRpcResponse};
use nexus_types::{
    ApprovalDecision, CallerOrigin, CommandId, ConfigPatchOp, PROTOCOL_VERSION, ProjectId,
    SessionId,
};
use nexus_vault::InMemoryKeyProvider;
use nexusd::{DaemonConfig, NexusDaemon, NexusUdsClient};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn read_http_post_json(stream: &mut tokio::net::TcpStream) -> (String, Value) {
    let mut buf = Vec::with_capacity(8192);
    let hdr_end = loop {
        let mut chunk = [0u8; 2048];
        let n = stream.read(&mut chunk).await.expect("read HTTP request");
        assert!(n > 0, "unexpected EOF reading HTTP headers");
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers_str = String::from_utf8_lossy(&buf[..hdr_end]).into_owned();
    let content_length = headers_str
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);

    while buf.len() < hdr_end + content_length {
        let mut chunk = [0u8; 2048];
        let n = stream.read(&mut chunk).await.expect("read HTTP body");
        assert!(n > 0, "unexpected EOF reading HTTP body");
        buf.extend_from_slice(&chunk[..n]);
    }

    let body_slice = &buf[hdr_end..hdr_end + content_length];
    let parsed: Value = serde_json::from_slice(body_slice).expect("valid JSON POST body");
    (headers_str, parsed)
}

async fn write_sse_response(stream: &mut tokio::net::TcpStream, sse_frames: &[String]) {
    let body = sse_frames.join("");
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream
        .write_all(header.as_bytes())
        .await
        .expect("write SSE headers");
    stream
        .write_all(body.as_bytes())
        .await
        .expect("write SSE body");
    stream.flush().await.expect("flush SSE response");
}

async fn collect_turn_until_completed(
    cli: &mut NexusUdsClient,
) -> (Vec<(String, String)>, String) {
    let mut deltas = Vec::new();
    let summary = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let frame = cli.next_pushed_frame().await.expect("pushed frame");
            match frame.tag {
                FrameTag::TokenDelta => {
                    let v: Value = serde_json::from_slice(&frame.payload).expect("delta json");
                    let lane = v["lane"].as_str().unwrap_or("").to_string();
                    let delta = v["delta"].as_str().unwrap_or("").to_string();
                    deltas.push((lane, delta));
                }
                FrameTag::SemanticEvent => {
                    let ev: SemanticEvent =
                        serde_json::from_slice(&frame.payload).expect("semantic event json");
                    if let SemanticEventPayload::TurnCompleted { summary, .. } = ev.payload {
                        return summary;
                    }
                }
                _ => {}
            }
        }
    })
    .await
    .expect("turn should complete within 10s");

    (deltas, summary)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_seal_secret_live_openai_sse_fs_read_tool_loop_and_auto_pty_shim() {
    let sock_tmp = TempDir::new_in("/tmp").unwrap();
    let data_tmp = TempDir::new().unwrap();
    let ws_tmp = TempDir::new().unwrap();

    // Create a real source file inside the isolated temp workspace.
    fs::create_dir_all(ws_tmp.path().join("src")).unwrap();
    let target_file = ws_tmp.path().join("src/secret_port.rs");
    fs::write(
        &target_file,
        "// Workspace fixture\npub const NEXUS_GATEWAY_PORT: u16 = 9443;\n",
    )
    .unwrap();

    // 1. Bind a real local TcpListener mock OpenAI `/v1/chat/completions` SSE server.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let http_turns = Arc::new(AtomicUsize::new(0));
    let http_turns_bg = http_turns.clone();

    let mock_sse_server = tokio::spawn(async move {
        // Turn 1: Verify sealed Bearer token + `fs_read` tool schema -> emit reasoning + `fs_read` tool call!
        let (mut s1, _) = listener.accept().await.unwrap();
        let (hdr1, body1) = read_http_post_json(&mut s1).await;
        assert!(
            hdr1.lines().any(|l| {
                l.to_ascii_lowercase()
                    .contains("authorization: bearer sk-live-e2e-test-777")
            }),
            "Turn 1 must carry unsealed Vault API key, got headers:\n{hdr1}"
        );
        let tools1 = body1["tools"].as_array().expect("tools array on turn 1");
        assert!(
            tools1
                .iter()
                .any(|t| t["function"]["name"] == "fs_read"),
            "Turn 1 must advertise Tier-0 fs_read tool"
        );
        http_turns_bg.fetch_add(1, Ordering::SeqCst);

        let turn1_sse = vec![
            format!(
                "data: {}\n\n",
                json!({
                    "id": "chatcmpl_turn1",
                    "model": "gpt-4.1",
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "role": "assistant",
                            "reasoning_content": "Reading src/secret_port.rs via fs_read..."
                        }
                    }]
                })
            ),
            format!(
                "data: {}\n\n",
                json!({
                    "id": "chatcmpl_turn1",
                    "model": "gpt-4.1",
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "id": "call_fs_read_1",
                                "type": "function",
                                "function": {
                                    "name": "fs_read",
                                    "arguments": "{\"path\":\"src/secret_port.rs\"}"
                                }
                            }]
                        }
                    }]
                })
            ),
            format!(
                "data: {}\n\n",
                json!({
                    "id": "chatcmpl_turn1",
                    "model": "gpt-4.1",
                    "choices": [{
                        "index": 0,
                        "delta": {},
                        "finish_reason": "tool_calls"
                    }],
                    "usage": { "prompt_tokens": 92, "completion_tokens": 24 }
                })
            ),
            "data: [DONE]\n\n".to_string(),
        ];
        write_sse_response(&mut s1, &turn1_sse).await;

        // Turn 2: Verify `fs_read` output was fed back into `messages` -> stream final answer!
        let (mut s2, _) = listener.accept().await.unwrap();
        let (_hdr2, body2) = read_http_post_json(&mut s2).await;
        let msgs2 = body2["messages"].as_array().expect("messages array on turn 2");
        let tool_msg = msgs2
            .iter()
            .find(|m| m["role"] == "tool" && m["tool_call_id"] == "call_fs_read_1")
            .expect("Turn 2 must contain tool result message for call_fs_read_1");
        let tool_content = tool_msg["content"].as_str().unwrap_or("");
        assert!(
            tool_content.contains("NEXUS_GATEWAY_PORT: u16 = 9443"),
            "Turn 2 tool result must contain real file content from disk, got: {tool_content}"
        );
        assert!(
            tool_content.contains("blake3_hex"),
            "Turn 2 tool result must include FsReadEngine blake3_hex metadata"
        );
        http_turns_bg.fetch_add(1, Ordering::SeqCst);

        let turn2_sse = vec![
            format!(
                "data: {}\n\n",
                json!({
                    "id": "chatcmpl_turn2",
                    "model": "gpt-4.1",
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "role": "assistant",
                            "content": "NEXUS_GATEWAY_PORT is "
                        }
                    }]
                })
            ),
            format!(
                "data: {}\n\n",
                json!({
                    "id": "chatcmpl_turn2",
                    "model": "gpt-4.1",
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "content": "9443 (verified from src/secret_port.rs)."
                        }
                    }]
                })
            ),
            format!(
                "data: {}\n\n",
                json!({
                    "id": "chatcmpl_turn2",
                    "model": "gpt-4.1",
                    "choices": [{
                        "index": 0,
                        "delta": {},
                        "finish_reason": "stop"
                    }],
                    "usage": { "prompt_tokens": 160, "completion_tokens": 16 }
                })
            ),
            "data: [DONE]\n\n".to_string(),
        ];
        write_sse_response(&mut s2, &turn2_sse).await;
    });

    // 2. Boot `NexusDaemon` with `pty_shim_socket: None` -> verify embedded `PtyShimServer` auto-boots!
    let cfg = DaemonConfig::new(data_tmp.path(), sock_tmp.path());
    assert!(cfg.pty_shim_socket.is_none());
    let keys = Arc::new(InMemoryKeyProvider::new());
    let daemon = NexusDaemon::boot(cfg.clone(), keys, None).await.unwrap();

    let expected_pty_sock = sock_tmp.path().join("pty-shim.sock");
    assert!(
        expected_pty_sock.exists(),
        "NexusDaemon::boot must auto-start embedded pty-shim.sock when config.pty_shim_socket is None"
    );
    let pty_mode = fs::metadata(&expected_pty_sock)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(pty_mode, 0o600, "auto-booted pty-shim.sock must enforce 0600 permissions");
    assert_eq!(
        daemon.ecosystem().pty_shim_socket(),
        Some(expected_pty_sock.as_path())
    );
    let pong = PtyShimClient::new(&expected_pty_sock)
        .call(&ShimRpcRequest::Ping)
        .await
        .unwrap();
    assert!(matches!(pong, ShimRpcResponse::Pong { .. }));

    daemon.ecosystem().set_env_secret_fallback(false);
    let policy_ref = daemon.policy().clone();
    let vault_ref = daemon.vault().clone();
    let storage_ref = daemon.storage().clone();
    let shutdown = daemon.shutdown_handle();
    let server_task = tokio::spawn(async move { daemon.run().await });

    // 3. Seal `openai.api_key` over UDS (`ClientRequest::SealSecret`) + L1-approve `providers.openai.base_url`!
    let mut cli = NexusUdsClient::connect(cfg.ui_socket_path()).await.unwrap();
    cli.request(&ClientRequest::Hello {
        protocol_version: PROTOCOL_VERSION,
        client_kind: ClientKind::CliTui,
        client_version: "0.1.0".into(),
    })
    .await
    .unwrap();

    let sealed = cli
        .request(&ClientRequest::SealSecret {
            command_id: CommandId::new(),
            cred_id: "openai.api_key".into(),
            provider_scope: "openai".into(),
            secret_value: "sk-live-e2e-test-777".into(),
        })
        .await
        .unwrap();
    assert!(matches!(sealed, ServerResponse::SecretSealed { .. }));

    // Route OpenAI primary via L0 patch + L1 human-approved custom base_url pointing to local mock SSE server.
    let l0_route = cli
        .request(&ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: vault_ref.current_revision().unwrap(),
            ops: vec![ConfigPatchOp::Set {
                path: vec!["routing".into(), "session_primary".into()],
                value: json!("gpt-4.1"),
            }],
        })
        .await
        .unwrap();
    assert!(matches!(l0_route, ServerResponse::CommandApplied { .. }));

    let l1_outcome = policy_ref
        .evaluate_config_patch(
            CallerOrigin::VerifiedHumanSurface,
            std::process::id(),
            None,
            1,
            vault_ref.current_revision().unwrap(),
            vec![ConfigPatchOp::Set {
                path: vec!["providers".into(), "custom_base_url".into()],
                value: json!(format!("http://{mock_addr}")),
            }],
            1_700_010_000,
        )
        .unwrap();
    let apr_id = match l1_outcome {
        nexus_policy::PolicyPatchOutcome::SuspendedForL1Approval {
            approval_request, ..
        } => approval_request.approval_id,
        other => panic!("expected SuspendedForL1Approval, got {other:?}"),
    };
    policy_ref
        .resolve_l1_config_approval(
            CallerOrigin::VerifiedHumanSurface,
            std::process::id(),
            &apr_id,
            ApprovalDecision::ApproveOnce,
            1_700_010_001,
        )
        .unwrap();

    // 4. Create session bound to `ws_tmp`, attach, and submit prompt triggering the 2-turn `fs_read` loop!
    let created = cli
        .request(&ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId(ws_tmp.path().to_string_lossy().into_owned()),
            title: "Live Agent Loop E2E".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    let (session_id, state_rev) = match created {
        ServerResponse::SessionCreated { summary } => (summary.session_id, summary.state_rev),
        other => panic!("unexpected: {other:?}"),
    };

    cli.request(&ClientRequest::AttachSession {
        session_id: session_id.clone(),
        cursor: AttachCursor::default(),
    })
    .await
    .unwrap();

    let submitted = cli
        .request(&ClientRequest::SubmitPrompt {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            expected_state_rev: state_rev,
            prompt: "Read src/secret_port.rs and report NEXUS_GATEWAY_PORT.".into(),
        })
        .await
        .unwrap();
    assert!(matches!(submitted, ServerResponse::CommandApplied { .. }));

    let (deltas, final_summary) = collect_turn_until_completed(&mut cli).await;
    mock_sse_server.await.unwrap();

    assert_eq!(
        http_turns.load(Ordering::SeqCst),
        2,
        "StateGraph agent loop must execute 2 LLM SSE turns across the fs_read tool call"
    );
    assert_eq!(
        final_summary,
        "NEXUS_GATEWAY_PORT is 9443 (verified from src/secret_port.rs)."
    );
    assert!(
        deltas
            .iter()
            .any(|(lane, d)| lane == "reasoning" && d.contains("Reading src/secret_port.rs")),
        "expected streamed reasoning TokenDelta, got: {deltas:?}"
    );
    let assistant_concat: String = deltas
        .iter()
        .filter(|(lane, _)| lane == "assistant")
        .map(|(_, d)| d.as_str())
        .collect();
    assert_eq!(
        assistant_concat,
        "NEXUS_GATEWAY_PORT is 9443 (verified from src/secret_port.rs)."
    );

    let checkpoints = storage_ref.list_checkpoints(&session_id).unwrap();
    assert!(
        checkpoints.len() >= 2,
        "expected >= 2 persisted StateGraph superstep checkpoints, got {}",
        checkpoints.len()
    );

    let _ = shutdown.send(true);
    server_task.await.unwrap().unwrap();
    assert!(
        !expected_pty_sock.exists(),
        "auto-booted pty-shim.sock must be cleaned up on daemon shutdown"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_bilingual_offline_fallback_and_deterministic_slash_workspace_inspection() {
    let sock_tmp = TempDir::new_in("/tmp").unwrap();
    let data_tmp = TempDir::new().unwrap();
    let ws_tmp = TempDir::new().unwrap();

    fs::write(
        ws_tmp.path().join("README.md"),
        "# Nexus Offline Demo\nZero-timeout deterministic local inspection.\n",
    )
    .unwrap();
    fs::write(
        ws_tmp.path().join("lib.rs"),
        "pub struct OfflineKernel;\npub fn boot_fast() -> bool { true }\n",
    )
    .unwrap();

    let cfg = DaemonConfig::new(data_tmp.path(), sock_tmp.path());
    let keys = Arc::new(InMemoryKeyProvider::new());
    let daemon = NexusDaemon::boot(cfg.clone(), keys, None).await.unwrap();

    // Isolate from any ambient developer shell API keys so offline fallback is 100% deterministic.
    daemon.ecosystem().set_env_secret_fallback(false);

    // Verify real MemoryMcpBackend & GitPrMcpBackend adapters on NexusEcosystemHub!
    let mcp_ctx = McpCallContext::new(SessionId::new(), CallerOrigin::VerifiedHumanSurface)
        .with_workspace_root(ws_tmp.path().to_path_buf());
    let git_status_err = daemon
        .ecosystem()
        .mcp_router()
        .call_tool(&mcp_ctx, "nexus-git-pr", "git_status_summary", json!({}))
        .await
        .expect_err("GitPrMcpBackend must return an explicit error on non-git workspace instead of synthetic ok");
    let git_err_msg = format!("{git_status_err:?}");
    assert!(
        git_err_msg.contains("git") || git_err_msg.contains("repository"),
        "expected git repository error, got: {git_err_msg}"
    );

    let mem_proposed = daemon
        .ecosystem()
        .mcp_router()
        .call_tool(
            &mcp_ctx,
            "nexus-memory",
            "memory_propose",
            json!({
                "tier": "global_memory",
                "kind": "preference",
                "title": "Prefer Rust 2024",
                "summary_card": "Always use Rust 2024 edition idioms.",
                "full_body": "Workspace uses Rust 2024 edition."
            }),
        )
        .await
        .unwrap();
    assert_eq!(mem_proposed["status"], "active");
    assert_eq!(
        daemon.memory().list_memories(None, None, None).unwrap().len(),
        1,
        "MemoryMcpBackend must persist directly into SQLite MemoryEngine"
    );

    let vault_ref = daemon.vault().clone();
    let shutdown = daemon.shutdown_handle();
    let server_task = tokio::spawn(async move { daemon.run().await });

    let mut cli = NexusUdsClient::connect(cfg.ui_socket_path()).await.unwrap();
    cli.request(&ClientRequest::Hello {
        protocol_version: PROTOCOL_VERSION,
        client_kind: ClientKind::CliTui,
        client_version: "0.1.0".into(),
    })
    .await
    .unwrap();

    let created = cli
        .request(&ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId(ws_tmp.path().to_string_lossy().into_owned()),
            title: "Bilingual Offline & Slash Session".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    let session_id = match created {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("unexpected: {other:?}"),
    };

    cli.request(&ClientRequest::AttachSession {
        session_id: session_id.clone(),
        cursor: AttachCursor::default(),
    })
    .await
    .unwrap();

    // 1. Default `ui.language = "zh-CN"` offline fallback mentioning `README.md` -> fast (< 250ms), Chinese guidance + real file preview!
    let rev1 = match cli
        .request(&ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap()
    {
        ServerResponse::Attached { summary, .. } => summary.state_rev,
        other => panic!("unexpected: {other:?}"),
    };
    let t0 = std::time::Instant::now();
    cli.request(&ClientRequest::SubmitPrompt {
        command_id: CommandId::new(),
        session_id: session_id.clone(),
        expected_state_rev: rev1,
        prompt: "请帮我查看 `README.md` 的内容".into(),
    })
    .await
    .unwrap();
    let (_zh_deltas, zh_summary) = collect_turn_until_completed(&mut cli).await;
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "offline fallback must complete fast with zero network timeouts"
    );
    assert!(zh_summary.contains("Nexus Offline Demo"));
    assert!(zh_summary.contains("nexus config set-secret openai.api_key"));
    assert!(zh_summary.contains("设置与安全"));

    // 2. Switch `ui.language = "en-US"` -> English offline fallback!
    let l0_en = cli
        .request(&ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: vault_ref.current_revision().unwrap(),
            ops: vec![ConfigPatchOp::Set {
                path: vec!["ui".into(), "language".into()],
                value: json!("en-US"),
            }],
        })
        .await
        .unwrap();
    assert!(matches!(l0_en, ServerResponse::CommandApplied { .. }));

    let rev2 = match cli
        .request(&ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap()
    {
        ServerResponse::Attached { summary, .. } => summary.state_rev,
        other => panic!("unexpected: {other:?}"),
    };
    cli.request(&ClientRequest::SubmitPrompt {
        command_id: CommandId::new(),
        session_id: session_id.clone(),
        expected_state_rev: rev2,
        prompt: "Hello in English mode".into(),
    })
    .await
    .unwrap();
    let (_en_deltas, en_summary) = collect_turn_until_completed(&mut cli).await;
    assert!(en_summary.contains("No live LLM API key is currently sealed"));
    assert!(en_summary.contains("Settings & Security"));

    // 3. Deterministic `/read README.md` and `/symbols lib.rs` over UDS!
    let rev3 = match cli
        .request(&ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap()
    {
        ServerResponse::Attached { summary, .. } => summary.state_rev,
        other => panic!("unexpected: {other:?}"),
    };
    cli.request(&ClientRequest::SubmitPrompt {
        command_id: CommandId::new(),
        session_id: session_id.clone(),
        expected_state_rev: rev3,
        prompt: "/read README.md".into(),
    })
    .await
    .unwrap();
    let (_read_deltas, read_summary) = collect_turn_until_completed(&mut cli).await;
    assert!(read_summary.contains("File `README.md`"));
    assert!(read_summary.contains("Zero-timeout deterministic local inspection."));

    let rev4 = match cli
        .request(&ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap()
    {
        ServerResponse::Attached { summary, .. } => summary.state_rev,
        other => panic!("unexpected: {other:?}"),
    };
    cli.request(&ClientRequest::SubmitPrompt {
        command_id: CommandId::new(),
        session_id: session_id.clone(),
        expected_state_rev: rev4,
        prompt: "/symbols lib.rs".into(),
    })
    .await
    .unwrap();
    let (_sym_deltas, sym_summary) = collect_turn_until_completed(&mut cli).await;
    assert!(sym_summary.contains("OfflineKernel"));
    assert!(sym_summary.contains("boot_fast"));

    let _ = shutdown.send(true);
    server_task.await.unwrap().unwrap();
}

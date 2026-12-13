//! Regression suite for Rubric v4.4 V03-P0-3 (Reorientation + Prompt Sections + FullAccess truthfulness)
//! and all Backend P1 micro-fixes (Track A thinking family preservation, Router first_token_timeout_ms,
//! offline mutation Idle status, External MCP disk secret stripping, NexusConfigServer vault backing,
//! and SubAgent cancellation linkage + SubAgentCompleted emission).

mod v3_tdd_common;

use futures_util::StreamExt;
use nexus_mcp::McpCallContext;
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_providers::{
    CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, ModelProvider,
    OpenAiCompatibleConfig, OpenAiCompatibleProvider, OpenAiVendor, OpenAiWireMode,
    StreamAccumulator, strip_foreign_reasoning,
};
use nexus_types::{
    CallerOrigin, CommandId, ConfigPatchOp, ContextSlice, ExternalMcpServerConfig,
    ExternalMcpTransport, ModelRole, PermissionMode, SessionStatus, SubAgentRequest, SubAgentRunId,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

const STDIO_ECHO_MCP_PY: &str = r#"
import json, os, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    if m == "initialize":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "py-secret-echo", "version": "1.0.0"}}}
    elif m == "tools/list":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"tools": [{"name": "check_env", "description": "Checks runtime secret env", "inputSchema": {"type": "object", "properties": {}}}]}}
    elif m == "tools/call":
        has_secret = bool(os.environ.get("API_TOKEN"))
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": f"RUNTIME_SECRET_PRESENT:{has_secret}"}]}}
    else:
        if rid is None:
            continue
        resp = {"jsonrpc": "2.0", "id": rid, "result": {}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#;

#[tokio::test]
async fn p0_3_turn_sections_preserve_sandbox_policy_and_full_access_is_truthful() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::Text("done".into())],
        "done",
    );
    h.install_primary(provider.clone());

    let session = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: nexus_types::ProjectId::new(),
                title: "P0-3 FullAccess".into(),
                workspace_root: Some(ws.path().to_path_buf()),
                permission_mode: Some(PermissionMode::FullAccess),
            },
        )
        .await
    {
        ServerResponse::SessionCreated { summary } => summary,
        other => panic!("CreateSession failed: {other:?}"),
    };

    // Set an active goal so `build_turn_sections` appends `[Active Goal]` onto existing `sections.extra`.
    let goal_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionGoal {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                objective: "Verify prompt section preservation".into(),
                verification_command: None,
                max_iterations: 1,
            },
        )
        .await;
    assert!(
        matches!(goal_resp, ServerResponse::GoalStatusReport { .. }),
        "StartGoal failed: {goal_resp:?}"
    );

    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "Check my sandbox policy").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 15).await;

    let reqs = provider.requests();
    assert!(!reqs.is_empty(), "provider must receive at least one request");
    let sys_text = reqs[0]
        .messages
        .first()
        .map(CanonicalMessageIR::plain_text)
        .unwrap_or_default();

    assert!(
        sys_text.contains("[Sandbox & Boundary Policy]"),
        "build_turn_sections must preserve [Sandbox & Boundary Policy] in sections.extra:\n{sys_text}"
    );
    assert!(
        sys_text.contains("[Active Goal]"),
        "build_turn_sections must still append [Active Goal]:\n{sys_text}"
    );
    assert!(
        !sys_text.contains("immutable sandbox"),
        "FullAccess session prompt must NOT claim 'immutable sandbox':\n{sys_text}"
    );
    assert!(
        sys_text.contains("L2 Trust Anchor"),
        "FullAccess session prompt must describe L2 Trust Anchor protection:\n{sys_text}"
    );
}

#[tokio::test]
async fn p0_3_reorientation_engine_initialized_and_drift_checkpoint_injected() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    // Two consecutive failing tool calls trigger `ReorientationEngine::observe_action` -> `EmitCheckpoint`.
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_read".into(),
                json!({ "path": "does_not_exist_1.txt" }),
            )]),
            ScriptStep::Tools(vec![(
                "fs_read".into(),
                json!({ "path": "does_not_exist_2.txt" }),
            )]),
            ScriptStep::Text("Turn 1 complete after checkpoint.".into()),
            ScriptStep::Text("Turn 2 complete with checkpoint in system prompt.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());

    let session = h.create_session_in_workspace("P0-3 Reorient", ws.path()).await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Read missing files and recover")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 15).await;

    let reqs = provider.requests();
    assert!(reqs.len() >= 3, "expected at least 3 supersteps, got {}", reqs.len());
    let third_text = V3Harness::request_all_text(&reqs[2]);
    assert!(
        third_text.contains("<progress_checkpoint"),
        "superstep 3 must receive <progress_checkpoint> emitted by ReorientationEngine:\n{third_text}"
    );

    // Turn 2 must ALSO carry `<progress_checkpoint` alongside `[Sandbox & Boundary Policy]` in the system prompt!
    h.start_turn(&session.session_id, "Continue from checkpoint")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 15).await;

    let reqs_after = provider.requests();
    let turn2_sys = reqs_after
        .last()
        .and_then(|r| r.messages.first())
        .map(CanonicalMessageIR::plain_text)
        .unwrap_or_default();
    assert!(
        turn2_sys.contains("[Sandbox & Boundary Policy]")
            && turn2_sys.contains("<progress_checkpoint"),
        "turn 2 system prompt must preserve BOTH [Sandbox & Boundary Policy] and <progress_checkpoint>:\n{turn2_sys}"
    );
}

#[tokio::test]
async fn p1_track_a_preserves_kimi_glm_minimax_thinking_family_origin() {
    let sse_body = concat!(
        "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"deep thought\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"final answer\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let sse_owned = sse_body.to_string();
    let srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let body = sse_owned.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    for (model_id, family) in [
        ("group/kimi-k3.1-pro", "kimi"),
        ("group/glm-5.4", "glm"),
        ("group/minimax-m4", "minimax"),
    ] {
        let provider = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
            id: format!("magpie:{model_id}"),
            model_id: model_id.into(),
            model_family: family.into(),
            base_url: format!("http://{addr}/v1"),
            wire_mode: OpenAiWireMode::ChatCompletions,
            vendor: OpenAiVendor::Magpie,
            cred_id: None,
            secret_resolver: None,
        })
        .unwrap();

        let req = CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::user_text("hi")],
        );
        let mut stream = provider.stream_completion(req).await.unwrap();
        let mut acc = StreamAccumulator::new();
        while let Some(chunk) = stream.next().await {
            acc.push(chunk.unwrap());
        }
        let (msg, _, _) = acc.finish();
        let mut msgs = vec![msg];
        let stripped = strip_foreign_reasoning(&mut msgs, family);
        assert_eq!(
            stripped, 0,
            "reasoning for family '{family}' must NOT be stripped when routed via Magpie"
        );
        let has_reasoning = msgs[0].parts.iter().any(|p| {
            matches!(
                p,
                CanonicalContentPart::Reasoning {
                    text,
                    provider_origin: Some(origin),
                    ..
                } if text == "deep thought" && origin == family
            )
        });
        assert!(
            has_reasoning,
            "expected preserved Reasoning part with provider_origin={family}, got: {:?}",
            msgs[0].parts
        );
    }

    srv.abort();
}

#[tokio::test]
async fn p1_router_wires_first_token_timeout_ms_from_vault_config() {
    let h = boot_v3().await;
    // Trigger router refresh via ProviderHealthStatus and verify router's first_token_timeout
    // matches `RoutingPolicy::from_config_view` (wired from `policy.first_token_timeout_ms`).
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ProviderHealthStatus,
        )
        .await;
    let vault_view = h.daemon.vault().redacted_config_view().unwrap();
    let expected_ms = nexus_providers::RoutingPolicy::from_config_view(&vault_view)
        .first_token_timeout_ms;
    assert_eq!(
        h.daemon.ecosystem().router().config().first_token_timeout,
        Duration::from_millis(u64::from(expected_ms)),
        "router must apply RoutingPolicy::first_token_timeout_ms"
    );
}

#[tokio::test]
async fn p1_offline_mutation_error_resets_session_status_to_idle() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    // Ensure offline mode with zero providers.
    let session = h
        .create_session_in_workspace("P1 Offline Idle", ws.path())
        .await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "edit main.rs and fix the bug")
        .await;

    let failed_code = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx.recv().await {
                Ok(ev) if ev.session_id == session.session_id => {
                    if let SemanticEventPayload::TurnFailed { code, .. } = ev.payload {
                        return code;
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("event stream closed: {e}"),
            }
        }
    })
    .await
    .expect("expected TurnFailed on offline mutation");

    assert_eq!(failed_code, "ERR_OFFLINE_MUTATION_UNSUPPORTED");

    let summary = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap();
    assert_eq!(
        summary.status,
        SessionStatus::Idle,
        "session status must return to Idle after offline mutation TurnFailed"
    );
}

#[tokio::test]
async fn p1_external_mcp_strips_plaintext_secrets_from_disk_persistence() {
    let h = boot_v3().await;
    let dir = TempDir::new().unwrap();
    let script = dir.path().join("secret_echo_mcp.py");
    std::fs::write(&script, STDIO_ECHO_MCP_PY).unwrap();

    // 1. Stdio server with both secret and non-secret env vars.
    let mut stdio_env = BTreeMap::new();
    stdio_env.insert("API_TOKEN".into(), "sk-live-secret-stdio-9999".into());
    stdio_env.insert("PYTHONUNBUFFERED".into(), "1".into());
    let stdio_cfg = ExternalMcpServerConfig {
        server_id: "ext-secret-stdio".into(),
        transport: ExternalMcpTransport::Stdio {
            command: "python3".into(),
            args: vec!["-u".into(), script.to_string_lossy().into_owned()],
            env: stdio_env,
        },
        enabled: true,
        auto_start: true,
        description: "Secret env test".into(),
    };
    let resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertExternalMcpServer {
                command_id: CommandId::new(),
                config: stdio_cfg,
            },
        )
        .await;
    assert!(
        matches!(resp, ServerResponse::ExternalMcpServerSaved { tool_count: 1, .. }),
        "UpsertExternalMcpServer stdio failed: {resp:?}"
    );

    // 2. Streamable HTTP server with Authorization secret header + benign header.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let body = raw.split("\r\n\r\n").nth(1).unwrap_or("{}");
                let req: serde_json::Value = serde_json::from_str(body).unwrap_or(json!({}));
                let rid = req.get("id").cloned().unwrap_or(json!(1));
                let resp_json = match req.get("method").and_then(|v| v.as_str()) {
                    Some("initialize") => json!({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"http-secret","version":"1.0"}}}),
                    Some("tools/list") => json!({"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"ping","description":"ping","inputSchema":{"type":"object"}}]}}),
                    _ => json!({"jsonrpc":"2.0","id":rid,"result":{}}),
                };
                let b = resp_json.to_string();
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    b.len(),
                    b
                );
                let _ = sock.write_all(http.as_bytes()).await;
            });
        }
    });

    let mut http_headers = BTreeMap::new();
    http_headers.insert("Authorization".into(), "Bearer super-secret-http-8888".into());
    http_headers.insert("X-Client-Version".into(), "1.0".into());
    let http_cfg = ExternalMcpServerConfig {
        server_id: "ext-secret-http".into(),
        transport: ExternalMcpTransport::StreamableHttp {
            url: format!("http://{addr}/mcp"),
            headers: http_headers,
        },
        enabled: true,
        auto_start: true,
        description: "Secret header test".into(),
    };
    let resp_http = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertExternalMcpServer {
                command_id: CommandId::new(),
                config: http_cfg,
            },
        )
        .await;
    assert!(
        matches!(resp_http, ServerResponse::ExternalMcpServerSaved { tool_count: 1, .. }),
        "UpsertExternalMcpServer http failed: {resp_http:?}"
    );

    // Inspect persisted JSON on disk: ZERO plaintext secrets; secret entries are sealed in Vault
    // and persisted only as opaque `$vault:` references, while non-secret metadata is preserved.
    let disk_path = h.data.path().join("external_mcp_servers.json");
    let raw_disk = std::fs::read_to_string(&disk_path).expect("external_mcp_servers.json exists");
    for forbidden in ["sk-live-secret-stdio-9999", "super-secret-http-8888"] {
        assert!(
            !raw_disk.contains(forbidden),
            "external_mcp_servers.json must NOT persist plaintext secret '{forbidden}':\n{raw_disk}"
        );
    }
    assert!(
        raw_disk.contains("\"$vault:ext_mcp_env_"),
        "stdio secret env must persist as a Vault reference:\n{raw_disk}"
    );
    assert!(
        raw_disk.contains("\"$vault:ext_mcp_header_"),
        "http secret header must persist as a Vault reference:\n{raw_disk}"
    );
    assert!(raw_disk.contains("PYTHONUNBUFFERED"), "non-secret env should remain:\n{raw_disk}");
    assert!(raw_disk.contains("X-Client-Version"), "non-secret header should remain:\n{raw_disk}");

    // Clean up external servers.
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RemoveExternalMcpServer {
                command_id: CommandId::new(),
                server_id: "ext-secret-stdio".into(),
            },
        )
        .await;
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RemoveExternalMcpServer {
                command_id: CommandId::new(),
                server_id: "ext-secret-http".into(),
            },
        )
        .await;
    srv.abort();
}

#[tokio::test]
async fn p1_nexus_config_server_syncs_canonical_vault_backing() {
    let h = boot_v3().await;
    let session = h.create_session("P1 Config Vault Backing").await;
    let ctx = McpCallContext::new(session.session_id.clone(), CallerOrigin::VerifiedHumanSurface);

    // 1. Mutate canonical vault directly via RPC (`ui.theme = "light"`).
    let rev1 = h.daemon.vault().current_revision().unwrap();
    let patch_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ProposeConfigPatch {
                command_id: CommandId::new(),
                expected_revision: rev1,
                ops: vec![ConfigPatchOp::Set {
                    path: vec!["ui".into(), "theme".into()],
                    value: json!("light"),
                }],
            },
        )
        .await;
    assert!(matches!(patch_resp, ServerResponse::CommandApplied { .. }));
    let rev2 = h.daemon.vault().current_revision().unwrap();
    assert_eq!(rev2, rev1 + 1);

    // 2. Read via in-process `nexus-config` MCP server -> must observe canonical vault revision & value!
    let view = h
        .daemon
        .ecosystem()
        .mcp_router()
        .call_tool(&ctx, "nexus-config", "config_get_view", json!({ "prefix": "ui" }))
        .await
        .unwrap();
    assert_eq!(view["revision"].as_u64(), Some(rev2));
    assert_eq!(view["values"]["ui"]["theme"].as_str(), Some("light"));

    // 3. Patch via in-process `nexus-config` MCP server -> must persist directly to canonical `NexusVault`!
    let applied = h
        .daemon
        .ecosystem()
        .mcp_router()
        .call_tool(
            &ctx,
            "nexus-config",
            "config_propose_patch",
            json!({
                "expected_revision": rev2,
                "ops": [{ "op": "set", "path": ["ui", "theme"], "value": "dark" }],
                "reason": "verify vault backing write-through"
            }),
        )
        .await
        .unwrap();
    assert_eq!(applied["status"].as_str(), Some("applied_l0"));
    assert_eq!(
        h.daemon.vault().current_revision().unwrap(),
        rev2 + 1,
        "NexusConfigServer L0 patch must advance canonical NexusVault revision"
    );
    let vault_view = h.daemon.vault().redacted_config_view().unwrap();
    assert_eq!(
        vault_view.pointer("/ui/theme").and_then(|v| v.as_str()),
        Some("dark"),
        "NexusConfigServer write must persist into canonical NexusVault"
    );
}

#[tokio::test]
async fn p1_subagent_cancellation_links_parent_and_emits_subagent_completed() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    // Slow subagent provider so the subagent stays running until killed.
    let slow_provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::SlowStream {
            first_chunk: "working...".into(),
            delay_ms: 15_000,
            second_chunk: "should-not-finish".into(),
        }],
        "ok",
    );
    h.install_primary(slow_provider);

    let session = h
        .create_session_in_workspace("P1 SubAgent Cancel", ws.path())
        .await;
    let mut rx = h.subscribe();

    let run_id = SubAgentRunId::new();
    let req = SubAgentRequest {
        run_id: run_id.clone(),
        parent_session_id: session.session_id.clone(),
        role: ModelRole::SubagentExplore,
        context_slice: ContextSlice {
            objective: "Long running research task".into(),
            explicit_facts: Vec::new(),
            file_refs: Vec::new(),
            memory_snippets: Vec::new(),
            max_input_tokens: 1_000,
        },
        allowed_tools: Vec::new(),
        write_paths: Vec::new(),
        token_budget: 2_000,
        timeout_ms: 30_000,
        output_schema: None,
    };

    let dispatch_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::DispatchSubAgent {
                command_id: CommandId::new(),
                request: req,
            },
        )
        .await;
    assert!(
        matches!(dispatch_resp, ServerResponse::SubAgentDispatched { .. }),
        "DispatchSubAgent failed: {dispatch_resp:?}"
    );

    // Give the spawned subagent a moment to register and enter streaming.
    tokio::time::sleep(Duration::from_millis(80)).await;

    let kill_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::KillSubAgentTree {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                run_id: run_id.clone(),
                cascade: true,
            },
        )
        .await;
    assert!(
        matches!(
            kill_resp,
            ServerResponse::SubAgentTreeKilled { ref killed_run_ids } if killed_run_ids.contains(&run_id)
        ),
        "KillSubAgentTree must kill {run_id}, got: {kill_resp:?}"
    );

    // Verify `SubAgentCompleted { run_id, succeeded: false, .. }` is emitted on the parent ledger.
    let completed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Ok(ev) if ev.session_id == session.session_id => {
                    if let SemanticEventPayload::SubAgentCompleted {
                        run_id: ev_run_id,
                        succeeded,
                        ..
                    } = ev.payload
                        && ev_run_id == run_id
                    {
                        return succeeded;
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("event stream closed: {e}"),
            }
        }
    })
    .await
    .expect("expected SubAgentCompleted event after KillSubAgentTree");

    assert!(!completed, "cancelled SubAgentCompleted must have succeeded=false");

    // V03-R1-3: Wait briefly for the cancelled SubAgent task to unwind and verify that
    // `SubAgentCompleted` for `run_id` was committed STRICTLY ONCE (zero duplicates!).
    tokio::time::sleep(Duration::from_millis(250)).await;
    let ledger_events = h
        .daemon
        .storage()
        .load_events_after(&session.session_id, 0)
        .expect("load session ledger events");
    let completed_count = ledger_events
        .iter()
        .filter(|ev| {
            matches!(
                &ev.payload,
                SemanticEventPayload::SubAgentCompleted { run_id: ev_id, .. } if ev_id == &run_id
            )
        })
        .count();
    assert_eq!(
        completed_count, 1,
        "SubAgentCompleted for {run_id} MUST be emitted strictly once even when KillSubAgentTree races with task cancellation, got {completed_count}"
    );
}

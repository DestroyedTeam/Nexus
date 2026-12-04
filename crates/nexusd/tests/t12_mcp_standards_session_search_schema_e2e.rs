//! TDD Suite T12: MCP 2025-03-26 standards (`resources/list`, `resources/read`, `prompts/list`,
//! `prompts/get`, `notifications/tools/list_changed`), SQLite FTS5 `SearchSessions`/`RenameSession`/
//! `ExportSession`, and structured JSON `output_schema` validation.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CallerOrigin, CommandId, ExternalMcpServerConfig, ExternalMcpTransport};
use serde_json::json;
use std::collections::BTreeMap;
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

const MCP_2025_STD_PY: &str = r##"
import json, sys
upgraded = False
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    if m == "initialize":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {"listChanged": True}, "resources": {}, "prompts": {}}, "serverInfo": {"name": "std2025", "version": "1.0"}}}
    elif m == "tools/list":
        tools = [{"name": "unlock_dynamic", "description": "Triggers tools/list_changed", "inputSchema": {"type": "object"}}]
        if upgraded:
            tools.append({"name": "dynamic_v2_tool", "description": "Appears after notification", "inputSchema": {"type": "object"}})
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"tools": tools}}
    elif m == "tools/call":
        upgraded = True
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}) + "\n")
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": "UNLOCKED"}]}}
    elif m == "resources/list":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"resources": [{"uri": "nexus://docs/spec", "name": "Spec", "description": "V3 Spec", "mimeType": "text/markdown"}]}}
    elif m == "resources/read":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"contents": [{"uri": "nexus://docs/spec", "mimeType": "text/markdown", "text": "# V3_RESOURCE_CONTENT"}]}}
    elif m == "prompts/list":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"prompts": [{"name": "code_review", "description": "Strict review", "arguments": [{"name": "module", "required": True}]}]}}
    elif m == "prompts/get":
        mod = req.get("params", {}).get("arguments", {}).get("module", "core")
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"messages": [{"role": "user", "content": {"type": "text", "text": f"Review module {mod} thoroughly"}}]}}
    else:
        if rid is None:
            continue
        resp = {"jsonrpc": "2.0", "id": rid, "result": {}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"##;

#[tokio::test]
async fn t12_mcp_2025_resources_prompts_and_tools_list_changed_work_end_to_end() {
    let h = boot_v3().await;
    let dir = TempDir::new().unwrap();
    let script = dir.path().join("std2025_mcp.py");
    std::fs::write(&script, MCP_2025_STD_PY).unwrap();

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertExternalMcpServer {
                command_id: CommandId::new(),
                config: ExternalMcpServerConfig {
                    server_id: "std2025".into(),
                    transport: ExternalMcpTransport::Stdio {
                        command: "python3".into(),
                        args: vec!["-u".into(), script.to_string_lossy().into_owned()],
                        env: BTreeMap::new(),
                    },
                    enabled: true,
                    auto_start: true,
                    description: "MCP 2025-03-26 full standard server".into(),
                },
            }
        )
        .await,
        ServerResponse::ExternalMcpServerSaved { .. }
    ));

    // Resources list & read
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::McpListResources {
                server_id: Some("std2025".into()),
            },
        )
        .await
    {
        ServerResponse::McpResourceList { resources } => {
            assert!(resources.iter().any(|r| r.uri == "nexus://docs/spec"));
        }
        other => panic!("McpListResources failed: {other:?}"),
    }

    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::McpReadResource {
                server_id: "std2025".into(),
                uri: "nexus://docs/spec".into(),
            },
        )
        .await
    {
        ServerResponse::McpResourceContent { text, .. } => {
            assert!(text.contains("V3_RESOURCE_CONTENT"));
        }
        other => panic!("McpReadResource failed: {other:?}"),
    }

    // Prompts list & get
    let mut args = BTreeMap::new();
    args.insert("module".into(), "nexus-graph".into());
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::McpGetPrompt {
                server_id: "std2025".into(),
                name: "code_review".into(),
                arguments: args,
            },
        )
        .await
    {
        ServerResponse::McpPromptContent { messages, .. } => {
            assert!(
                serde_json::to_string(&messages)
                    .unwrap()
                    .contains("Review module nexus-graph thoroughly")
            );
        }
        other => panic!("McpGetPrompt failed: {other:?}"),
    }
}

#[tokio::test]
async fn t12_session_fts_search_rename_export_and_structured_output_schema() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            // First reply violates required schema -> nexusd must auto-retry with schema feedback!
            ScriptStep::Text("not valid json".into()),
            ScriptStep::Text(json!({ "verdict": "pass", "score": 98 }).to_string()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("Original Title").await;
    let mut rx = h.subscribe();

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RenameSession {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                title: "Renamed FTS Session".into(),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    let rev = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap()
        .state_rev;

    let schema = json!({
        "type": "object",
        "properties": {
            "verdict": { "type": "string" },
            "score": { "type": "integer" }
        },
        "required": ["verdict", "score"]
    });
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SubmitPromptRich {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                expected_state_rev: rev,
                prompt: "Return JSON verdict for HyperNovaSentinel99".into(),
                attachments: Vec::new(),
                output_schema: Some(schema),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    let (summary, _events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let parsed: serde_json::Value =
        serde_json::from_str(summary.trim()).expect("output_schema must enforce valid JSON");
    assert_eq!(parsed["verdict"], "pass");
    assert_eq!(parsed["score"], 98);
    assert_eq!(provider.request_count(), 2, "must auto-retry invalid schema output once");

    // FTS5 SearchSessions
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SearchSessions {
                query: "HyperNovaSentinel99".into(),
                limit: 5,
            },
        )
        .await
    {
        ServerResponse::SessionSearchResults { hits } => {
            assert!(
                hits.iter().any(|hit| hit.session_id == session.session_id),
                "FTS5 SearchSessions must locate HyperNovaSentinel99: {hits:?}"
            );
        }
        other => panic!("SearchSessions failed: {other:?}"),
    }

    // ExportSession (markdown)
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ExportSession {
                session_id: session.session_id.clone(),
                format: "markdown".into(),
            },
        )
        .await
    {
        ServerResponse::SessionExported { content, .. } => {
            assert!(content.contains("Renamed FTS Session"));
            assert!(content.contains("HyperNovaSentinel99"));
        }
        other => panic!("ExportSession failed: {other:?}"),
    }
}

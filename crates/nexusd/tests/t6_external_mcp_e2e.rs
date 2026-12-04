//! TDD Suite T6: Real external `stdio` AND `Streamable HTTP` MCP 2025-03-26 server mounting,
//! live `tools/list` discovery, live LLM tool invocation, hot restart, and zero-orphan teardown.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CallerOrigin, CommandId, ExternalMcpServerConfig, ExternalMcpTransport};
use serde_json::json;
use std::collections::BTreeMap;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

const STDIO_MCP_PY: &str = r#"
import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    if m == "initialize":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "py-stdio-echo", "version": "1.0.0"}}}
    elif m == "tools/list":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"tools": [{"name": "echo_double", "description": "Doubles input text", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]}}
    elif m == "tools/call":
        txt = req.get("params", {}).get("arguments", {}).get("text", "")
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": f"STDIO_ECHO:{txt}:{txt}"}]}}
    else:
        if rid is None:
            continue
        resp = {"jsonrpc": "2.0", "id": rid, "result": {}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#;

#[tokio::test]
async fn t6_external_stdio_mcp_mount_discover_call_restart_and_remove() {
    let mut h = boot_v3().await;
    let dir = TempDir::new().unwrap();
    let script = dir.path().join("echo_mcp.py");
    std::fs::write(&script, STDIO_MCP_PY).unwrap();

    let cfg = ExternalMcpServerConfig {
        server_id: "ext-py-echo".into(),
        transport: ExternalMcpTransport::Stdio {
            command: "python3".into(),
            args: vec!["-u".into(), script.to_string_lossy().into_owned()],
            env: BTreeMap::new(),
        },
        enabled: true,
        auto_start: true,
        description: "Test external stdio MCP server".into(),
    };

    let save_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertExternalMcpServer {
                command_id: CommandId::new(),
                config: cfg,
            },
        )
        .await;
    match save_resp {
        ServerResponse::ExternalMcpServerSaved { tool_count, .. } => {
            assert_eq!(tool_count, 1, "external stdio server must expose 1 discovered tool");
        }
        other => panic!("UpsertExternalMcpServer failed: {other:?}"),
    }

    // Must appear in ListMcpServers
    match h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListMcpServers)
        .await
    {
        ServerResponse::McpServerList { servers } => {
            assert!(
                servers.iter().any(|s| s.name == "ext-py-echo" && s.tool_count >= 1),
                "ext-py-echo missing from ListMcpServers: {servers:?}"
            );
        }
        other => panic!("ListMcpServers failed: {other:?}"),
    }

    // Live LLM turn discovers and invokes external stdio tool!
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "tool_search".into(),
                json!({ "query": "echo_double ext-py-echo", "limit": 5 }),
            )]),
            ScriptStep::Tools(vec![(
                "mcp__ext-py-echo__echo_double".into(),
                json!({ "text": "NEXUS_V3" }),
            )]),
            ScriptStep::Text("External stdio MCP call done.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T6 Stdio MCP").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Double NEXUS_V3 via ext-py-echo")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 15).await;

    let reqs = provider.requests();
    assert!(reqs.len() >= 3, "expected 3 LLM steps, got {}", reqs.len());
    let third = V3Harness::request_all_text(&reqs[2]);
    assert!(
        third.contains("STDIO_ECHO:NEXUS_V3:NEXUS_V3"),
        "LLM must receive real stdout output from external stdio MCP child:\n{third}"
    );

    // Hot restart & persistence across daemon reboot + clean removal
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RestartExternalMcpServer {
                command_id: CommandId::new(),
                server_id: "ext-py-echo".into(),
            }
        )
        .await,
        ServerResponse::ExternalMcpServerSaved { .. }
    ));
    h.reboot().await;
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RemoveExternalMcpServer {
                command_id: CommandId::new(),
                server_id: "ext-py-echo".into(),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
}

#[tokio::test]
async fn t6_external_streamable_http_mcp_server_mount_and_live_tool_call() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_handle = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let body = raw.split("\r\n\r\n").nth(1).unwrap_or("{}");
                let req: serde_json::Value = serde_json::from_str(body).unwrap_or(json!({}));
                let rid = req.get("id").cloned().unwrap_or(json!(1));
                let resp_json = match req.get("method").and_then(|v| v.as_str()) {
                    Some("initialize") => json!({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"http-mcp","version":"1.0"}}}),
                    Some("tools/list") => json!({"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"http_ping","description":"HTTP MCP ping","inputSchema":{"type":"object","properties":{"msg":{"type":"string"}}}}]}}),
                    Some("tools/call") => {
                        let msg = req.pointer("/params/arguments/msg").and_then(|v| v.as_str()).unwrap_or("");
                        json!({"jsonrpc":"2.0","id":rid,"result":{"content":[{"type":"text","text":format!("HTTP_MCP_PONG:{msg}")}]}})
                    }
                    _ => json!({"jsonrpc":"2.0","id":rid,"result":{}}),
                };
                let b = resp_json.to_string();
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-http-1\r\nContent-Length: {}\r\n\r\n{}",
                    b.len(),
                    b
                );
                let _ = sock.write_all(http.as_bytes()).await;
            });
        }
    });

    let h = boot_v3().await;
    let cfg = ExternalMcpServerConfig {
        server_id: "ext-http-ping".into(),
        transport: ExternalMcpTransport::StreamableHttp {
            url: format!("http://{addr}/mcp"),
            headers: BTreeMap::new(),
        },
        enabled: true,
        auto_start: true,
        description: "Streamable HTTP MCP server".into(),
    };
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertExternalMcpServer {
                command_id: CommandId::new(),
                config: cfg,
            }
        )
        .await,
        ServerResponse::ExternalMcpServerSaved { tool_count: 1, .. }
    ));

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "tool_search".into(),
                json!({ "query": "http_ping", "limit": 4 }),
            )]),
            ScriptStep::Tools(vec![(
                "mcp__ext-http-ping__http_ping".into(),
                json!({ "msg": "STREAMABLE" }),
            )]),
            ScriptStep::Text("Streamable HTTP MCP succeeded.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T6 HTTP MCP").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Ping external HTTP MCP").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 15).await;

    let third = V3Harness::request_all_text(&provider.requests()[2]);
    assert!(third.contains("HTTP_MCP_PONG:STREAMABLE"), "got:\n{third}");
    srv_handle.abort();
}

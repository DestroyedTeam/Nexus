//! Reserved `nexus acp` stdio JSON-RPC 2.0 entrypoint bridging IDE clients (Zed/JetBrains)
//! directly to `nexusd` via `NexusClient` with zero embedded agent loop.

use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::{CommandId, PROTOCOL_VERSION, ProjectId, SessionId};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::transport::{NexusClient, TransportError};

pub const MAX_ACP_LINE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<serde_json::Value>,
    method: String,
    #[serde(default)]
    params: serde_json::Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<serde_json::Value>,
}

pub async fn execute_acp_stdio(client: &NexusClient) -> Result<(), TransportError> {
    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut stdout = tokio::io::stdout();
    let mut line_buf = Vec::with_capacity(4096);

    loop {
        line_buf.clear();
        let n = (&mut stdin)
            .take((MAX_ACP_LINE_BYTES + 1) as u64)
            .read_until(b'\n', &mut line_buf)
            .await?;
        if n == 0 {
            break;
        }
        if line_buf.len() > MAX_ACP_LINE_BYTES && !line_buf.ends_with(b"\n") {
            let resp = JsonRpcResponse {
                jsonrpc: "2.0",
                id: serde_json::Value::Null,
                result: None,
                error: Some(serde_json::json!({
                    "code": -32600,
                    "message": "JSON-RPC line exceeds 4 MiB limit",
                })),
            };
            write_rpc(&mut stdout, &resp).await?;
            break;
        }

        let Ok(raw_str) = std::str::from_utf8(&line_buf) else {
            let resp = JsonRpcResponse {
                jsonrpc: "2.0",
                id: serde_json::Value::Null,
                result: None,
                error: Some(serde_json::json!({ "code": -32700, "message": "invalid UTF-8" })),
            };
            write_rpc(&mut stdout, &resp).await?;
            continue;
        };

        let trimmed = raw_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(err) => {
                let resp = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: serde_json::Value::Null,
                    result: None,
                    error: Some(serde_json::json!({ "code": -32700, "message": err.to_string() })),
                };
                write_rpc(&mut stdout, &resp).await?;
                continue;
            }
        };

        let should_exit = req.method == "shutdown" || req.method == "exit";

        let Some(id) = req.id else {
            if should_exit {
                break;
            }
            continue;
        };

        let response = handle_acp_method(client, id, &req.method, &req.params).await;
        write_rpc(&mut stdout, &response).await?;
        if should_exit {
            break;
        }
    }
    Ok(())
}

async fn handle_acp_method(
    client: &NexusClient,
    id: serde_json::Value,
    method: &str,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    match method {
        "initialize" => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(serde_json::json!({
                "protocolVersion": "2026-01",
                "nexusProtocolVersion": PROTOCOL_VERSION,
                "agentInfo": {
                    "name": "nexus-acp-bridge",
                    "version": env!("CARGO_PKG_VERSION"),
                    "surface": "thin-stdio-over-nexusd",
                },
                "capabilities": {
                    "sessions": true,
                    "streaming": false,
                }
            })),
            error: None,
        },
        "session/new" => {
            let title = params
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("ACP Session")
                .to_string();
            match client
                .request(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: ProjectId("prj_acp".into()),
                    title,
                    workspace_root: None,
                    permission_mode: None,
                })
                .await
            {
                Ok(ServerResponse::SessionCreated { summary }) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: Some(serde_json::to_value(summary).unwrap_or_default()),
                    error: None,
                },
                Ok(other) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: None,
                    error: Some(
                        serde_json::json!({ "code": -32000, "message": format!("{other:?}") }),
                    ),
                },
                Err(err) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: None,
                    error: Some(serde_json::json!({ "code": -32603, "message": err.to_string() })),
                },
            }
        }
        "session/prompt" => {
            let sid = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let prompt = params
                .get("prompt")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let session_id = SessionId(sid);
            let state_rev = match client
                .request(ClientRequest::AttachSession {
                    session_id: session_id.clone(),
                    cursor: AttachCursor::default(),
                })
                .await
            {
                Ok(ServerResponse::Attached { summary, .. }) => summary.state_rev,
                Ok(ServerResponse::Error { code, message }) => {
                    return JsonRpcResponse {
                        jsonrpc: "2.0",
                        id,
                        result: None,
                        error: Some(serde_json::json!({
                            "code": -32002,
                            "message": format!("[{code}] {message}"),
                        })),
                    };
                }
                Ok(other) => {
                    return JsonRpcResponse {
                        jsonrpc: "2.0",
                        id,
                        result: None,
                        error: Some(serde_json::json!({
                            "code": -32002,
                            "message": format!("{other:?}"),
                        })),
                    };
                }
                Err(err) => {
                    return JsonRpcResponse {
                        jsonrpc: "2.0",
                        id,
                        result: None,
                        error: Some(
                            serde_json::json!({ "code": -32603, "message": err.to_string() }),
                        ),
                    };
                }
            };
            match client
                .request(ClientRequest::SubmitPrompt {
                    command_id: CommandId::new(),
                    session_id,
                    expected_state_rev: state_rev,
                    prompt,
                })
                .await
            {
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev,
                }) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: Some(serde_json::json!({
                        "command_id": command_id,
                        "new_state_rev": new_state_rev,
                    })),
                    error: None,
                },
                Ok(other) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: None,
                    error: Some(
                        serde_json::json!({ "code": -32001, "message": format!("{other:?}") }),
                    ),
                },
                Err(err) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: None,
                    error: Some(serde_json::json!({ "code": -32603, "message": err.to_string() })),
                },
            }
        }
        "ping" | "shutdown" | "exit" => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(serde_json::json!({ "ok": true })),
            error: None,
        },
        other => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(serde_json::json!({
                "code": -32601,
                "message": format!("method not found: {other}"),
            })),
        },
    }
}

async fn write_rpc(
    stdout: &mut tokio::io::Stdout,
    resp: &JsonRpcResponse,
) -> Result<(), TransportError> {
    let mut line = serde_json::to_vec(resp).map_err(nexus_protocol::ProtocolError::Serde)?;
    line.push(b'\n');
    stdout.write_all(&line).await?;
    stdout.flush().await?;
    Ok(())
}

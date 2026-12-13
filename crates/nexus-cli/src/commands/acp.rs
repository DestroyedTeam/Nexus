//! Agent Client Protocol (ACP v1) stdio JSON-RPC 2.0 bridge connecting IDE/orchestrator hosts
//! (Zed, JetBrains, T3 Code) directly to `nexusd` via `NexusClient` with zero embedded agent loop.

use nexus_protocol::{AttachCursor, ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{
    ApprovalDecision, CommandId, PROTOCOL_VERSION, PermissionMode, ProjectId, PromptAttachment,
    SessionId, ToolCallStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, oneshot, watch};
use tokio::task::JoinSet;

use crate::commands::run::derive_project_id;
use crate::transport::{ClientStreamItem, NexusClient, TokenLane, TransportError};

pub const MAX_ACP_LINE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct JsonRpcIncoming {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: Option<String>,
    #[serde(default)]
    params: Value,
    result: Option<Value>,
    error: Option<Value>,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Value>,
}

struct AcpBridgeState {
    client: NexusClient,
    stdout: Mutex<tokio::io::Stdout>,
    active_cancels: Mutex<HashMap<SessionId, watch::Sender<bool>>>,
    pending_host_rpcs: Mutex<HashMap<String, oneshot::Sender<Result<Value, Value>>>>,
    next_host_rpc_id: AtomicU64,
}

impl AcpBridgeState {
    fn new(client: NexusClient) -> Self {
        Self {
            client,
            stdout: Mutex::new(tokio::io::stdout()),
            active_cancels: Mutex::new(HashMap::new()),
            pending_host_rpcs: Mutex::new(HashMap::new()),
            next_host_rpc_id: AtomicU64::new(1),
        }
    }

    async fn write_json_line(&self, value: &impl Serialize) -> Result<(), TransportError> {
        let mut line = serde_json::to_vec(value).map_err(nexus_protocol::ProtocolError::Serde)?;
        line.push(b'\n');
        let mut out = self.stdout.lock().await;
        out.write_all(&line).await?;
        out.flush().await?;
        Ok(())
    }

    async fn send_update(&self, session_id: &SessionId, update: Value) -> Result<(), TransportError> {
        self.write_json_line(&json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": update,
            }
        }))
        .await
    }

    async fn request_host_rpc(
        &self,
        method: &str,
        params: Value,
        timeout: std::time::Duration,
    ) -> Result<Value, String> {
        let seq = self.next_host_rpc_id.fetch_add(1, Ordering::Relaxed);
        let req_id = format!("nexus-acp-req-{seq}");
        let (tx, rx) = oneshot::channel();
        self.pending_host_rpcs.lock().await.insert(req_id.clone(), tx);
        if let Err(err) = self
            .write_json_line(&json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": method,
                "params": params,
            }))
            .await
        {
            self.pending_host_rpcs.lock().await.remove(&req_id);
            return Err(err.to_string());
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(val))) => Ok(val),
            Ok(Ok(Err(rpc_err))) => Err(rpc_err.to_string()),
            Ok(Err(_)) => Err("ACP host closed permission channel".to_string()),
            Err(_) => {
                self.pending_host_rpcs.lock().await.remove(&req_id);
                Err("ACP host permission request timed out".to_string())
            }
        }
    }

    async fn cancel_session(&self, session_id: &SessionId) {
        if let Some(tx) = self.active_cancels.lock().await.get(session_id).cloned() {
            let _ = tx.send(true);
        }
        let _ = self
            .client
            .request(ClientRequest::CancelTurn {
                command_id: CommandId::new(),
                session_id: session_id.clone(),
                reason: Some("acp_session_cancel".to_string()),
            })
            .await;
    }
}

/// Parses ACP `params.prompt` supporting BOTH standard ACP `ContentBlock[]` arrays
/// (`text`, `image`, `resource`, `resource_link`) AND legacy plain string prompts.
pub fn parse_acp_prompt_blocks(params: &Value) -> (String, Vec<PromptAttachment>) {
    let Some(prompt_val) = params.get("prompt") else {
        return (String::new(), Vec::new());
    };
    if let Some(s) = prompt_val.as_str() {
        return (s.to_string(), Vec::new());
    }
    let Some(blocks) = prompt_val.as_array() else {
        return (String::new(), Vec::new());
    };
    let mut text_parts: Vec<String> = Vec::new();
    let mut attachments: Vec<PromptAttachment> = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
        match block_type {
            "text" => {
                if let Some(t) = block.get("text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    text_parts.push(t.to_string());
                }
            }
            "image" => {
                let mime = block
                    .get("mimeType")
                    .or_else(|| block.get("mime_type"))
                    .and_then(Value::as_str)
                    .unwrap_or("image/png")
                    .to_string();
                if let Some(data) = block.get("data").and_then(Value::as_str)
                    && !data.trim().is_empty()
                {
                    attachments.push(PromptAttachment {
                        kind: "image".to_string(),
                        name: format!("acp-image-{idx}"),
                        mime_type: mime,
                        data_base64: Some(data.to_string()),
                        file_path: None,
                    });
                } else if let Some(uri) = block.get("uri").and_then(Value::as_str)
                    && let Some(path) = uri.strip_prefix("file://")
                {
                    attachments.push(PromptAttachment {
                        kind: "image".to_string(),
                        name: format!("acp-image-{idx}"),
                        mime_type: mime,
                        data_base64: None,
                        file_path: Some(path.to_string()),
                    });
                }
            }
            "resource" => {
                if let Some(res) = block.get("resource") {
                    let uri = res.get("uri").and_then(Value::as_str).unwrap_or("resource");
                    if let Some(t) = res.get("text").and_then(Value::as_str) {
                        text_parts.push(format!("<resource uri=\"{uri}\">\n{t}\n</resource>"));
                    } else if let Some(blob) = res.get("blob").and_then(Value::as_str) {
                        let mime = res
                            .get("mimeType")
                            .and_then(Value::as_str)
                            .unwrap_or("application/octet-stream");
                        attachments.push(PromptAttachment {
                            kind: if mime.starts_with("image/") {
                                "image".into()
                            } else {
                                "file".into()
                            },
                            name: uri.to_string(),
                            mime_type: mime.to_string(),
                            data_base64: Some(blob.to_string()),
                            file_path: None,
                        });
                    }
                }
            }
            "resource_link" => {
                let uri = block.get("uri").and_then(Value::as_str).unwrap_or("");
                let name = block.get("name").and_then(Value::as_str).unwrap_or(uri);
                if !uri.is_empty() {
                    text_parts.push(format!("[Resource: {name} ({uri})]"));
                }
            }
            _ => {
                if let Some(t) = block.get("text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    text_parts.push(t.to_string());
                }
            }
        }
    }
    (text_parts.join("\n"), attachments)
}

fn parse_permission_mode_acp(raw: &str) -> Option<PermissionMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "plan" | "read_only" | "readonly" => Some(PermissionMode::Plan),
        "ask" | "default" => Some(PermissionMode::Ask),
        "auto-edit" | "auto_edit" | "autoedit" | "accept_edits" => Some(PermissionMode::AutoEdit),
        "full-access" | "full_access" | "fullaccess" | "bypass_permissions" => {
            Some(PermissionMode::FullAccess)
        }
        _ => None,
    }
}

pub fn build_initialize_result() -> Value {
    json!({
        "protocolVersion": 1,
        "nexusProtocolVersion": PROTOCOL_VERSION,
        "agentInfo": {
            "name": "nexus-acp-bridge",
            "title": "Nexus AI Harness",
            "version": env!("CARGO_PKG_VERSION"),
            "surface": "thin-stdio-over-nexusd",
        },
        "agentCapabilities": {
            "loadSession": true,
            "promptCapabilities": {
                "image": true,
                "audio": false,
                "embeddedContext": true,
            },
            "mcpCapabilities": {
                "http": false,
                "sse": false,
            },
        },
        "capabilities": {
            "sessions": true,
            "streaming": true,
        },
        "authMethods": [],
    })
}

pub async fn execute_acp_stdio(client: &NexusClient) -> Result<(), TransportError> {
    let state = Arc::new(AcpBridgeState::new(client.clone()));
    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut line_buf = Vec::with_capacity(4096);
    let mut prompt_tasks: JoinSet<()> = JoinSet::new();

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
                id: Value::Null,
                result: None,
                error: Some(json!({
                    "code": -32600,
                    "message": "JSON-RPC line exceeds 8 MiB limit",
                })),
            };
            state.write_json_line(&resp).await?;
            // Drain remainder of oversized line cleanly instead of misframing the next request
            loop {
                let mut discard = Vec::new();
                let m = (&mut stdin).take(64 * 1024).read_until(b'\n', &mut discard).await?;
                if m == 0 || discard.ends_with(b"\n") {
                    break;
                }
            }
            continue;
        }

        let Ok(raw_str) = std::str::from_utf8(&line_buf) else {
            let resp = JsonRpcResponse {
                jsonrpc: "2.0",
                id: Value::Null,
                result: None,
                error: Some(json!({ "code": -32700, "message": "invalid UTF-8" })),
            };
            state.write_json_line(&resp).await?;
            continue;
        };

        let trimmed = raw_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: JsonRpcIncoming = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(err) => {
                let resp = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(json!({ "code": -32700, "message": err.to_string() })),
                };
                state.write_json_line(&resp).await?;
                continue;
            }
        };

        // Reverse JSON-RPC response from host (e.g. reply to `session/request_permission`)
        if msg.method.is_none() {
            if let Some(id_val) = msg.id {
                let key = id_val
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| id_val.to_string());
                if let Some(tx) = state.pending_host_rpcs.lock().await.remove(&key) {
                    let outcome = if let Some(err) = msg.error {
                        Err(err)
                    } else {
                        Ok(msg.result.unwrap_or(Value::Null))
                    };
                    let _ = tx.send(outcome);
                }
            }
            continue;
        }

        let method = msg.method.unwrap_or_default();
        let should_exit = method == "shutdown" || method == "exit";

        // Notifications (no `id`)
        let Some(id) = msg.id else {
            if method == "session/cancel"
                && let Some(sid) = session_id_param(&msg.params)
            {
                let st = Arc::clone(&state);
                let session_id = SessionId(sid.to_string());
                tokio::spawn(async move {
                    st.cancel_session(&session_id).await;
                });
            }
            if should_exit {
                break;
            }
            continue;
        };

        // Decouple long-running `session/prompt` from the stdin reader loop so `session/cancel`
        // notifications and reverse `session/request_permission` replies work live!
        if method == "session/prompt" {
            let st = Arc::clone(&state);
            let params = msg.params;
            prompt_tasks.spawn(async move {
                let resp = handle_session_prompt(&st, id, &params).await;
                let _ = st.write_json_line(&resp).await;
            });
            continue;
        }

        let response = handle_acp_control_method(&state, id, &method, &msg.params).await;
        state.write_json_line(&response).await?;
        if should_exit {
            break;
        }
    }

    // Drain any in-flight prompts before exiting on stdin EOF (preserves pipelined request semantics).
    while prompt_tasks.join_next().await.is_some() {}
    Ok(())
}

async fn handle_acp_control_method(
    state: &Arc<AcpBridgeState>,
    id: Value,
    method: &str,
    params: &Value,
) -> JsonRpcResponse {
    let client = &state.client;
    match method {
        "initialize" => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(build_initialize_result()),
            error: None,
        },
        "authenticate" => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(json!({})),
            error: None,
        },
        "session/new" => {
            let title = params
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("ACP Session")
                .to_string();
            let (project_id, workspace_root) =
                if let Some(cwd) = params.get("cwd").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                    let (pid, display) = derive_project_id(Some(Path::new(cwd)));
                    (pid, Some(std::path::PathBuf::from(display)))
                } else {
                    (ProjectId("prj_acp".into()), None)
                };
            match client
                .request(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id,
                    title,
                    workspace_root,
                    permission_mode: None,
                })
                .await
            {
                Ok(ServerResponse::SessionCreated { summary }) => {
                    let mut val = serde_json::to_value(&summary).unwrap_or_else(|_| json!({}));
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("sessionId".into(), json!(summary.session_id));
                        obj.insert(
                            "modes".into(),
                            json!({
                                "currentModeId": "ask",
                                "availableModes": [
                                    {"id": "plan", "name": "Plan", "description": "Read-only planning mode"},
                                    {"id": "ask", "name": "Ask", "description": "Prompt before mutating actions"},
                                    {"id": "auto-edit", "name": "Auto-Edit", "description": "Auto-apply file edits; ask before shell"},
                                    {"id": "full-access", "name": "Full Access", "description": "Autonomous within sandbox baseline"}
                                ]
                            }),
                        );
                    }
                    JsonRpcResponse {
                        jsonrpc: "2.0",
                        id,
                        result: Some(val),
                        error: None,
                    }
                }
                Ok(other) => rpc_err(id, -32000, format!("{other:?}")),
                Err(err) => rpc_err(id, -32603, err.to_string()),
            }
        }
        "session/list" => match client.request(ClientRequest::ListSessions).await {
            Ok(ServerResponse::SessionList { sessions }) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(json!({ "sessions": sessions })),
                error: None,
            },
            Ok(other) => rpc_err(id, -32000, format!("{other:?}")),
            Err(err) => rpc_err(id, -32603, err.to_string()),
        },
        "session/load" => {
            let Some(sid) = session_id_param(params).filter(|s| !s.trim().is_empty()) else {
                return rpc_err(id, -32602, "sessionId is required".into());
            };
            let session_id = SessionId(sid.to_string());
            match client
                .request(ClientRequest::AttachSession {
                    session_id: session_id.clone(),
                    cursor: AttachCursor::default(),
                })
                .await
            {
                Ok(ServerResponse::Attached {
                    summary,
                    missed_events,
                }) => {
                    for ev in &missed_events {
                        match &ev.payload {
                            SemanticEventPayload::UserPromptCommitted { prompt } => {
                                let _ = state
                                    .send_update(
                                        &session_id,
                                        json!({
                                            "sessionUpdate": "user_message_chunk",
                                            "content": { "type": "text", "text": prompt },
                                        }),
                                    )
                                    .await;
                            }
                            SemanticEventPayload::TurnCompleted { summary, .. }
                                if !summary.is_empty() =>
                            {
                                let _ = state
                                    .send_update(
                                        &session_id,
                                        json!({
                                            "sessionUpdate": "agent_message_chunk",
                                            "content": { "type": "text", "text": summary },
                                        }),
                                    )
                                    .await;
                            }
                            _ => {}
                        }
                    }
                    JsonRpcResponse {
                        jsonrpc: "2.0",
                        id,
                        result: Some(json!({
                            "sessionId": summary.session_id,
                            "session": summary,
                            "missed_events": missed_events,
                        })),
                        error: None,
                    }
                }
                Ok(other) => rpc_err(id, -32000, format!("{other:?}")),
                Err(err) => rpc_err(id, -32603, err.to_string()),
            }
        }
        "session/fork" => {
            let Some(sid) = session_id_param(params).filter(|s| !s.trim().is_empty()) else {
                return rpc_err(id, -32602, "sessionId is required".into());
            };
            let at_ledger_seq = params
                .get("atLedgerSeq")
                .or_else(|| params.get("at_ledger_seq"))
                .and_then(Value::as_u64);
            let title = params.get("title").and_then(Value::as_str).map(str::to_string);
            match client
                .request(ClientRequest::ForkSession {
                    command_id: CommandId::new(),
                    parent_session_id: SessionId(sid.to_string()),
                    at_ledger_seq,
                    title,
                    target_project_id: None,
                    target_section_id: None,
                })
                .await
            {
                Ok(ServerResponse::SessionForked { summary, .. }) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: Some(json!({
                        "sessionId": summary.session_id,
                        "session_id": summary.session_id,
                        "session": summary,
                    })),
                    error: None,
                },
                Ok(other) => rpc_err(id, -32000, format!("{other:?}")),
                Err(err) => rpc_err(id, -32603, err.to_string()),
            }
        }
        "session/set_model" => {
            let Some(sid) = session_id_param(params).filter(|s| !s.trim().is_empty()) else {
                return rpc_err(id, -32602, "sessionId is required".into());
            };
            let Some(model_id) = params
                .get("modelId")
                .or_else(|| params.get("model_id"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            else {
                return rpc_err(id, -32602, "modelId is required".into());
            };
            let reasoning_effort = params
                .get("reasoningEffort")
                .or_else(|| params.get("reasoning_effort"))
                .and_then(Value::as_str)
                .map(str::to_string);
            match client
                .request(ClientRequest::SwitchSessionModel {
                    command_id: CommandId::new(),
                    session_id: SessionId(sid.to_string()),
                    model_id: model_id.to_string(),
                    reasoning_effort,
                })
                .await
            {
                Ok(ServerResponse::Error { code, message }) => {
                    rpc_err(id, -32002, format!("[{code}] {message}"))
                }
                Ok(_) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: Some(json!({})),
                    error: None,
                },
                Err(err) => rpc_err(id, -32603, err.to_string()),
            }
        }
        "session/set_mode" => {
            let Some(sid) = session_id_param(params).filter(|s| !s.trim().is_empty()) else {
                return rpc_err(id, -32602, "sessionId is required".into());
            };
            let Some(mode_raw) = params
                .get("modeId")
                .or_else(|| params.get("mode_id"))
                .or_else(|| params.get("mode"))
                .and_then(Value::as_str)
            else {
                return rpc_err(id, -32602, "modeId is required".into());
            };
            let Some(mode) = parse_permission_mode_acp(mode_raw) else {
                return rpc_err(id, -32602, format!("unsupported modeId: {mode_raw}"));
            };
            match client
                .request(ClientRequest::SetSessionPermissionMode {
                    command_id: CommandId::new(),
                    session_id: SessionId(sid.to_string()),
                    mode,
                })
                .await
            {
                Ok(ServerResponse::Error { code, message }) => {
                    rpc_err(id, -32002, format!("[{code}] {message}"))
                }
                Ok(_) => JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: Some(json!({})),
                    error: None,
                },
                Err(err) => rpc_err(id, -32603, err.to_string()),
            }
        }
        "session/set_config_option" => {
            let Some(sid) = session_id_param(params).filter(|s| !s.trim().is_empty()) else {
                return rpc_err(id, -32602, "sessionId is required".into());
            };
            let config_id = params
                .get("configId")
                .or_else(|| params.get("config_id"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let value = params.get("value").and_then(Value::as_str).unwrap_or("");
            match config_id {
                "model" => {
                    let mapped = json!({ "sessionId": sid, "modelId": value });
                    Box::pin(handle_acp_control_method(state, id, "session/set_model", &mapped))
                        .await
                }
                "mode" => {
                    let mapped = json!({ "sessionId": sid, "modeId": value });
                    Box::pin(handle_acp_control_method(state, id, "session/set_mode", &mapped))
                        .await
                }
                "reasoning_effort" => {
                    match client
                        .request(ClientRequest::SetSessionModelOptions {
                            session_id: SessionId(sid.to_string()),
                            options: nexus_types::ModelRuntimeOptions {
                                reasoning_effort: Some(value.to_string()),
                                ..Default::default()
                            },
                        })
                        .await
                    {
                        Ok(ServerResponse::Error { code, message }) => {
                            rpc_err(id, -32002, format!("[{code}] {message}"))
                        }
                        Ok(_) => JsonRpcResponse {
                            jsonrpc: "2.0",
                            id,
                            result: Some(json!({ "configOptions": [] })),
                            error: None,
                        },
                        Err(err) => rpc_err(id, -32603, err.to_string()),
                    }
                }
                other => rpc_err(id, -32602, format!("unsupported configId: {other}")),
            }
        }
        "session/cancel" => {
            if let Some(sid) = session_id_param(params).filter(|s| !s.trim().is_empty()) {
                state.cancel_session(&SessionId(sid.to_string())).await;
            }
            JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(json!({ "cancelled": true })),
                error: None,
            }
        }
        "ping" | "shutdown" | "exit" => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(json!({ "ok": true })),
            error: None,
        },
        other => rpc_err(id, -32601, format!("method not found: {other}")),
    }
}

async fn handle_session_prompt(
    state: &Arc<AcpBridgeState>,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let client = &state.client;
    let Some(sid) = session_id_param(params).filter(|s| !s.trim().is_empty()) else {
        return rpc_err(id, -32602, "sessionId is required".into());
    };
    let session_id = SessionId(sid.to_string());
    let (prompt, attachments) = parse_acp_prompt_blocks(params);

    let mut stream = client.subscribe();
    let (state_rev, mut last_ledger_seq) = match client
        .request(ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor: AttachCursor::default(),
        })
        .await
    {
        Ok(ServerResponse::Attached { summary, .. }) => {
            (summary.state_rev, summary.last_ledger_seq)
        }
        Ok(ServerResponse::Error { code, message }) => {
            return rpc_err(id, -32002, format!("[{code}] {message}"));
        }
        Ok(other) => return rpc_err(id, -32002, format!("{other:?}")),
        Err(err) => return rpc_err(id, -32603, err.to_string()),
    };

    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    state
        .active_cancels
        .lock()
        .await
        .insert(session_id.clone(), cancel_tx);

    let submit_req = if attachments.is_empty() {
        ClientRequest::SubmitPrompt {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            expected_state_rev: state_rev,
            prompt,
        }
    } else {
        ClientRequest::SubmitPromptRich {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            expected_state_rev: state_rev,
            prompt,
            attachments,
            output_schema: None,
        }
    };

    let resp = match client.request(submit_req).await {
        Ok(ServerResponse::CommandApplied {
            command_id,
            new_state_rev,
        }) => {
            let idle_ms = std::env::var("NEXUS_ACP_IDLE_TIMEOUT_MS")
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(120_000)
                .clamp(100, 300_000);
            let mut streamed = String::new();
            let mut seen_tools: HashSet<String> = HashSet::new();
            let mut timed_out = false;
            let mut stop_reason = "end_turn";
            let mut failed: Option<(String, String, Option<String>)> = None;

            loop {
                tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_ok() && *cancel_rx.borrow() {
                            stop_reason = "cancelled";
                            break;
                        }
                    }
                    recv_res = tokio::time::timeout(
                        std::time::Duration::from_millis(idle_ms),
                        stream.recv(),
                    ) => {
                        match recv_res {
                            Ok(Ok(ClientStreamItem::TokenDelta(ev)))
                                if ev.session_id.as_ref().is_none_or(|s| s == &session_id) =>
                            {
                                let update_kind = match ev.lane {
                                    TokenLane::Reasoning => "agent_thought_chunk",
                                    TokenLane::Assistant => {
                                        streamed.push_str(&ev.delta);
                                        "agent_message_chunk"
                                    }
                                };
                                let _ = state
                                    .send_update(
                                        &session_id,
                                        json!({
                                            "sessionUpdate": update_kind,
                                            "content": { "type": "text", "text": ev.delta },
                                        }),
                                    )
                                    .await;
                            }
                            Ok(Ok(ClientStreamItem::Semantic(ev)))
                                if ev.session_id == session_id =>
                            {
                                last_ledger_seq = last_ledger_seq.max(ev.ledger_seq);
                                match ev.payload {
                                    SemanticEventPayload::ToolCallObserved { trace } => {
                                        let is_new = seen_tools.insert(trace.call_id.clone());
                                        let status_str = match trace.status {
                                            ToolCallStatus::Pending => "pending",
                                            ToolCallStatus::Running => "in_progress",
                                            ToolCallStatus::Succeeded => "completed",
                                            ToolCallStatus::Failed | ToolCallStatus::Denied => "failed",
                                        };
                                        let update = if is_new {
                                            json!({
                                                "sessionUpdate": "tool_call",
                                                "toolCallId": trace.call_id,
                                                "title": trace.summary,
                                                "kind": trace.tool_name,
                                                "status": status_str,
                                                "rawInput": trace.arguments_preview,
                                                "rawOutput": trace.output_preview,
                                            })
                                        } else {
                                            json!({
                                                "sessionUpdate": "tool_call_update",
                                                "toolCallId": trace.call_id,
                                                "title": trace.summary,
                                                "status": status_str,
                                                "rawOutput": trace.output_preview,
                                            })
                                        };
                                        let _ = state.send_update(&session_id, update).await;
                                    }
                                    SemanticEventPayload::ApprovalPending { request } => {
                                        let decision = request_acp_permission(state, &session_id, &request).await;
                                        let _ = client
                                            .request(ClientRequest::ResolveApproval {
                                                command_id: CommandId::new(),
                                                session_id: session_id.clone(),
                                                approval_id: request.approval_id,
                                                expected_state_rev: request.expected_state_rev,
                                                decision,
                                            })
                                            .await;
                                    }
                                    SemanticEventPayload::UserQuestionPending { request } => {
                                        failed = Some((
                                            "ERR_ACP_QUESTION_UNSUPPORTED".to_string(),
                                            format!(
                                                "interactive clarification `{}` requires a human UI surface",
                                                request.question_id
                                            ),
                                            Some(request.title),
                                        ));
                                        break;
                                    }
                                    SemanticEventPayload::TurnCompleted { summary, .. } => {
                                        let tail = summary.strip_prefix(&streamed).unwrap_or("");
                                        if !tail.is_empty() {
                                            let _ = state
                                                .send_update(
                                                    &session_id,
                                                    json!({
                                                        "sessionUpdate": "agent_message_chunk",
                                                        "content": { "type": "text", "text": tail },
                                                    }),
                                                )
                                                .await;
                                        }
                                        stop_reason = "end_turn";
                                        break;
                                    }
                                    SemanticEventPayload::TurnCancelled { .. } => {
                                        stop_reason = "cancelled";
                                        break;
                                    }
                                    SemanticEventPayload::TurnFailed {
                                        code,
                                        message,
                                        partial_summary,
                                    } => {
                                        failed = Some((code, message, partial_summary));
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                                if let Ok(ServerResponse::Attached { missed_events, .. }) = client
                                    .request(ClientRequest::AttachSession {
                                        session_id: session_id.clone(),
                                        cursor: AttachCursor {
                                            last_ledger_seq,
                                            last_stream_seq: 0,
                                        },
                                    })
                                    .await
                                {
                                    let mut terminal = false;
                                    for ev in missed_events {
                                        last_ledger_seq = last_ledger_seq.max(ev.ledger_seq);
                                        match ev.payload {
                                            SemanticEventPayload::TurnCompleted { .. } => {
                                                stop_reason = "end_turn";
                                                terminal = true;
                                                break;
                                            }
                                            SemanticEventPayload::TurnCancelled { .. } => {
                                                stop_reason = "cancelled";
                                                terminal = true;
                                                break;
                                            }
                                            SemanticEventPayload::TurnFailed {
                                                code,
                                                message,
                                                partial_summary,
                                            } => {
                                                failed = Some((code, message, partial_summary));
                                                terminal = true;
                                                break;
                                            }
                                            _ => {}
                                        }
                                    }
                                    if terminal {
                                        break;
                                    }
                                }
                            }
                            Ok(Ok(_)) => {}
                            Err(_) => {
                                timed_out = true;
                                break;
                            }
                            Ok(Err(_)) => break,
                        }
                    }
                }
            }

            if timed_out {
                JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: None,
                    error: Some(json!({
                        "code": -32008,
                        "message": format!("ACP stream timed out after {idle_ms}ms waiting for turn completion"),
                        "data": { "sessionId": session_id, "session_id": session_id, "command_id": command_id, "new_state_rev": new_state_rev }
                    })),
                }
            } else if let Some((code, message, partial_summary)) = failed {
                JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: None,
                    error: Some(json!({
                        "code": -32009,
                        "message": message,
                        "data": {
                            "error_code": code,
                            "partial_summary": partial_summary,
                            "sessionId": session_id,
                            "session_id": session_id,
                            "command_id": command_id,
                            "new_state_rev": new_state_rev,
                        }
                    })),
                }
            } else {
                JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: Some(json!({
                        "stopReason": stop_reason,
                        "command_id": command_id,
                        "new_state_rev": new_state_rev,
                        "sessionId": session_id,
                        "session_id": session_id,
                    })),
                    error: None,
                }
            }
        }
        Ok(other) => rpc_err(id, -32001, format!("{other:?}")),
        Err(err) => rpc_err(id, -32603, err.to_string()),
    };

    state.active_cancels.lock().await.remove(&session_id);
    resp
}

async fn request_acp_permission(
    state: &Arc<AcpBridgeState>,
    session_id: &SessionId,
    request: &nexus_types::ApprovalRequest,
) -> ApprovalDecision {
    let params = json!({
        "sessionId": session_id,
        "toolCall": {
            "toolCallId": request.approval_id,
            "title": request.title,
            "rawInput": request.summary,
        },
        "options": [
            { "optionId": "allow_once", "name": "Allow once", "kind": "allow_once" },
            { "optionId": "allow_always", "name": "Allow for session", "kind": "allow_always" },
            { "optionId": "reject_once", "name": "Deny", "kind": "reject_once" }
        ]
    });
    match state
        .request_host_rpc(
            "session/request_permission",
            params,
            std::time::Duration::from_secs(30),
        )
        .await
    {
        Ok(val) => {
            let opt = val
                .get("outcome")
                .and_then(|o| o.get("optionId"))
                .or_else(|| val.get("optionId"))
                .and_then(Value::as_str)
                .unwrap_or("reject_once");
            match opt {
                "allow_once" => ApprovalDecision::ApproveOnce,
                "allow_always" => ApprovalDecision::ApproveForSession,
                _ => ApprovalDecision::Deny,
            }
        }
        Err(_) => ApprovalDecision::Deny,
    }
}

fn rpc_err(id: Value, code: i64, message: String) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(json!({ "code": code, "message": message })),
    }
}

fn session_id_param(params: &Value) -> Option<&str> {
    params
        .get("sessionId")
        .or_else(|| params.get("session_id"))
        .and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acp_initialize_returns_integer_protocol_version_and_capabilities() {
        let init = build_initialize_result();
        assert_eq!(init["protocolVersion"], json!(1));
        assert_eq!(init["agentCapabilities"]["loadSession"], json!(true));
        assert_eq!(init["agentCapabilities"]["promptCapabilities"]["image"], json!(true));
        assert_eq!(init["capabilities"]["streaming"], json!(true));
        assert_eq!(init["agentInfo"]["name"], json!("nexus-acp-bridge"));
    }

    #[test]
    fn acp_prompt_parses_content_block_arrays_and_legacy_strings() {
        let arr_params = json!({
            "sessionId": "ses_1",
            "prompt": [
                { "type": "text", "text": "Inspect screenshot" },
                { "type": "image", "mimeType": "image/png", "data": "aGVsbG8=" },
                { "type": "resource", "resource": { "uri": "file:///a.rs", "text": "fn main(){}" } }
            ]
        });
        let (text, attachments) = parse_acp_prompt_blocks(&arr_params);
        assert!(text.contains("Inspect screenshot"));
        assert!(text.contains("fn main(){}"));
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].mime_type, "image/png");
        assert_eq!(attachments[0].data_base64.as_deref(), Some("aGVsbG8="));

        let str_params = json!({ "session_id": "ses_1", "prompt": "legacy string" });
        let (legacy_text, legacy_att) = parse_acp_prompt_blocks(&str_params);
        assert_eq!(legacy_text, "legacy string");
        assert!(legacy_att.is_empty());
    }
}

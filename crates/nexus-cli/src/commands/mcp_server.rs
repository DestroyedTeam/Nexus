//! MCP 2025-03-26 stdio bridge for Nexus control-plane operations.
use crate::transport::{NexusClient, TransportError};
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CommandId, ConfigPatchOp, ProjectId};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
const MAX_LINE: usize = 1024 * 1024;

const TOOLS: &[&str] = &[
    "config_get",
    "config_set",
    "theme_set",
    "permission_list",
    "session_create",
    "session_list",
    "mcp_list",
    "skill_list",
    "project_list",
    "scheduled_task_list",
    "output_disclosure_set", "list_model_capabilities", "set_session_model_options",
    "tool_icon_list", "tool_icon_upsert", "project_create", "session_prompt", "session_fork",
    "session_archive", "prompt_xray", "render_html_card", "marketplace_search", "marketplace_install",
    "scheduled_task_upsert", "scheduled_task_run_now", "scheduled_task_delete",
];

pub async fn execute_mcp_server_stdio(client: Option<&NexusClient>) -> Result<(), TransportError> {
    let mut input = BufReader::new(tokio::io::stdin());
    let mut output = tokio::io::stdout();
    let mut line = String::new();
    loop {
        line.clear();
        if (&mut input)
            .take((MAX_LINE + 1) as u64)
            .read_line(&mut line)
            .await?
            == 0
        {
            break;
        }
        if line.len() > MAX_LINE {
            break;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req["method"].as_str().unwrap_or("");
        if req.get("id").is_none() {
            continue;
        }
        let result = match method {
            "initialize" => Some(
                json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"nexus-control-plane","version":env!("CARGO_PKG_VERSION")}}),
            ),
            "notifications/initialized" => continue,
            "ping" => Some(json!({})),
            "tools/list" => Some(
                json!({"tools":TOOLS.iter().map(|name|json!({"name":name,"description":format!("Nexus control-plane operation: {name}"),"inputSchema":tool_schema(name)})).collect::<Vec<_>>()}),
            ),
            "tools/call" => Some(call_tool(client, &req["params"]).await),
            "resources/list" => Some(
                json!({"resources":[{"uri":"nexus://control-plane/sessions","name":"Nexus sessions","mimeType":"application/json"},{"uri":"nexus://control-plane/scheduled-tasks","name":"Scheduled tasks","mimeType":"application/json"},{"uri":"nexus://config/redacted","name":"Redacted configuration","mimeType":"application/json"},{"uri":"nexus://capabilities/models","name":"Model capabilities","mimeType":"application/json"},{"uri":"nexus://sessions","name":"Sessions","mimeType":"application/json"},{"uri":"nexus://projects","name":"Projects","mimeType":"application/json"}]}),
            ),
            "resources/read" => Some(read_resource(client, &req["params"]).await),
            _ => None,
        };
        let response = if let Some(result) = result {
            json!({"jsonrpc":"2.0","id":id,"result":result})
        } else {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}})
        };
        let mut bytes =
            serde_json::to_vec(&response).map_err(nexus_protocol::ProtocolError::Serde)?;
        bytes.push(b'\n');
        output.write_all(&bytes).await?;
        output.flush().await?;
    }
    Ok(())
}

async fn read_resource(client: Option<&NexusClient>, params: &Value) -> Value {
    let uri = params["uri"].as_str().unwrap_or("");
    let request = match uri {
        "nexus://control-plane/sessions" => Some(ClientRequest::ListSessions),
        "nexus://sessions" => Some(ClientRequest::ListSessions),
        "nexus://projects" => Some(ClientRequest::ListProjects),
        "nexus://control-plane/scheduled-tasks" => Some(ClientRequest::ListScheduledTasks),
        "nexus://config/redacted" | "nexus://capabilities/models" => None,
        _ => return json!({"contents":[],"isError":true}),
    };
    let Some(client) = client else {
        return json!({"contents":[],"isError":true});
    };
    let Some(request) = request else {
        return json!({"contents":[],"isError":true});
    };
    match client.request(request).await {
        Ok(response) => {
            let text = serde_json::to_string(&response).unwrap_or_else(|_| "{}".into());
            json!({"contents":[{"uri":uri,"mimeType":"application/json","text":text}],"isError":matches!(response, ServerResponse::Error { .. })})
        }
        Err(error) => {
            json!({"contents":[{"uri":uri,"mimeType":"text/plain","text":error.to_string()}],"isError":true})
        }
    }
}

async fn call_tool(client: Option<&NexusClient>, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let args = &params["arguments"];
    if matches!(name, "config_get" | "config_set") {
        let key = args["key"].as_str().unwrap_or("");
        if key.trim().is_empty() || sensitive_config_key(key) {
            return json!({"content":[{"type":"text","text":"{\"error\":\"ERR_L2_SECRET_READ_FORBIDDEN\"}"}],"isError":true});
        }
    }
    let revision = if matches!(name, "config_set" | "theme_set") {
        if let Some(rev) = args.get("expected_revision").and_then(Value::as_u64) {
            rev
        } else {
            let key = if name == "theme_set" {
                "ui.theme"
            } else {
                args["key"].as_str().unwrap_or("")
            };
            match client {
                Some(c) => match c
                    .request(ClientRequest::GetConfig { key: key.into() })
                    .await
                {
                    Ok(ServerResponse::ConfigValue {
                        current_revision, ..
                    }) => current_revision,
                    _ => {
                        return json!({"content":[{"type":"text","text":"Unable to read current config revision"}],"isError":true});
                    }
                },
                None => {
                    return json!({"content":[{"type":"text","text":"nexusd connection required"}],"isError":true});
                }
            }
        }
    } else {
        0
    };
    let req = match name {
        "config_get" => Some(ClientRequest::GetConfig {
            key: args["key"].as_str().unwrap_or("").to_string(),
        }),
        "config_set" => patch_request(
            args["key"].as_str().unwrap_or(""),
            args.get("value").cloned().unwrap_or(Value::Null),
            revision,
        ),
        "theme_set" => Some(ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: revision,
            ops: vec![ConfigPatchOp::Set {
                path: vec!["ui".into(), "theme".into()],
                value: args.get("theme").cloned().unwrap_or(Value::Null),
            }],
        }),
        "session_list" => Some(ClientRequest::ListSessions),
        "mcp_list" => Some(ClientRequest::ListMcpServers),
        "skill_list" => Some(ClientRequest::ListSkills),
        "project_list" => Some(ClientRequest::ListProjects),
        "permission_list" => Some(ClientRequest::ListPermissionRules),
        "scheduled_task_list" => Some(ClientRequest::ListScheduledTasks),
        "marketplace_search" => Some(ClientRequest::SearchPublicMarketplace { query: nexus_types::MarketplaceSearchQuery { query: args["query"].as_str().unwrap_or("").into(), limit: args["limit"].as_u64().map(|v|v as u32) } }),
        "session_create" => Some(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId("prj_mcp".into()),
            title: args["title"].as_str().unwrap_or("MCP Session").into(),
            workspace_root: None,
            permission_mode: None,
        }),
        _ => None,
    };
    let (result, is_error) = if let (Some(client), Some(req)) = (client, req) {
        match client.request(req).await {
            Ok(resp) => {
                let failed = matches!(resp, ServerResponse::Error { .. });
                let mut value = serde_json::to_value(resp).unwrap_or(Value::Null);
                if name == "config_get" {
                    redact_sensitive(&mut value);
                }
                (value, failed)
            }
            Err(e) => (json!({"error":e.to_string()}), true),
        }
    } else {
        (
            json!({"error":if client.is_none(){"tool unavailable without a connected nexusd"}else{"operation is not supported by the connected nexusd protocol"}}),
            true,
        )
    };
    json!({"content":[{"type":"text","text":result.to_string()}],"isError":is_error})
}

fn sensitive_config_key(key: &str) -> bool {
    let segments = key.split('.').map(str::trim).collect::<Vec<_>>();
    if segments.iter().any(|segment| segment.is_empty() || segment.chars().any(char::is_whitespace)) { return true; }
    let normalized = segments.join(".").to_ascii_lowercase();
    let root = normalized.split('.').next().unwrap_or("");
    ["providers", "auth", "mcp", "routing"].contains(&root)
        || [
            "secret",
            "token",
            "password",
            "api_key",
            "credential",
            "vault",
        ]
        .iter()
        .any(|needle| normalized.contains(needle))
}

fn redact_sensitive(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                let key = key.to_ascii_lowercase();
                if [
                    "secret",
                    "token",
                    "password",
                    "api_key",
                    "credential",
                    "vault",
                ]
                .iter()
                .any(|needle| key.contains(needle))
                {
                    *value = json!("<redacted>")
                } else {
                    redact_sensitive(value)
                }
            }
        }
        Value::Array(items) => {
            for value in items {
                redact_sensitive(value)
            }
        }
        _ => {}
    }
}

fn patch_request(key: &str, value: Value, expected_revision: u64) -> Option<ClientRequest> {
    let path: Vec<String> = key
        .split('.')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect();
    if path.is_empty() {
        return None;
    }
    Some(ClientRequest::ProposeConfigPatch {
        command_id: CommandId::new(),
        expected_revision,
        ops: vec![ConfigPatchOp::Set { path, value }],
    })
}

fn tool_schema(name: &str) -> Value {
    match name {
        "config_get" => {
            json!({"type":"object","properties":{"key":{"type":"string"}},"required":["key"]})
        }
        "config_set" => {
            json!({"type":"object","properties":{"key":{"type":"string"},"value":{},"expected_revision":{"type":"integer"}},"required":["key","value"]})
        }
        "theme_set" => {
            json!({"type":"object","properties":{"theme":{"type":"string","enum":["auto","dark","light"]},"expected_revision":{"type":"integer"}},"required":["theme"]})
        }
        "session_create" => json!({"type":"object","properties":{"title":{"type":"string"}}}),
        _ => json!({"type":"object","properties":{}}),
    }
}

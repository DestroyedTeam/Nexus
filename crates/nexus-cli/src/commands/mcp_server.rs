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
    "output_disclosure_set",
    "list_model_capabilities",
    "set_session_model_options",
    "tool_icon_list",
    "tool_icon_upsert",
    "project_create",
    "session_prompt",
    "session_fork",
    "prompt_xray",
    "render_html_card",
    "preview_html_card",
    "marketplace_search",
    "marketplace_install",
    "scheduled_task_upsert",
    "scheduled_task_run_now",
    "scheduled_task_delete",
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
        "nexus://config/redacted" => Some(ClientRequest::GetConfig {
            key: "ui.theme".into(),
        }),
        "nexus://capabilities/models" => Some(ClientRequest::ListModelCapabilities),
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
            let mut payload = serde_json::to_value(&response).unwrap_or(Value::Null);
            if uri == "nexus://config/redacted" {
                redact_sensitive(&mut payload);
            }
            let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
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
    let req =
        (|| -> Option<ClientRequest> {
            match name {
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
                "marketplace_search" => Some(ClientRequest::SearchMarketplaceDetailed {
                    query: nexus_types::MarketplaceSearchQuery {
                        query: args["query"].as_str().unwrap_or("").into(),
                        limit: args["limit"].as_u64().map(|v| v as u32),
                    },
                }),
                "list_model_capabilities" => Some(ClientRequest::ListModelCapabilities),
                "output_disclosure_set" => serde_json::from_value::<
                    nexus_types::OutputDisclosureLevel,
                >(args["level"].clone())
                .ok()
                .map(|level| ClientRequest::SetOutputDisclosure { level }),
                "set_session_model_options" => Some(ClientRequest::SetSessionModelOptions {
                    session_id: serde_json::from_value(args["session_id"].clone()).ok()?,
                    options: serde_json::from_value(
                        args.get("options").cloned().unwrap_or(Value::Null),
                    )
                    .ok()?,
                }),
                "tool_icon_list" => Some(ClientRequest::ListToolIcons),
                "tool_icon_upsert" => Some(ClientRequest::UpsertToolIcon {
                    tool_name: args["tool_name"].as_str()?.into(),
                    icon: serde_json::from_value(args["icon"].clone()).ok()?,
                }),
                "project_create" => Some(ClientRequest::RegisterProject {
                    command_id: CommandId::new(),
                    name: args["name"].as_str()?.into(),
                    root_path: args["root_path"].as_str()?.into(),
                }),
                "session_prompt" => Some(ClientRequest::SubmitPrompt {
                    command_id: CommandId::new(),
                    session_id: serde_json::from_value(args["session_id"].clone()).ok()?,
                    expected_state_rev: args["expected_state_rev"].as_u64()?,
                    prompt: args["prompt"].as_str()?.into(),
                }),
                "session_fork" => Some(ClientRequest::ForkSession {
                    command_id: CommandId::new(),
                    parent_session_id: serde_json::from_value(args["session_id"].clone()).ok()?,
                    at_ledger_seq: args.get("at_ledger_seq").and_then(Value::as_u64),
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    target_project_id: args
                        .get("target_project_id")
                        .and_then(Value::as_str)
                        .map(|s| ProjectId(s.to_owned())),
                    target_section_id: args
                        .get("target_section_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }),
                "prompt_xray" => Some(ClientRequest::GetPromptXRay {
                    session_id: serde_json::from_value(args["session_id"].clone()).ok()?,
                }),
                "render_html_card" => Some(ClientRequest::RenderHtmlCard {
                    session_id: serde_json::from_value(args["session_id"].clone()).ok()?,
                    card: serde_json::from_value(args["card"].clone()).ok()?,
                }),
                "preview_html_card" => Some(ClientRequest::PreviewHtmlCard {
                    card: serde_json::from_value(args["card"].clone()).ok()?,
                }),
                "scheduled_task_upsert" => Some(ClientRequest::UpsertScheduledTask {
                    task: serde_json::from_value(args["task"].clone()).ok()?,
                }),
                "scheduled_task_run_now" => Some(ClientRequest::RunScheduledTaskNow {
                    task_id: args["task_id"].as_str()?.into(),
                }),
                "scheduled_task_delete" => Some(ClientRequest::DeleteScheduledTask {
                    task_id: args["task_id"].as_str()?.into(),
                }),
                "marketplace_install" => {
                    let package_id = args["package_id"].as_str()?.to_owned();
                    if let Some(source_url) = args.get("source_url").and_then(Value::as_str) {
                        Some(ClientRequest::InstallMarketplacePackageFromUrl {
                            package_id,
                            source_url: source_url.into(),
                            version: args
                                .get("version")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                        })
                    } else {
                        args.get("local_source_path").and_then(Value::as_str).map(
                            |local_source_path| ClientRequest::InstallMarketplacePackage {
                                package_id,
                                local_source_path: Some(local_source_path.into()),
                            },
                        )
                    }
                }
                "session_create" => Some(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: args
                        .get("project_id")
                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                        .unwrap_or_else(|| ProjectId("prj_mcp".into())),
                    title: args["title"].as_str().unwrap_or("MCP Session").into(),
                    workspace_root: None,
                    permission_mode: None,
                }),
                _ => None,
            }
        })();
    let (result, is_error) = if let (Some(client), Some(req)) = (client, req) {
        match client.request(req).await {
            Ok(resp) => {
                let failed = matches!(resp, ServerResponse::Error { .. });
                let mut value = serde_json::to_value(&resp).unwrap_or(Value::Null);
                if name == "config_get" {
                    redact_sensitive(&mut value);
                }
                if name == "config_get" && args["key"] == "*" {
                    redact_sensitive(&mut value);
                }
                if name == "marketplace_search"
                    && let ServerResponse::MarketplaceSearchDetailedResults {
                        package_ids,
                        source,
                        items,
                    } = &resp
                {
                    value = json!({"package_ids":package_ids,"source":source,"items":items});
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
    if segments
        .iter()
        .any(|segment| segment.is_empty() || segment.chars().any(char::is_whitespace))
    {
        return true;
    }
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
        "output_disclosure_set" => {
            json!({"type":"object","properties":{"level":{"type":"string","enum":["compact","balanced","verbose"]}},"required":["level"]})
        }
        "set_session_model_options" => {
            json!({"type":"object","properties":{"session_id":{"type":"string"},"options":{"type":"object"}},"required":["session_id","options"]})
        }
        "tool_icon_upsert" => {
            json!({"type":"object","properties":{"tool_name":{"type":"string"},"icon":{"type":"object"}},"required":["tool_name","icon"]})
        }
        "project_create" => {
            json!({"type":"object","properties":{"name":{"type":"string"},"root_path":{"type":"string"}},"required":["name","root_path"]})
        }
        "session_prompt" => {
            json!({"type":"object","properties":{"session_id":{"type":"string"},"expected_state_rev":{"type":"integer"},"prompt":{"type":"string"}},"required":["session_id","expected_state_rev","prompt"]})
        }
        "session_fork" => {
            json!({"type":"object","properties":{"session_id":{"type":"string"},"at_ledger_seq":{"type":"integer"},"title":{"type":"string"}},"required":["session_id"]})
        }
        "prompt_xray" => {
            json!({"type":"object","properties":{"session_id":{"type":"string"}},"required":["session_id"]})
        }
        "render_html_card" => {
            json!({"type":"object","properties":{"session_id":{"type":"string"},"card":{"type":"object"}},"required":["session_id","card"]})
        }
        "preview_html_card" => {
            json!({"type":"object","properties":{"card":{"type":"object"}},"required":["card"]})
        }
        "scheduled_task_upsert" => {
            json!({"type":"object","properties":{"task":{"type":"object"}},"required":["task"]})
        }
        "scheduled_task_run_now" | "scheduled_task_delete" => {
            json!({"type":"object","properties":{"task_id":{"type":"string"}},"required":["task_id"]})
        }
        "marketplace_search" => {
            json!({"type":"object","properties":{"query":{"type":"string"},"limit":{"type":"integer"}},"required":["query"]})
        }
        "marketplace_install" => {
            json!({"type":"object","properties":{"package_id":{"type":"string"},"source_url":{"type":"string"},"version":{"type":"string"},"local_source_path":{"type":"string"}},"required":["package_id"]})
        }
        _ => json!({"type":"object","properties":{}}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn l2_secret_roots_and_whitespace_segments_are_rejected_as_errors() {
        for key in [
            "providers.openai.api_key",
            "auth.token",
            "secrets.primary",
            "vault.key",
            "ui. theme",
            "ui..theme",
        ] {
            let response =
                call_tool(None, &json!({"name":"config_get","arguments":{"key":key}})).await;
            assert_eq!(
                response["isError"], true,
                "L2 bypass key was not blocked: {key}"
            );
        }
    }
}

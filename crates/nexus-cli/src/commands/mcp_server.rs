//! MCP 2025-03-26 stdio bridge for Nexus full-coverage external control-plane operations.
use crate::commands::config::{canonical_config_catalog, resolve_field_meta};
use crate::transport::{ConnectConfig, NexusClient, TransportError};
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{
    CommandId, ConfigApplyMode, ConfigPatchOp, ProjectId, SessionId, SubAgentGovernanceConfig,
    SubAgentRunId,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;
use tokio::task::{AbortHandle, JoinSet};

const MAX_LINE: usize = 8 * 1024 * 1024;

/// Tools requiring verified human surface (`is_human_origin()`) that are blocked on `ExternalMcp`
/// (`nexusd-agent.sock`). Excluded from `tools/list` in unprivileged mode so MCP hosts do not
/// repeatedly invoke guaranteed-denied operations.
const PRIVILEGED_ONLY_TOOLS: &[&str] = &[
    "config_set",
    "config_rollback",
    "preset_apply",
    "theme_set",
    "appearance_set",
    "wallpaper_set",
    "session_create",
    "session_prompt",
    "session_fork",
    "prompt_xray",
    "output_disclosure_set",
    "set_session_model_options",
    "tool_icon_upsert",
    "render_html_card",
    "preview_html_card",
    "subagent_governance_set",
    "subagent_tree_kill",
    "project_create",
    "project_workspace_config_get",
    "marketplace_search",
    "marketplace_install",
    "git_defaults_set",
    "git_status",
    "git_worktree_create",
    "git_worktree_merge",
    "git_branch_prune",
    "scheduled_task_upsert",
    "scheduled_task_run_now",
    "scheduled_task_delete",
    "scheduled_task_upsert_ex",
    "scheduled_task_run_now_ex",
    "pr_list",
    "pr_detail",
    "pr_create",
    "pr_comment",
    "pr_link_session",
    "pr_checkout_worktree",
    "issue_list",
    "issue_create",
    "issue_comment",
    "issue_set_state",
    "issue_open_worktree_session",
    "feedback_submit_issue",
];

fn is_tool_visible_for_origin(name: &str, privileged_ui_socket: bool) -> bool {
    privileged_ui_socket || !PRIVILEGED_ONLY_TOOLS.contains(&name)
}

fn tool_annotations(name: &str) -> Value {
    let read_only = name.ends_with("_get")
        || name.ends_with("_list")
        || name.ends_with("_list_ex")
        || name.ends_with("_status")
        || name.ends_with("_search")
        || name.ends_with("_detail")
        || matches!(
            name,
            "config_catalog"
                | "config_explain"
                | "config_history"
                | "prompt_xray"
                | "list_model_capabilities"
                | "preview_html_card"
                | "feedback_collect_diagnostics"
        );
    let destructive = matches!(
        name,
        "config_rollback"
            | "subagent_tree_kill"
            | "git_branch_prune"
            | "scheduled_task_delete"
    );
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": read_only,
    })
}

fn tool_description(name: &str) -> &'static str {
    match name {
        "config_get" => "Read a non-secret Nexus configuration value by dot-path key.",
        "config_set" => "Update a Nexus configuration key using optimistic CAS revisioning.",
        "config_catalog" => "List all explainable Nexus configuration fields, defaults, and risk tiers.",
        "config_explain" => "Inspect schema metadata, risk tier, and hot-reload status for a config key.",
        "config_history" => "List recent configuration patch revisions.",
        "config_rollback" => "Roll back Nexus configuration to a prior revision.",
        "preset_list" => "List available visual and performance presets.",
        "preset_apply" => "Apply a named Nexus performance/visual preset.",
        "daemon_restart_status" => "Check whether pending cold-config changes require a nexusd restart.",
        "session_create" => "Create a new durable Nexus agent session.",
        "session_list" => "List active and persisted Nexus sessions.",
        "session_prompt" => "Submit a prompt to an existing Nexus session.",
        "session_fork" => "Fork a Nexus session at the latest or specified ledger sequence.",
        "prompt_xray" => "Inspect the assembled system prompt sections and token budget for a session.",
        "mcp_list" => "List built-in and external MCP servers managed by nexusd.",
        "skill_list" => "List discovered SKILL.md skills.",
        "project_list" => "List registered Nexus projects.",
        "git_status" => "Inspect repository branch and working tree status.",
        "feedback_collect_diagnostics" => "Collect a redacted diagnostic bundle for troubleshooting.",
        "feedback_submit_issue" => "Submit (or dry-run preview) a redacted GitHub feedback issue.",
        _ => "Nexus control-plane operation",
    }
}

pub const TOOLS: &[&str] = &[
    // Configuration, catalog, presets & restart status
    "config_get",
    "config_set",
    "config_catalog",
    "config_explain",
    "config_history",
    "config_rollback",
    "preset_list",
    "preset_apply",
    "daemon_restart_status",
    // Appearance & 3-scene dynamic wallpaper
    "theme_set",
    "appearance_get",
    "appearance_set",
    "wallpaper_get",
    "wallpaper_set",
    // Permissions, sessions, models & UI presentation
    "permission_list",
    "session_create",
    "session_list",
    "session_prompt",
    "session_fork",
    "prompt_xray",
    "output_disclosure_set",
    "list_model_capabilities",
    "set_session_model_options",
    "tool_icon_list",
    "tool_icon_upsert",
    "render_html_card",
    "preview_html_card",
    // SubAgent governance & tree control
    "subagent_governance_get",
    "subagent_governance_set",
    "subagent_tree_list",
    "subagent_tree_kill",
    // Ecosystem, skills, marketplace & projects
    "mcp_list",
    "skill_list",
    "project_list",
    "project_create",
    "project_workspace_config_get",
    "marketplace_search",
    "marketplace_install",
    // Git / Worktree defaults & governance
    "git_defaults_get",
    "git_defaults_set",
    "git_status",
    "git_worktree_create",
    "git_worktree_merge",
    "git_branch_prune",
    // Scheduled tasks (legacy + enriched)
    "scheduled_task_list",
    "scheduled_task_upsert",
    "scheduled_task_run_now",
    "scheduled_task_delete",
    "scheduled_task_list_ex",
    "scheduled_task_upsert_ex",
    "scheduled_task_run_now_ex",
    // PR & Issue Console
    "pr_list",
    "pr_detail",
    "pr_create",
    "pr_comment",
    "pr_link_session",
    "pr_checkout_worktree",
    "issue_list",
    "issue_create",
    "issue_comment",
    "issue_set_state",
    "issue_open_worktree_session",
    // Cross-project usage leaderboard
    "usage_leaderboard_get",
    // About diagnostics & GitHub feedback issue loop
    "feedback_collect_diagnostics",
    "feedback_submit_issue",
];

const APPEARANCE_KEYS: &[(&str, &str)] = &[
    ("material", "ui.material"),
    ("focus_style", "ui.focus_style"),
    ("composer_density", "ui.composer_density"),
    ("reduce_motion", "ui.reduce_motion"),
    ("gpu_budget", "ui.gpu_budget"),
    ("theme_preset", "ui.theme_preset"),
    ("appearance_mode", "ui.appearance_mode"),
    ("theme", "ui.theme"),
    ("performance_profile", "ui.performance_profile"),
];

const WALLPAPER_SCENES: &[&str] = &["startup", "project_init", "workspace"];

const GIT_DEFAULT_KEYS: &[(&str, &str)] = &[
    ("default_branch", "git.default_branch"),
    ("worktree_by_default", "git.worktree_by_default"),
    ("auto_prune_merged", "git.auto_prune_merged"),
];

struct McpServerState {
    client: Mutex<Option<NexusClient>>,
    reconnect_cfg: Option<ConnectConfig>,
    privileged_ui_socket: bool,
    stdout: Mutex<tokio::io::Stdout>,
    inflight: Mutex<HashMap<String, AbortHandle>>,
    mutation_lock: Mutex<()>,
}

impl McpServerState {
    async fn resolve_client(&self) -> Option<NexusClient> {
        {
            let guard = self.client.lock().await;
            if let Some(c) = guard.as_ref() {
                return Some(c.clone());
            }
        }
        let cfg = self.reconnect_cfg.clone()?;
        if let Ok(fresh) = NexusClient::connect(cfg).await {
            let mut guard = self.client.lock().await;
            *guard = Some(fresh.clone());
            return Some(fresh);
        }
        None
    }

    async fn drop_dead_client(&self) {
        let mut guard = self.client.lock().await;
        *guard = None;
    }

    async fn write_response(&self, response: &Value) -> Result<(), TransportError> {
        let mut bytes =
            serde_json::to_vec(response).map_err(nexus_protocol::ProtocolError::Serde)?;
        bytes.push(b'\n');
        let mut out = self.stdout.lock().await;
        out.write_all(&bytes).await?;
        out.flush().await?;
        Ok(())
    }
}

pub async fn execute_mcp_server_stdio(client: Option<&NexusClient>) -> Result<(), TransportError> {
    let state = Arc::new(McpServerState {
        client: Mutex::new(client.cloned()),
        reconnect_cfg: None,
        privileged_ui_socket: true,
        stdout: Mutex::new(tokio::io::stdout()),
        inflight: Mutex::new(HashMap::new()),
        mutation_lock: Mutex::new(()),
    });
    run_mcp_server_loop(state).await
}

pub async fn execute_mcp_server_stdio_with_config(
    cfg: ConnectConfig,
    privileged_ui_socket: bool,
) -> Result<(), TransportError> {
    let effective_privileged = privileged_ui_socket
        || cfg
            .socket_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name == "nexusd-ui.sock");
    let initial = NexusClient::connect(cfg.clone()).await.ok();
    let state = Arc::new(McpServerState {
        client: Mutex::new(initial),
        reconnect_cfg: Some(cfg),
        privileged_ui_socket: effective_privileged,
        stdout: Mutex::new(tokio::io::stdout()),
        inflight: Mutex::new(HashMap::new()),
        mutation_lock: Mutex::new(()),
    });
    run_mcp_server_loop(state).await
}

async fn run_mcp_server_loop(state: Arc<McpServerState>) -> Result<(), TransportError> {
    let mut input = BufReader::new(tokio::io::stdin());
    let mut line = String::new();
    let mut tasks: JoinSet<()> = JoinSet::new();

    loop {
        line.clear();
        let n = (&mut input)
            .take((MAX_LINE + 1) as u64)
            .read_line(&mut line)
            .await?;
        if n == 0 {
            break;
        }
        if line.len() > MAX_LINE && !line.ends_with('\n') {
            let err_resp = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32600,
                    "message": format!("JSON-RPC line exceeds {MAX_LINE} byte limit")
                }
            });
            state.write_response(&err_resp).await?;
            // Drain the remainder of the oversized line cleanly so subsequent lines stay framed.
            loop {
                let mut discard = String::new();
                let m = (&mut input).take(64 * 1024).read_line(&mut discard).await?;
                if m == 0 || discard.ends_with('\n') {
                    break;
                }
            }
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                state.write_response(&err_resp).await?;
                continue;
            }
        };

        // JSON-RPC 2.0 batch array support
        if let Value::Array(items) = parsed {
            if items.is_empty() {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32600, "message": "Invalid Request: empty batch" }
                });
                state.write_response(&err_resp).await?;
                continue;
            }
            let mut responses = Vec::new();
            for item in items {
                if let Some(resp) = handle_single_rpc(&state, item).await {
                    responses.push(resp);
                }
            }
            if !responses.is_empty() {
                state.write_response(&Value::Array(responses)).await?;
            }
            continue;
        }

        // Handle notifications immediately without spawning
        if parsed.get("id").is_none() {
            let method = parsed.get("method").and_then(Value::as_str).unwrap_or("");
            if method == "notifications/cancelled"
                && let Some(req_id) = parsed.get("params").and_then(|p| p.get("requestId"))
            {
                let key = id_key(req_id);
                if let Some(handle) = state.inflight.lock().await.remove(&key) {
                    handle.abort();
                }
            }
            continue;
        }

        let method = parsed
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let req_id_key = parsed.get("id").map(id_key).unwrap_or_default();
        // Fast control calls run inline; potentially slow tool/resource calls run in cancellable
        // tasks (mutations serialized by `mutation_lock` so pipelined config writes stay ordered).
        let is_concurrent_read = matches!(method.as_str(), "tools/call" | "resources/read")
            && parsed
                .get("params")
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .map(|n| tool_annotations(n)["readOnlyHint"].as_bool().unwrap_or(false))
                .unwrap_or(false);

        if is_concurrent_read {
            let st = Arc::clone(&state);
            let key_for_task = req_id_key.clone();
            let abort = tasks.spawn(async move {
                let resp = handle_single_rpc(&st, parsed).await;
                st.inflight.lock().await.remove(&key_for_task);
                if let Some(r) = resp {
                    let _ = st.write_response(&r).await;
                }
            });
            state.inflight.lock().await.insert(req_id_key, abort);
        } else {
            let _guard = state.mutation_lock.lock().await;
            if let Some(resp) = handle_single_rpc(&state, parsed).await {
                state.write_response(&resp).await?;
            }
        }
    }

    while tasks.join_next().await.is_some() {}
    Ok(())
}

fn id_key(id: &Value) -> String {
    id.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| id.to_string())
}

async fn handle_single_rpc(state: &Arc<McpServerState>, req: Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-03-26",
                "capabilities": {
                    "tools": {"listChanged": false},
                    "resources": {"listChanged": false}
                },
                "serverInfo": {
                    "name": "nexus-mcp-server",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })),
        "notifications/initialized" | "notifications/cancelled" => None,
        "ping" => Some(json!({"jsonrpc": "2.0", "id": id, "result": {}})),
        "tools/list" => {
            let tools = TOOLS
                .iter()
                .filter(|name| is_tool_visible_for_origin(name, state.privileged_ui_socket))
                .map(|name| {
                    json!({
                        "name": name,
                        "description": tool_description(name),
                        "inputSchema": tool_schema(name),
                        "annotations": tool_annotations(name),
                    })
                })
                .collect::<Vec<_>>();
            Some(json!({"jsonrpc": "2.0", "id": id, "result": {"tools": tools}}))
        }
        "tools/call" => {
            let params = &req["params"];
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            if !TOOLS.contains(&name) {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32602,
                        "message": format!("Unknown tool: {name}")
                    }
                }));
            }
            let client = state.resolve_client().await;
            let result = call_tool(client.as_ref(), params).await;
            if client.is_some()
                && result["isError"] == true
                && result["content"][0]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("Disconnected") || t.contains("EOF"))
            {
                state.drop_dead_client().await;
            }
            Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        }
        "resources/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "resources": [
                    {"uri": "nexus://control-plane/sessions", "name": "Nexus sessions", "mimeType": "application/json"},
                    {"uri": "nexus://control-plane/scheduled-tasks", "name": "Scheduled tasks", "mimeType": "application/json"},
                    {"uri": "nexus://config/redacted", "name": "Redacted configuration", "mimeType": "application/json"},
                    {"uri": "nexus://config/catalog", "name": "Explainable configuration catalog", "mimeType": "application/json"},
                    {"uri": "nexus://daemon/restart-status", "name": "Daemon restart status", "mimeType": "application/json"},
                    {"uri": "nexus://capabilities/models", "name": "Model capabilities", "mimeType": "application/json"},
                    {"uri": "nexus://models", "name": "Available models", "mimeType": "application/json"},
                    {"uri": "nexus://sessions", "name": "Sessions", "mimeType": "application/json"},
                    {"uri": "nexus://projects", "name": "Projects", "mimeType": "application/json"}
                ]
            }
        })),
        "resources/read" => {
            let client = state.resolve_client().await;
            match read_resource(client.as_ref(), &req["params"]).await {
                Ok(res) => Some(json!({"jsonrpc": "2.0", "id": id, "result": res})),
                Err((code, message)) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": code, "message": message }
                })),
            }
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": format!("method not found: {method}")}
        })),
    }
}

fn insert_nested_config_value(map: &mut Map<String, Value>, path: &[String], leaf: Value) {
    if let Some((head, tail)) = path.split_first() {
        if tail.is_empty() {
            map.insert(head.clone(), leaf);
        } else {
            let entry = map
                .entry(head.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            if !entry.is_object() {
                *entry = Value::Object(Map::new());
            }
            if let Value::Object(child) = entry {
                insert_nested_config_value(child, tail, leaf);
            }
        }
    }
}

async fn read_redacted_config_resource(client: &NexusClient, uri: &str) -> Value {
    let mut tree = Map::new();
    let mut revision: Option<u64> = None;
    let mut daemon_boot_id: Option<String> = None;

    let catalog_fields = match client.request(ClientRequest::GetConfigCatalog).await {
        Ok(ServerResponse::ConfigCatalogResult {
            fields,
            daemon_boot_id: boot_id,
            ..
        }) => {
            daemon_boot_id = Some(boot_id);
            fields
        }
        _ => canonical_config_catalog()
            .into_iter()
            .map(|(meta, _)| meta)
            .collect(),
    };

    for field in catalog_fields {
        let dot = field.path.join(".");
        if field.is_secret {
            insert_nested_config_value(
                &mut tree,
                &field.path,
                json!("<redacted:role=secret>"),
            );
            continue;
        }
        if sensitive_config_key(&dot) {
            insert_nested_config_value(&mut tree, &field.path, json!("<redacted>"));
            continue;
        }
        if let Ok(ServerResponse::ConfigValue {
            mut value,
            redacted,
            current_revision,
            ..
        }) = client
            .request(ClientRequest::GetConfig { key: dot })
            .await
        {
            revision = Some(current_revision);
            let leaf = if redacted {
                json!("<redacted:role=secret>")
            } else {
                redact_sensitive(&mut value);
                value
            };
            insert_nested_config_value(&mut tree, &field.path, leaf);
        }
    }

    let payload = json!({
        "revision": revision,
        "daemon_boot_id": daemon_boot_id,
        "config": Value::Object(tree),
    });
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    json!({
        "contents": [{"uri": uri, "mimeType": "application/json", "text": text}]
    })
}

async fn read_resource(client: Option<&NexusClient>, params: &Value) -> Result<Value, (i64, String)> {
    let uri = params["uri"].as_str().unwrap_or("");
    if uri == "nexus://config/redacted" {
        let Some(client) = client else {
            return Err((-32603, "nexusd daemon is not connected".to_string()));
        };
        return Ok(read_redacted_config_resource(client, uri).await);
    }
    let request = match uri {
        "nexus://control-plane/sessions" | "nexus://sessions" => ClientRequest::ListSessions,
        "nexus://projects" => ClientRequest::ListProjects,
        "nexus://control-plane/scheduled-tasks" => ClientRequest::ListScheduledTasks,
        "nexus://config/catalog" => ClientRequest::GetConfigCatalog,
        "nexus://daemon/restart-status" => ClientRequest::GetDaemonRestartStatus,
        "nexus://capabilities/models" => ClientRequest::ListModelCapabilities,
        "nexus://models" => ClientRequest::ListAvailableModels { force_refresh: false },
        _ => return Err((-32002, format!("Resource not found: {uri}"))),
    };
    let Some(client) = client else {
        return Err((-32603, "nexusd daemon is not connected".to_string()));
    };
    match client.request(request).await {
        Ok(ServerResponse::Error { code, message }) => {
            Err((-32603, format!("nexusd error [{code}]: {message}")))
        }
        Ok(response) => {
            let payload = serde_json::to_value(&response).unwrap_or(Value::Null);
            let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
            Ok(json!({
                "contents": [{"uri": uri, "mimeType": "application/json", "text": text}]
            }))
        }
        Err(error) => Err((-32603, error.to_string())),
    }
}

fn wrap_tool_result(payload: Value, is_error: bool) -> Value {
    json!({
        "content": [{"type": "text", "text": payload.to_string()}],
        "isError": is_error
    })
}

async fn resolve_key_apply_mode(client: &NexusClient, key: &str) -> ConfigApplyMode {
    if let Ok(ServerResponse::ConfigExplained { meta }) = client
        .request(ClientRequest::ExplainConfig {
            key: key.to_string(),
        })
        .await
    {
        return meta.apply_mode;
    }
    resolve_field_meta(key)
        .map(|(m, _)| m.apply_mode)
        .unwrap_or(ConfigApplyMode::HotReload)
}

async fn current_config_revision(client: &NexusClient, probe_key: &str) -> Result<u64, String> {
    match client
        .request(ClientRequest::GetConfig {
            key: probe_key.to_string(),
        })
        .await
    {
        Ok(ServerResponse::ConfigValue {
            current_revision, ..
        }) => Ok(current_revision),
        Ok(ServerResponse::Error { code, message }) => Err(format!("{code}: {message}")),
        Ok(other) => Err(format!("unexpected response while reading revision: {other:?}")),
        Err(e) => Err(e.to_string()),
    }
}

async fn commit_config_batch(
    client: &NexusClient,
    ops: Vec<ConfigPatchOp>,
    explicit_revision: Option<u64>,
) -> Result<(ServerResponse, Vec<String>, ConfigApplyMode, Vec<String>), String> {
    let mut keys = Vec::with_capacity(ops.len());
    let mut restart_keys = Vec::new();
    for op in &ops {
        let path = match op {
            ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } => path,
        };
        let dot = path.join(".");
        if resolve_key_apply_mode(client, &dot).await == ConfigApplyMode::RestartRequired {
            restart_keys.push(dot.clone());
        }
        keys.push(dot);
    }
    let apply_mode = if restart_keys.is_empty() {
        ConfigApplyMode::HotReload
    } else {
        ConfigApplyMode::RestartRequired
    };
    let probe_key = keys.first().map(String::as_str).unwrap_or("ui.theme");
    let rev = match explicit_revision {
        Some(r) => r,
        None => current_config_revision(client, probe_key).await?,
    };
    let first = client
        .request(ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: rev,
            ops: ops.clone(),
        })
        .await
        .map_err(|e| e.to_string())?;
    if explicit_revision.is_none()
        && let ServerResponse::Error { ref code, .. } = first
        && (code.contains("CONFLICT") || code.contains("REVISION"))
        && let Ok(fresh_rev) = current_config_revision(client, probe_key).await
    {
        let retry = client
            .request(ClientRequest::ProposeConfigPatch {
                command_id: CommandId::new(),
                expected_revision: fresh_rev,
                ops,
            })
            .await
            .map_err(|e| e.to_string())?;
        return Ok((retry, keys, apply_mode, restart_keys));
    }
    Ok((first, keys, apply_mode, restart_keys))
}

fn validate_wallpaper_payload(scene: &str, config: &Value) -> Result<Value, String> {
    if !WALLPAPER_SCENES.contains(&scene) {
        return Err(format!(
            "unsupported wallpaper scene '{scene}' (expected startup | project_init | workspace)"
        ));
    }
    let Some(obj) = config.as_object() else {
        return Err("wallpaper config must be a JSON object".to_string());
    };
    if let Some(mode) = obj.get("mode").and_then(Value::as_str)
        && !matches!(
            mode,
            "none" | "solid" | "gradient" | "image" | "video" | "canvas"
        )
    {
        return Err(format!(
            "unsupported wallpaper mode '{mode}' (expected none | solid | gradient | image | video | canvas)"
        ));
    }
    if let Some(media) = obj.get("mediaUrl").and_then(Value::as_str) {
        let trimmed = media.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !trimmed.is_empty()
            && (trimmed.contains('\0')
                || trimmed.contains("..")
                || lower.starts_with("javascript:")
                || lower.starts_with("vbscript:")
                || lower.starts_with("data:text/html")
                || lower.starts_with("file:///etc")
                || lower.starts_with("file:///private/etc")
                || lower.starts_with("file:///system")
                || lower.starts_with("/etc/")
                || lower.starts_with("/private/etc/")
                || lower.starts_with("/system/"))
        {
            return Err(format!("unsafe wallpaper mediaUrl rejected: '{trimmed}'"));
        }
    }
    Ok(config.clone())
}

async fn handle_composite_tool(
    client: Option<&NexusClient>,
    name: &str,
    args: &Value,
) -> Option<Value> {
    match name {
        "appearance_get" => {
            let Some(client) = client else {
                return Some(wrap_tool_result(
                    json!({"error": "nexusd connection required", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let mut values = Map::new();
            for &(short_name, full_key) in APPEARANCE_KEYS {
                if let Ok(ServerResponse::ConfigValue { value, .. }) = client
                    .request(ClientRequest::GetConfig {
                        key: full_key.to_string(),
                    })
                    .await
                {
                    values.insert(short_name.to_string(), value);
                }
            }
            Some(wrap_tool_result(
                json!({
                    "appearance": Value::Object(values),
                    "apply_mode": ConfigApplyMode::HotReload.as_str(),
                    "restart_required": false,
                }),
                false,
            ))
        }
        "appearance_set" => {
            let Some(client) = client else {
                return Some(wrap_tool_result(
                    json!({"error": "nexusd connection required", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let Some(obj) = args.as_object() else {
                return Some(wrap_tool_result(
                    json!({"error": "appearance_set arguments must be a JSON object", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let mut ops = Vec::new();
            for &(short_name, full_key) in APPEARANCE_KEYS {
                if let Some(val) = obj.get(short_name).or_else(|| obj.get(full_key)) {
                    ops.push(ConfigPatchOp::Set {
                        path: full_key.split('.').map(String::from).collect(),
                        value: val.clone(),
                    });
                    if short_name == "appearance_mode" && !obj.contains_key("theme") {
                        ops.push(ConfigPatchOp::Set {
                            path: vec!["ui".into(), "theme".into()],
                            value: val.clone(),
                        });
                    }
                }
            }
            if ops.is_empty() {
                return Some(wrap_tool_result(
                    json!({"error": "no recognized appearance keys supplied", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            }
            let explicit_rev = args.get("expected_revision").and_then(Value::as_u64);
            match commit_config_batch(client, ops, explicit_rev).await {
                Ok((resp, applied_keys, apply_mode, restart_keys)) => {
                    let failed = matches!(resp, ServerResponse::Error { .. });
                    let mut payload = serde_json::to_value(&resp).unwrap_or(Value::Null);
                    if let Some(map) = payload.as_object_mut() {
                        map.insert("applied_keys".into(), json!(applied_keys));
                        map.insert("apply_mode".into(), json!(apply_mode.as_str()));
                        map.insert("restart_required".into(), json!(!restart_keys.is_empty()));
                        map.insert("restart_required_keys".into(), json!(restart_keys));
                    }
                    Some(wrap_tool_result(payload, failed))
                }
                Err(e) => Some(wrap_tool_result(
                    json!({"error": e, "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                )),
            }
        }
        "wallpaper_get" => {
            let Some(client) = client else {
                return Some(wrap_tool_result(
                    json!({"error": "nexusd connection required", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let scene_opt = args.get("scene").and_then(Value::as_str).map(str::trim);
            if let Some(scene) = scene_opt
                && !scene.is_empty()
                && scene != "all"
            {
                if !WALLPAPER_SCENES.contains(&scene) {
                    return Some(wrap_tool_result(
                        json!({"error": format!("unsupported wallpaper scene '{scene}'"), "apply_mode": "hot_reload", "restart_required": false}),
                        true,
                    ));
                }
                let key = format!("ui.wallpaper.{scene}");
                return match client.request(ClientRequest::GetConfig { key: key.clone() }).await {
                    Ok(ServerResponse::ConfigValue {
                        value,
                        current_revision,
                        ..
                    }) => Some(wrap_tool_result(
                        json!({
                            "scene": scene,
                            "key": key,
                            "wallpaper": value,
                            "current_revision": current_revision,
                            "apply_mode": ConfigApplyMode::HotReload.as_str(),
                            "restart_required": false,
                        }),
                        false,
                    )),
                    Ok(resp) => Some(wrap_tool_result(
                        serde_json::to_value(&resp).unwrap_or(Value::Null),
                        true,
                    )),
                    Err(e) => Some(wrap_tool_result(json!({"error": e.to_string()}), true)),
                };
            }
            let mut scenes = Map::new();
            for &scene in WALLPAPER_SCENES {
                let key = format!("ui.wallpaper.{scene}");
                if let Ok(ServerResponse::ConfigValue { value, .. }) =
                    client.request(ClientRequest::GetConfig { key }).await
                {
                    scenes.insert(scene.to_string(), value);
                }
            }
            Some(wrap_tool_result(
                json!({
                    "wallpapers": Value::Object(scenes),
                    "apply_mode": ConfigApplyMode::HotReload.as_str(),
                    "restart_required": false,
                }),
                false,
            ))
        }
        "wallpaper_set" => {
            let Some(client) = client else {
                return Some(wrap_tool_result(
                    json!({"error": "nexusd connection required", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let scene = args["scene"].as_str().unwrap_or("").trim();
            let raw_cfg = if let Some(cfg) = args.get("config").filter(|v| v.is_object()) {
                cfg.clone()
            } else {
                let mut m = Map::new();
                for field in [
                    "mode", "preset", "color", "gradient", "mediaUrl", "opacity", "blurPx",
                    "animate", "fpsCap",
                ] {
                    if let Some(v) = args.get(field) {
                        m.insert(field.to_string(), v.clone());
                    }
                }
                Value::Object(m)
            };
            let validated = match validate_wallpaper_payload(scene, &raw_cfg) {
                Ok(v) => v,
                Err(msg) => {
                    return Some(wrap_tool_result(
                        json!({"error": msg, "apply_mode": "hot_reload", "restart_required": false}),
                        true,
                    ));
                }
            };
            let key = format!("ui.wallpaper.{scene}");
            let ops = vec![ConfigPatchOp::Set {
                path: vec!["ui".into(), "wallpaper".into(), scene.to_string()],
                value: validated.clone(),
            }];
            let explicit_rev = args.get("expected_revision").and_then(Value::as_u64);
            match commit_config_batch(client, ops, explicit_rev).await {
                Ok((resp, applied_keys, apply_mode, restart_keys)) => {
                    let failed = matches!(resp, ServerResponse::Error { .. });
                    let mut payload = serde_json::to_value(&resp).unwrap_or(Value::Null);
                    if let Some(map) = payload.as_object_mut() {
                        map.insert("scene".into(), json!(scene));
                        map.insert("key".into(), json!(key));
                        map.insert("wallpaper".into(), validated);
                        map.insert("applied_keys".into(), json!(applied_keys));
                        map.insert("apply_mode".into(), json!(apply_mode.as_str()));
                        map.insert("restart_required".into(), json!(!restart_keys.is_empty()));
                        map.insert("restart_required_keys".into(), json!(restart_keys));
                    }
                    Some(wrap_tool_result(payload, failed))
                }
                Err(e) => Some(wrap_tool_result(
                    json!({"error": e, "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                )),
            }
        }
        "git_defaults_get" => {
            let Some(client) = client else {
                return Some(wrap_tool_result(
                    json!({"error": "nexusd connection required", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let mut values = Map::new();
            for &(short_name, full_key) in GIT_DEFAULT_KEYS {
                if let Ok(ServerResponse::ConfigValue { value, .. }) = client
                    .request(ClientRequest::GetConfig {
                        key: full_key.to_string(),
                    })
                    .await
                {
                    values.insert(short_name.to_string(), value);
                }
            }
            Some(wrap_tool_result(
                json!({
                    "git_defaults": Value::Object(values),
                    "apply_mode": ConfigApplyMode::HotReload.as_str(),
                    "restart_required": false,
                }),
                false,
            ))
        }
        "git_defaults_set" => {
            let Some(client) = client else {
                return Some(wrap_tool_result(
                    json!({"error": "nexusd connection required", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let Some(obj) = args.as_object() else {
                return Some(wrap_tool_result(
                    json!({"error": "git_defaults_set arguments must be a JSON object", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            };
            let mut ops = Vec::new();
            for &(short_name, full_key) in GIT_DEFAULT_KEYS {
                if let Some(val) = obj.get(short_name).or_else(|| obj.get(full_key)) {
                    ops.push(ConfigPatchOp::Set {
                        path: full_key.split('.').map(String::from).collect(),
                        value: val.clone(),
                    });
                }
            }
            if ops.is_empty() {
                return Some(wrap_tool_result(
                    json!({"error": "no recognized git defaults keys supplied", "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                ));
            }
            let explicit_rev = args.get("expected_revision").and_then(Value::as_u64);
            match commit_config_batch(client, ops, explicit_rev).await {
                Ok((resp, applied_keys, apply_mode, restart_keys)) => {
                    let failed = matches!(resp, ServerResponse::Error { .. });
                    let mut payload = serde_json::to_value(&resp).unwrap_or(Value::Null);
                    if let Some(map) = payload.as_object_mut() {
                        map.insert("applied_keys".into(), json!(applied_keys));
                        map.insert("apply_mode".into(), json!(apply_mode.as_str()));
                        map.insert("restart_required".into(), json!(!restart_keys.is_empty()));
                        map.insert("restart_required_keys".into(), json!(restart_keys));
                    }
                    Some(wrap_tool_result(payload, failed))
                }
                Err(e) => Some(wrap_tool_result(
                    json!({"error": e, "apply_mode": "hot_reload", "restart_required": false}),
                    true,
                )),
            }
        }
        _ => None,
    }
}

async fn call_tool(client: Option<&NexusClient>, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let args = &params["arguments"];
    if matches!(name, "config_get" | "config_set") {
        let key = args["key"].as_str().unwrap_or("");
        if key.trim().is_empty() || sensitive_config_key(key) {
            return wrap_tool_result(json!({"error": "ERR_L2_SECRET_READ_FORBIDDEN"}), true);
        }
    }

    if let Some(composite) = handle_composite_tool(client, name, args).await {
        return composite;
    }

    let mut resolved_apply_mode: Option<ConfigApplyMode> = None;
    let mut touched_key_for_mode: Option<String> = None;

    let revision = if matches!(name, "config_set" | "theme_set" | "config_rollback") {
        let probe_key = match name {
            "theme_set" => "ui.theme",
            "config_rollback" => "ui.theme",
            _ => args["key"].as_str().unwrap_or(""),
        };
        if name == "config_set" {
            touched_key_for_mode = Some(probe_key.to_string());
        } else if name == "theme_set" {
            touched_key_for_mode = Some("ui.theme".to_string());
            resolved_apply_mode = Some(ConfigApplyMode::HotReload);
        }
        if let Some(rev) = args.get("expected_revision").and_then(Value::as_u64) {
            if let (Some(c), Some(k)) = (client, touched_key_for_mode.as_deref())
                && resolved_apply_mode.is_none()
            {
                resolved_apply_mode = Some(resolve_key_apply_mode(c, k).await);
            }
            rev
        } else {
            match client {
                Some(c) => match c
                    .request(ClientRequest::GetConfig {
                        key: probe_key.into(),
                    })
                    .await
                {
                    Ok(ServerResponse::ConfigValue {
                        current_revision,
                        meta,
                        ..
                    }) => {
                        if resolved_apply_mode.is_none() {
                            resolved_apply_mode = meta.map(|m| m.apply_mode).or_else(|| {
                                resolve_field_meta(probe_key).ok().map(|(m, _)| m.apply_mode)
                            });
                        }
                        current_revision
                    }
                    _ => {
                        return wrap_tool_result(
                            json!({"error": "Unable to read current config revision"}),
                            true,
                        );
                    }
                },
                None => {
                    return wrap_tool_result(json!({"error": "nexusd connection required"}), true);
                }
            }
        }
    } else {
        0
    };

    let req = (|| -> Option<ClientRequest> {
        match name {
            "config_get" => Some(ClientRequest::GetConfig {
                key: args["key"].as_str().unwrap_or("").to_string(),
            }),
            "config_set" => patch_request(
                args["key"].as_str().unwrap_or(""),
                args.get("value").cloned().unwrap_or(Value::Null),
                revision,
            ),
            "config_catalog" => Some(ClientRequest::GetConfigCatalog),
            "config_explain" => Some(ClientRequest::ExplainConfig {
                key: args["key"].as_str()?.to_string(),
            }),
            "config_history" => Some(ClientRequest::ConfigHistory {
                limit: args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| (n as usize).clamp(1, 100))
                    .unwrap_or(20),
            }),
            "config_rollback" => Some(ClientRequest::RollbackConfig {
                command_id: CommandId::new(),
                target_revision: args["target_revision"].as_u64()?,
                expected_revision: revision,
            }),
            "preset_list" => Some(ClientRequest::ListSettingsPresets),
            "preset_apply" => Some(ClientRequest::ApplySettingsPreset {
                preset_id: args["preset_id"].as_str()?.to_string(),
            }),
            "daemon_restart_status" => Some(ClientRequest::GetDaemonRestartStatus),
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
            "project_workspace_config_get" => Some(ClientRequest::GetProjectWorkspaceConfig {
                project_id: ProjectId(args["project_id"].as_str()?.to_string()),
            }),
            "permission_list" => Some(ClientRequest::ListPermissionRules),
            "scheduled_task_list" => Some(ClientRequest::ListScheduledTasks),
            "scheduled_task_list_ex" => Some(ClientRequest::ListScheduledTasksEx {
                project_id: args
                    .get("project_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                session_id: args
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
            "scheduled_task_upsert_ex" => Some(ClientRequest::UpsertScheduledTaskEx {
                task: serde_json::from_value(args["task"].clone()).ok()?,
                prompt: args["prompt"].as_str()?.to_string(),
                project_id: args
                    .get("project_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                session_id: args
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
            "scheduled_task_run_now_ex" => Some(ClientRequest::RunScheduledTaskNowEx {
                task_id: args["task_id"].as_str()?.to_string(),
            }),
            "subagent_governance_get" => Some(ClientRequest::GetSubAgentGovernance),
            "subagent_governance_set" => {
                let config: SubAgentGovernanceConfig =
                    if let Some(cfg) = args.get("config").filter(|v| v.is_object()) {
                        serde_json::from_value(cfg.clone()).ok()?
                    } else {
                        serde_json::from_value(args.clone()).ok()?
                    };
                Some(ClientRequest::SetSubAgentGovernance {
                    command_id: CommandId::new(),
                    config,
                })
            }
            "subagent_tree_list" => Some(ClientRequest::ListSubAgentTree {
                session_id: SessionId(args["session_id"].as_str()?.to_string()),
            }),
            "subagent_tree_kill" => Some(ClientRequest::KillSubAgentTree {
                command_id: CommandId::new(),
                session_id: SessionId(args["session_id"].as_str()?.to_string()),
                run_id: SubAgentRunId(args["run_id"].as_str()?.to_string()),
                cascade: args.get("cascade").and_then(Value::as_bool).unwrap_or(true),
            }),
            "git_status" => Some(ClientRequest::GitStatus {
                workspace_root: PathBuf::from(
                    args.get("workspace_root")
                        .or_else(|| args.get("repo_path"))
                        .and_then(Value::as_str)?,
                ),
            }),
            "git_worktree_create" => Some(ClientRequest::GitCreateWorktree {
                command_id: CommandId::new(),
                workspace_root: PathBuf::from(
                    args.get("workspace_root")
                        .or_else(|| args.get("repo_path"))
                        .and_then(Value::as_str)?,
                ),
                worktree_path: PathBuf::from(args["worktree_path"].as_str()?),
                branch: args["branch"].as_str()?.to_string(),
                base_ref: args
                    .get("base_ref")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
            "git_worktree_merge" => Some(ClientRequest::GitMergeWorktree {
                repo_path: args["repo_path"].as_str()?.to_string(),
                source_branch: args["source_branch"].as_str()?.to_string(),
                target_branch: args["target_branch"].as_str()?.to_string(),
                delete_source_worktree: args
                    .get("delete_source_worktree")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }),
            "git_branch_prune" => Some(ClientRequest::GitPruneMergedBranches {
                repo_path: args["repo_path"].as_str()?.to_string(),
                base_branch: args
                    .get("base_branch")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                dry_run: args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }),
            "pr_list" => Some(ClientRequest::PrList {
                repo_path: args["repo_path"].as_str()?.to_string(),
                state: args.get("state").and_then(Value::as_str).map(str::to_owned),
                limit: args.get("limit").and_then(Value::as_u64).map(|v| v as u32),
            }),
            "pr_detail" => Some(ClientRequest::PrDetail {
                repo_path: args["repo_path"].as_str()?.to_string(),
                number: args["number"].as_u64()?,
            }),
            "pr_create" => Some(ClientRequest::PrCreate {
                repo_path: args["repo_path"].as_str()?.to_string(),
                title: args["title"].as_str()?.to_string(),
                body: args
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                base: args.get("base").and_then(Value::as_str).map(str::to_owned),
                head: args.get("head").and_then(Value::as_str).map(str::to_owned),
                draft: args.get("draft").and_then(Value::as_bool).unwrap_or(false),
            }),
            "pr_comment" => Some(ClientRequest::PrComment {
                repo_path: args["repo_path"].as_str()?.to_string(),
                number: args["number"].as_u64()?,
                body: args["body"].as_str()?.to_string(),
            }),
            "pr_link_session" => Some(ClientRequest::PrLinkSession {
                session_id: args["session_id"].as_str()?.to_string(),
                repo_path: args["repo_path"].as_str()?.to_string(),
                pr_number: args["pr_number"].as_u64()?,
                pr_url: args["pr_url"].as_str()?.to_string(),
                pr_title: args
                    .get("pr_title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            }),
            "pr_checkout_worktree" => Some(ClientRequest::PrCheckoutWorktree {
                repo_path: args["repo_path"].as_str()?.to_string(),
                number: args["number"].as_u64()?,
                project_id: args
                    .get("project_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
            "issue_list" => Some(ClientRequest::IssueList {
                repo_path: args["repo_path"].as_str()?.to_string(),
                state: args.get("state").and_then(Value::as_str).map(str::to_owned),
                query: args.get("query").and_then(Value::as_str).map(str::to_owned),
                limit: args.get("limit").and_then(Value::as_u64).map(|v| v as u32),
            }),
            "issue_create" => Some(ClientRequest::IssueCreate {
                repo_path: args["repo_path"].as_str()?.to_string(),
                title: args["title"].as_str()?.to_string(),
                body: args
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                labels: args
                    .get("labels")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            "issue_comment" => Some(ClientRequest::IssueComment {
                repo_path: args["repo_path"].as_str()?.to_string(),
                number: args["number"].as_u64()?,
                body: args["body"].as_str()?.to_string(),
            }),
            "issue_set_state" => Some(ClientRequest::IssueSetState {
                repo_path: args["repo_path"].as_str()?.to_string(),
                number: args["number"].as_u64()?,
                state: args["state"].as_str()?.to_string(),
            }),
            "issue_open_worktree_session" => Some(ClientRequest::IssueOpenWorktreeSession {
                repo_path: args["repo_path"].as_str()?.to_string(),
                project_id: args["project_id"].as_str()?.to_string(),
                number: args["number"].as_u64()?,
                title: args["title"].as_str()?.to_string(),
                body: args.get("body").and_then(Value::as_str).map(str::to_owned),
            }),
            "usage_leaderboard_get" => Some(ClientRequest::UsageLeaderboard {
                days: args.get("days").and_then(Value::as_u64).map(|v| v as u32),
            }),
            "feedback_collect_diagnostics" => Some(ClientRequest::CollectDiagnostics {
                client_context: args
                    .get("client_context")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                recent_client_errors: args
                    .get("recent_client_errors")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            "feedback_submit_issue" => Some(ClientRequest::SubmitFeedbackIssue {
                title: args["title"].as_str()?.to_string(),
                body: args
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                category: args
                    .get("category")
                    .and_then(Value::as_str)
                    .unwrap_or("bug")
                    .to_string(),
                repo_slug: args
                    .get("repo_slug")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                include_diagnostics: args
                    .get("include_diagnostics")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                recent_client_errors: args
                    .get("recent_client_errors")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                dry_run: args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }),
            "marketplace_search" => Some(ClientRequest::SearchMarketplaceDetailed {
                query: nexus_types::MarketplaceSearchQuery {
                    query: args["query"].as_str().unwrap_or("").into(),
                    limit: args["limit"].as_u64().map(|v| v as u32),
                },
            }),
            "list_model_capabilities" => Some(ClientRequest::ListModelCapabilities),
            "output_disclosure_set" => {
                serde_json::from_value::<nexus_types::OutputDisclosureLevel>(args["level"].clone())
                    .ok()
                    .map(|level| ClientRequest::SetOutputDisclosure { level })
            }
            "set_session_model_options" => Some(ClientRequest::SetSessionModelOptions {
                session_id: serde_json::from_value(args["session_id"].clone()).ok()?,
                options: serde_json::from_value(args.get("options").cloned().unwrap_or(Value::Null))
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
                workspace_root: args
                    .get("workspace_root")
                    .and_then(Value::as_str)
                    .map(PathBuf::from),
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
                    let am = match &resp {
                        ServerResponse::ConfigValue { meta: Some(m), .. } => m.apply_mode,
                        _ => resolve_field_meta(args["key"].as_str().unwrap_or(""))
                            .map(|(m, _)| m.apply_mode)
                            .unwrap_or(ConfigApplyMode::HotReload),
                    };
                    if let Some(map) = value.as_object_mut() {
                        map.insert("apply_mode".into(), json!(am.as_str()));
                        map.insert(
                            "restart_required".into(),
                            json!(am == ConfigApplyMode::RestartRequired),
                        );
                    }
                } else if matches!(name, "config_set" | "theme_set") {
                    let am = resolved_apply_mode.unwrap_or(ConfigApplyMode::HotReload);
                    let restart_req = am == ConfigApplyMode::RestartRequired;
                    let restart_keys: Vec<String> = if restart_req {
                        touched_key_for_mode.into_iter().collect()
                    } else {
                        Vec::new()
                    };
                    if let Some(map) = value.as_object_mut() {
                        map.insert("apply_mode".into(), json!(am.as_str()));
                        map.insert("restart_required".into(), json!(restart_req));
                        map.insert("restart_required_keys".into(), json!(restart_keys));
                    }
                } else if name == "config_catalog"
                    && let ServerResponse::ConfigCatalogResult {
                        pending_restart_keys,
                        ..
                    } = &resp
                {
                    let restart_req = !pending_restart_keys.is_empty();
                    if let Some(map) = value.as_object_mut() {
                        map.insert(
                            "apply_mode".into(),
                            json!(if restart_req {
                                ConfigApplyMode::RestartRequired.as_str()
                            } else {
                                ConfigApplyMode::HotReload.as_str()
                            }),
                        );
                        map.insert("restart_required".into(), json!(restart_req));
                    }
                } else if name == "config_explain"
                    && let ServerResponse::ConfigExplained { meta } = &resp
                {
                    if let Some(map) = value.as_object_mut() {
                        map.insert("apply_mode".into(), json!(meta.apply_mode.as_str()));
                        map.insert(
                            "restart_required".into(),
                            json!(meta.apply_mode == ConfigApplyMode::RestartRequired),
                        );
                    }
                } else if name == "config_rollback" && !failed {
                    let (restart_required, restart_keys) = match client
                        .request(ClientRequest::GetDaemonRestartStatus)
                        .await
                    {
                        Ok(ServerResponse::DaemonRestartStatusResult { status }) => {
                            (status.restart_required, status.pending_keys)
                        }
                        _ => (false, Vec::new()),
                    };
                    let apply_mode = if restart_required {
                        ConfigApplyMode::RestartRequired
                    } else {
                        ConfigApplyMode::HotReload
                    };
                    if let Some(map) = value.as_object_mut() {
                        map.insert("apply_mode".into(), json!(apply_mode.as_str()));
                        map.insert("restart_required".into(), json!(restart_required));
                        map.insert("restart_required_keys".into(), json!(restart_keys));
                    }
                } else if matches!(
                    name,
                    "config_history" | "preset_list" | "subagent_governance_set"
                ) {
                    if let Some(map) = value.as_object_mut() {
                        map.insert(
                            "apply_mode".into(),
                            json!(ConfigApplyMode::HotReload.as_str()),
                        );
                        map.insert("restart_required".into(), json!(false));
                    }
                } else if name == "preset_apply"
                    && let ServerResponse::SettingsPresetApplied {
                        apply_mode,
                        restart_required_keys,
                        ..
                    } = &resp
                {
                    if let Some(map) = value.as_object_mut() {
                        map.insert("apply_mode".into(), json!(apply_mode.as_str()));
                        map.insert(
                            "restart_required".into(),
                            json!(!restart_required_keys.is_empty()),
                        );
                    }
                } else if name == "daemon_restart_status"
                    && let ServerResponse::DaemonRestartStatusResult { status } = &resp
                {
                    value = json!({
                        "restart_required": status.restart_required,
                        "pending_keys": status.pending_keys,
                        "daemon_boot_id": status.daemon_boot_id,
                        "apply_mode": if status.restart_required {
                            ConfigApplyMode::RestartRequired.as_str()
                        } else {
                            ConfigApplyMode::HotReload.as_str()
                        },
                        "status": status,
                    });
                } else if name == "marketplace_search"
                    && let ServerResponse::MarketplaceSearchDetailedResults {
                        package_ids,
                        source,
                        items,
                    } = &resp
                {
                    value = json!({"package_ids": package_ids, "source": source, "items": items});
                }
                (value, failed)
            }
            Err(e) => (json!({"error": e.to_string()}), true),
        }
    } else {
        (
            json!({
                "error": if client.is_none() {
                    "tool unavailable without a connected nexusd"
                } else {
                    "invalid arguments or unsupported operation"
                }
            }),
            true,
        )
    };
    wrap_tool_result(result, is_error)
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
    ["providers", "auth", "mcp", "routing", "credentials", "security", "policy"].contains(&root)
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
        "config_get" | "config_explain" => {
            json!({"type": "object", "properties": {"key": {"type": "string"}}, "required": ["key"]})
        }
        "config_set" => {
            json!({
                "type": "object",
                "properties": {
                    "key": {"type": "string"},
                    "value": {
                        "anyOf": [
                            {"type": "string"},
                            {"type": "number"},
                            {"type": "boolean"},
                            {"type": "array", "items": {"type": "string"}},
                            {"type": "object", "additionalProperties": true}
                        ],
                        "description": "Configuration value to write"
                    },
                    "expected_revision": {"type": "integer"}
                },
                "required": ["key", "value"]
            })
        }
        "config_history" => {
            json!({"type": "object", "properties": {"limit": {"type": "integer"}}})
        }
        "config_rollback" => {
            json!({"type": "object", "properties": {"target_revision": {"type": "integer"}, "expected_revision": {"type": "integer"}}, "required": ["target_revision"]})
        }
        "preset_apply" => {
            json!({"type": "object", "properties": {"preset_id": {"type": "string", "enum": ["eco_battery", "balanced_flagship", "geek_max"]}}, "required": ["preset_id"]})
        }
        "theme_set" => {
            json!({"type": "object", "properties": {"theme": {"type": "string", "enum": ["auto", "dark", "light"]}, "expected_revision": {"type": "integer"}}, "required": ["theme"]})
        }
        "appearance_set" => {
            json!({
                "type": "object",
                "properties": {
                    "material": {"type": "string", "enum": ["liquid-glass", "neural-console"], "description": "Desktop surface material style"},
                    "focus_style": {"type": "string", "enum": ["pill", "subtle-glow", "none", "minimal", "glow", "ring"], "description": "Focus indicator style"},
                    "composer_density": {"type": "string", "enum": ["compact", "comfortable", "spacious"], "description": "Prompt composer vertical density"},
                    "reduce_motion": {"type": "boolean", "description": "Disable non-essential animations and wallpaper loops"},
                    "gpu_budget": {"type": "string", "enum": ["low", "balanced", "high"], "description": "GPU rendering & vibrancy budget tier"},
                    "theme_preset": {"type": "string", "enum": ["tahoe-glass", "linear-carbon", "tokyo-night", "paper-light", "solarized"], "description": "Visual theme preset identifier"},
                    "appearance_mode": {"type": "string", "enum": ["auto", "dark", "light"], "description": "Color appearance mode alias"},
                    "theme": {"type": "string", "enum": ["auto", "dark", "light"], "description": "Shared appearance theme"},
                    "performance_profile": {"type": "string", "enum": ["eco_battery", "balanced_flagship", "geek_max", "custom"], "description": "Active performance & visual preset profile"},
                    "expected_revision": {"type": "integer", "description": "Optional optimistic CAS config revision"}
                }
            })
        }
        "wallpaper_get" => {
            json!({"type": "object", "properties": {"scene": {"type": "string", "enum": ["startup", "project_init", "workspace", "all"]}}})
        }
        "wallpaper_set" => {
            json!({
                "type": "object",
                "properties": {
                    "scene": {"type": "string", "enum": ["startup", "project_init", "workspace"]},
                    "config": {
                        "type": "object",
                        "properties": {
                            "mode": {"type": "string", "enum": ["none", "solid", "gradient", "image", "video", "canvas"]},
                            "preset": {"type": "string"},
                            "color": {"type": "string"},
                            "gradient": {"type": "string"},
                            "mediaUrl": {"type": "string"},
                            "opacity": {"type": "number"},
                            "blurPx": {"type": "number"},
                            "animate": {"type": "boolean"},
                            "fpsCap": {"type": "integer"}
                        }
                    },
                    "mode": {"type": "string", "enum": ["none", "solid", "gradient", "image", "video", "canvas"]},
                    "preset": {"type": "string"},
                    "color": {"type": "string"},
                    "gradient": {"type": "string"},
                    "mediaUrl": {"type": "string"},
                    "opacity": {"type": "number"},
                    "blurPx": {"type": "number"},
                    "animate": {"type": "boolean"},
                    "fpsCap": {"type": "integer"},
                    "expected_revision": {"type": "integer"}
                },
                "required": ["scene"]
            })
        }
        "subagent_governance_set" => {
            json!({
                "type": "object",
                "properties": {
                    "max_depth": {"type": "integer"},
                    "max_concurrent_per_session": {"type": "integer"},
                    "max_total_per_session": {"type": "integer"},
                    "config": {
                        "type": "object",
                        "properties": {
                            "max_depth": {"type": "integer"},
                            "max_concurrent_per_session": {"type": "integer"},
                            "max_total_per_session": {"type": "integer"}
                        }
                    }
                }
            })
        }
        "subagent_tree_list" => {
            json!({"type": "object", "properties": {"session_id": {"type": "string"}}, "required": ["session_id"]})
        }
        "subagent_tree_kill" => {
            json!({"type": "object", "properties": {"session_id": {"type": "string"}, "run_id": {"type": "string"}, "cascade": {"type": "boolean"}}, "required": ["session_id", "run_id"]})
        }
        "git_defaults_set" => {
            json!({
                "type": "object",
                "properties": {
                    "default_branch": {"type": "string"},
                    "worktree_by_default": {"type": "boolean"},
                    "auto_prune_merged": {"type": "boolean"},
                    "expected_revision": {"type": "integer"}
                }
            })
        }
        "project_workspace_config_get" => {
            json!({"type": "object", "properties": {"project_id": {"type": "string"}}, "required": ["project_id"]})
        }
        "git_status" => {
            json!({"type": "object", "properties": {"workspace_root": {"type": "string"}, "repo_path": {"type": "string"}}})
        }
        "git_worktree_create" => {
            json!({"type": "object", "properties": {"workspace_root": {"type": "string"}, "worktree_path": {"type": "string"}, "branch": {"type": "string"}, "base_ref": {"type": "string"}}, "required": ["workspace_root", "worktree_path", "branch"]})
        }
        "git_worktree_merge" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "source_branch": {"type": "string"}, "target_branch": {"type": "string"}, "delete_source_worktree": {"type": "boolean"}}, "required": ["repo_path", "source_branch", "target_branch"]})
        }
        "git_branch_prune" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "base_branch": {"type": "string"}, "dry_run": {"type": "boolean"}}, "required": ["repo_path"]})
        }
        "scheduled_task_list_ex" => {
            json!({"type": "object", "properties": {"project_id": {"type": "string"}, "session_id": {"type": "string"}}})
        }
        "scheduled_task_upsert_ex" => {
            json!({
                "type": "object",
                "properties": {
                    "task": {
                        "type": "object",
                        "properties": {
                            "id": {"type": "string"},
                            "name": {"type": "string"},
                            "cron": {"type": "string"},
                            "enabled": {"type": "boolean"}
                        },
                        "required": ["name", "cron"]
                    },
                    "prompt": {"type": "string"},
                    "project_id": {"type": "string"},
                    "session_id": {"type": "string"}
                },
                "required": ["task", "prompt"]
            })
        }
        "scheduled_task_run_now_ex" => {
            json!({"type": "object", "properties": {"task_id": {"type": "string"}}, "required": ["task_id"]})
        }
        "pr_list" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "state": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["repo_path"]})
        }
        "pr_detail" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "number": {"type": "integer"}}, "required": ["repo_path", "number"]})
        }
        "pr_create" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "title": {"type": "string"}, "body": {"type": "string"}, "base": {"type": "string"}, "head": {"type": "string"}, "draft": {"type": "boolean"}}, "required": ["repo_path", "title"]})
        }
        "pr_comment" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "number": {"type": "integer"}, "body": {"type": "string"}}, "required": ["repo_path", "number", "body"]})
        }
        "pr_link_session" => {
            json!({"type": "object", "properties": {"session_id": {"type": "string"}, "repo_path": {"type": "string"}, "pr_number": {"type": "integer"}, "pr_url": {"type": "string"}, "pr_title": {"type": "string"}}, "required": ["session_id", "repo_path", "pr_number", "pr_url"]})
        }
        "pr_checkout_worktree" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "number": {"type": "integer"}, "project_id": {"type": "string"}}, "required": ["repo_path", "number"]})
        }
        "issue_list" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "state": {"type": "string"}, "query": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["repo_path"]})
        }
        "issue_create" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "title": {"type": "string"}, "body": {"type": "string"}, "labels": {"type": "array", "items": {"type": "string"}}}, "required": ["repo_path", "title"]})
        }
        "issue_comment" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "number": {"type": "integer"}, "body": {"type": "string"}}, "required": ["repo_path", "number", "body"]})
        }
        "issue_set_state" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "number": {"type": "integer"}, "state": {"type": "string"}}, "required": ["repo_path", "number", "state"]})
        }
        "issue_open_worktree_session" => {
            json!({"type": "object", "properties": {"repo_path": {"type": "string"}, "project_id": {"type": "string"}, "number": {"type": "integer"}, "title": {"type": "string"}, "body": {"type": "string"}}, "required": ["repo_path", "project_id", "number", "title"]})
        }
        "usage_leaderboard_get" => {
            json!({"type": "object", "properties": {"days": {"type": "integer"}}})
        }
        "feedback_collect_diagnostics" => {
            json!({
                "type": "object",
                "properties": {
                    "client_context": {"type": "string", "description": "Optional client/UI context text (strictly redacted server-side)"},
                    "recent_client_errors": {"type": "array", "items": {"type": "string"}, "description": "Optional recent client error lines (max 30 retained, strictly redacted)"}
                }
            })
        }
        "feedback_submit_issue" => {
            json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "GitHub Issue title"},
                    "body": {"type": "string", "description": "GitHub Issue description body"},
                    "category": {"type": "string", "description": "Feedback category (bug | crash | feature | docs)"},
                    "repo_slug": {"type": "string", "description": "Optional target GitHub owner/repo override"},
                    "include_diagnostics": {"type": "boolean", "description": "Attach redacted DiagnosticBundle markdown summary (default true)"},
                    "recent_client_errors": {"type": "array", "items": {"type": "string"}, "description": "Optional recent client errors attached with diagnostics"},
                    "dry_run": {"type": "boolean", "description": "Preview redacted issue body and prefilled browser fallback URL without invoking gh CLI"}
                },
                "required": ["title"]
            })
        }
        "session_create" => {
            json!({"type": "object", "properties": {"title": {"type": "string"}, "project_id": {"type": "string"}, "workspace_root": {"type": "string"}}})
        }
        "output_disclosure_set" => {
            json!({"type": "object", "properties": {"level": {"type": "string", "enum": ["compact", "balanced", "verbose"]}}, "required": ["level"]})
        }
        "set_session_model_options" => {
            json!({
                "type": "object",
                "properties": {
                    "session_id": {"type": "string"},
                    "options": {
                        "type": "object",
                        "properties": {
                            "reasoning_effort": {"type": "string", "enum": ["none", "minimal", "low", "medium", "high", "xhigh", "max"]},
                            "temperature": {"type": "number"},
                            "service_tier": {"type": "string"},
                            "verbosity": {"type": "string"},
                            "thinking_budget_tokens": {"type": "integer"}
                        }
                    }
                },
                "required": ["session_id", "options"]
            })
        }
        "tool_icon_upsert" => {
            json!({
                "type": "object",
                "properties": {
                    "tool_name": {"type": "string"},
                    "icon": {
                        "type": "object",
                        "properties": {
                            "icon_url": {"type": "string"},
                            "semantic_icon": {"type": "string"},
                            "accent_color": {"type": "string"}
                        }
                    }
                },
                "required": ["tool_name", "icon"]
            })
        }
        "project_create" => {
            json!({"type": "object", "properties": {"name": {"type": "string"}, "root_path": {"type": "string"}}, "required": ["name", "root_path"]})
        }
        "session_prompt" => {
            json!({"type": "object", "properties": {"session_id": {"type": "string"}, "expected_state_rev": {"type": "integer"}, "prompt": {"type": "string"}}, "required": ["session_id", "expected_state_rev", "prompt"]})
        }
        "session_fork" => {
            json!({
                "type": "object",
                "properties": {
                    "session_id": {"type": "string", "description": "Parent session ID to fork from"},
                    "at_ledger_seq": {"type": "integer", "description": "Optional ledger sequence point to fork at"},
                    "title": {"type": "string", "description": "Optional title for the forked session"},
                    "target_project_id": {"type": "string", "description": "Optional destination project ID for the forked session"},
                    "target_section_id": {"type": "string", "description": "Optional destination section ID for the forked session"}
                },
                "required": ["session_id"]
            })
        }
        "prompt_xray" => {
            json!({"type": "object", "properties": {"session_id": {"type": "string"}}, "required": ["session_id"]})
        }
        "render_html_card" => {
            json!({
                "type": "object",
                "properties": {
                    "session_id": {"type": "string"},
                    "card": {
                        "type": "object",
                        "properties": {
                            "title": {"type": "string"},
                            "html": {"type": "string"},
                            "height": {"type": "integer"}
                        },
                        "required": ["title", "html"]
                    }
                },
                "required": ["session_id", "card"]
            })
        }
        "preview_html_card" => {
            json!({
                "type": "object",
                "properties": {
                    "card": {
                        "type": "object",
                        "properties": {
                            "title": {"type": "string"},
                            "html": {"type": "string"},
                            "width": {"type": "integer"}
                        },
                        "required": ["html"]
                    }
                },
                "required": ["card"]
            })
        }
        "scheduled_task_upsert" => {
            json!({
                "type": "object",
                "properties": {
                    "task": {
                        "type": "object",
                        "properties": {
                            "id": {"type": "string"},
                            "name": {"type": "string"},
                            "cron": {"type": "string"},
                            "prompt": {"type": "string"},
                            "enabled": {"type": "boolean"}
                        },
                        "required": ["name", "cron", "prompt"]
                    }
                },
                "required": ["task"]
            })
        }
        "scheduled_task_run_now" | "scheduled_task_delete" => {
            json!({"type": "object", "properties": {"task_id": {"type": "string"}}, "required": ["task_id"]})
        }
        "marketplace_search" => {
            json!({"type": "object", "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["query"]})
        }
        "marketplace_install" => {
            json!({"type": "object", "properties": {"package_id": {"type": "string"}, "source_url": {"type": "string"}, "version": {"type": "string"}, "local_source_path": {"type": "string"}}, "required": ["package_id"]})
        }
        _ => json!({"type": "object", "properties": {}}),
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
                call_tool(None, &json!({"name": "config_get", "arguments": {"key": key}})).await;
            assert_eq!(
                response["isError"], true,
                "L2 bypass key was not blocked: {key}"
            );
        }
    }

    #[test]
    fn wallpaper_validator_rejects_traversal_and_unsafe_schemes() {
        assert!(
            validate_wallpaper_payload(
                "workspace",
                &json!({"mode": "image", "mediaUrl": "../../etc/passwd"})
            )
            .is_err()
        );
        assert!(
            validate_wallpaper_payload(
                "startup",
                &json!({"mode": "image", "mediaUrl": "javascript:alert(1)"})
            )
            .is_err()
        );
        assert!(
            validate_wallpaper_payload(
                "startup",
                &json!({"mode": "invalid_mode"})
            )
            .is_err()
        );
        assert!(
            validate_wallpaper_payload(
                "workspace",
                &json!({"mode": "gradient", "preset": "tahoe-aurora", "opacity": 0.85, "blurPx": 8, "animate": true, "fpsCap": 30})
            )
            .is_ok()
        );
        assert!(
            validate_wallpaper_payload("workspace", &json!({"mode": "none", "animate": false}))
                .is_ok()
        );
    }

    #[tokio::test]
    async fn resources_read_returns_standard_json_rpc_errors_and_schemas_are_strict() {
        let missing = read_resource(None, &json!({"uri": "nexus://does/not/exist"})).await;
        assert!(matches!(missing, Err((-32002, _))));
        let disconnected = read_resource(None, &json!({"uri": "nexus://config/redacted"})).await;
        assert!(matches!(disconnected, Err((-32603, _))));

        // Every tool schema has valid strict object shape (no bare `{}` for config_set.value)
        let cfg_schema = tool_schema("config_set");
        assert!(cfg_schema["properties"]["value"]["anyOf"].is_array());
        assert!(tool_schema("render_html_card")["properties"]["card"]["properties"].is_object());
        assert!(tool_schema("set_session_model_options")["properties"]["options"]["properties"].is_object());

        // ExternalMcp on agent.sock hides all privileged/agent.sock-denied tools while keeping allowed read-only tools visible
        for denied in [
            "git_worktree_merge",
            "config_rollback",
            "session_create",
            "session_prompt",
            "session_fork",
            "prompt_xray",
            "output_disclosure_set",
            "set_session_model_options",
            "render_html_card",
            "preview_html_card",
            "project_create",
            "project_workspace_config_get",
            "marketplace_search",
            "git_status",
            "pr_list",
            "pr_detail",
            "issue_list",
        ] {
            assert!(
                !is_tool_visible_for_origin(denied, false),
                "agent.sock must hide denied tool '{denied}'"
            );
            assert!(
                is_tool_visible_for_origin(denied, true),
                "privileged ui.sock must expose '{denied}'"
            );
        }
        for allowed in ["config_get", "session_list", "mcp_list", "skill_list", "project_list"] {
            assert!(
                is_tool_visible_for_origin(allowed, false),
                "agent.sock must keep allowed read-only tool '{allowed}' visible"
            );
        }
    }
}

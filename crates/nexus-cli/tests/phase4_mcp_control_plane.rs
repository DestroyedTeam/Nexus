//! Phase 4 (`v0.2.0-M4`) CLI MCP Server control-plane & TUI `/status` integration tests:
//! 1. `nexus mcp-server --stdio` `tools/list` exposes 45+ full-coverage external control-plane tools.
//! 2. `config_catalog`, `preset_apply`, `wallpaper_set`, `config_set` (hot_reload & restart_required),
//!    and `daemon_restart_status` return `apply_mode` & `restart_required` cleanly over UDS.
//! 3. TUI `/status` inline slash command is registered in both autocomplete and action dispatch.

use bytes::{Bytes, BytesMut};
use nexus_cli::transport::ConnectionStatus;
use nexus_cli::tui::{TuiState, try_handle_local_slash_command};
use nexus_protocol::{ClientKind, ClientRequest, FrameTag, ServerResponse, WireFrame};
use nexus_types::{
    ConfigApplyMode, ConfigFieldMeta, ConfigPatchOp, ConfigRiskLevel, DaemonRestartStatus,
    PROTOCOL_VERSION, SubAgentGovernanceConfig, builtin_settings_presets,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;
use tokio::sync::Mutex;

struct MockControlPlaneState {
    revision: u64,
    boot_id: String,
    values: BTreeMap<String, Value>,
    pending_restart_keys: BTreeSet<String>,
    subagent_gov: SubAgentGovernanceConfig,
}

impl MockControlPlaneState {
    fn new() -> Self {
        let mut values = BTreeMap::new();
        values.insert("ui.theme".into(), json!("auto"));
        values.insert("ui.material".into(), json!("liquid-glass"));
        values.insert("ui.performance_profile".into(), json!("balanced_flagship"));
        values.insert("telemetry.otlp_endpoint".into(), json!(""));
        Self {
            revision: 1,
            boot_id: "nexusd_phase4_mcp_test".into(),
            values,
            pending_restart_keys: BTreeSet::new(),
            subagent_gov: SubAgentGovernanceConfig::default(),
        }
    }

    fn apply_mode_for(key: &str) -> ConfigApplyMode {
        if key.starts_with("daemon.")
            || key.starts_with("telemetry.")
            || key.starts_with("network.")
            || key.starts_with("security.")
            || key == "mcp.servers"
        {
            ConfigApplyMode::RestartRequired
        } else {
            ConfigApplyMode::HotReload
        }
    }

    fn meta_for(key: &str) -> ConfigFieldMeta {
        let am = Self::apply_mode_for(key);
        ConfigFieldMeta {
            path: key.split('.').map(String::from).collect(),
            title: key.to_string(),
            title_en: key.to_string(),
            description_zh: format!("配置项 {key}"),
            description_en: format!("Setting {key}"),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: am == ConfigApplyMode::HotReload,
            apply_mode: am,
            category: key.split('.').next().unwrap_or("daemon").to_string(),
        }
    }
}

async fn spawn_mock_nexusd_uds(sock_path: &std::path::Path) -> tokio::task::JoinHandle<()> {
    let listener = UnixListener::bind(sock_path).expect("bind mock UDS");
    let state = Arc::new(Mutex::new(MockControlPlaneState::new()));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let st = state.clone();
            tokio::spawn(async move {
                let mut buf = BytesMut::with_capacity(8192);
                let mut is_human_origin = true;
                loop {
                    while let Ok(Some(frame)) = WireFrame::try_decode(&mut buf) {
                        if frame.tag != FrameTag::ControlRpc {
                            continue;
                        }
                        let Ok(req) = serde_json::from_slice::<ClientRequest>(&frame.payload)
                        else {
                            continue;
                        };
                        let resp = {
                            let mut guard = st.lock().await;
                            match req {
                                ClientRequest::Hello { client_kind, .. } => {
                                    if client_kind == ClientKind::ExternalMcp {
                                        is_human_origin = false;
                                    }
                                    ServerResponse::HelloAck {
                                        protocol_version: PROTOCOL_VERSION,
                                        daemon_boot_id: guard.boot_id.clone(),
                                        daemon_version: env!("CARGO_PKG_VERSION").into(),
                                    }
                                }
                                ClientRequest::GetConfigCatalog => {
                                    ServerResponse::ConfigCatalogResult {
                                        fields: vec![
                                            MockControlPlaneState::meta_for("ui.material"),
                                            MockControlPlaneState::meta_for(
                                                "ui.wallpaper.workspace",
                                            ),
                                            MockControlPlaneState::meta_for(
                                                "telemetry.otlp_endpoint",
                                            ),
                                            MockControlPlaneState::meta_for("daemon.socket_dir"),
                                        ],
                                        pending_restart_keys: guard
                                            .pending_restart_keys
                                            .iter()
                                            .cloned()
                                            .collect(),
                                        daemon_boot_id: guard.boot_id.clone(),
                                    }
                                }
                                ClientRequest::GetDaemonRestartStatus => {
                                    let pending: Vec<String> =
                                        guard.pending_restart_keys.iter().cloned().collect();
                                    ServerResponse::DaemonRestartStatusResult {
                                        status: DaemonRestartStatus {
                                            restart_required: !pending.is_empty(),
                                            pending_keys: pending,
                                            daemon_boot_id: guard.boot_id.clone(),
                                        },
                                    }
                                }
                                ClientRequest::ExplainConfig { key } => {
                                    ServerResponse::ConfigExplained {
                                        meta: MockControlPlaneState::meta_for(&key),
                                    }
                                }
                                ClientRequest::GetConfig { key } => {
                                    let val = guard
                                        .values
                                        .get(&key)
                                        .cloned()
                                        .unwrap_or(Value::Null);
                                    ServerResponse::ConfigValue {
                                        key: key.clone(),
                                        value: val,
                                        redacted: false,
                                        risk_level: ConfigRiskLevel::L0Safe,
                                        current_revision: guard.revision,
                                        meta: Some(MockControlPlaneState::meta_for(&key)),
                                    }
                                }
                                ClientRequest::ProposeConfigPatch {
                                    command_id,
                                    expected_revision,
                                    ops,
                                } => {
                                    if expected_revision != guard.revision {
                                        ServerResponse::Error {
                                            code: "ERR_CONFIG_REVISION_CONFLICT".into(),
                                            message: format!(
                                                "expected {expected_revision}, actual {}",
                                                guard.revision
                                            ),
                                        }
                                    } else {
                                        for op in ops {
                                            if let ConfigPatchOp::Set { path, value } = op {
                                                let dot = path.join(".");
                                                if MockControlPlaneState::apply_mode_for(&dot)
                                                    == ConfigApplyMode::RestartRequired
                                                {
                                                    guard.pending_restart_keys.insert(dot.clone());
                                                }
                                                guard.values.insert(dot, value);
                                            }
                                        }
                                        guard.revision += 1;
                                        ServerResponse::CommandApplied {
                                            command_id,
                                            new_state_rev: guard.revision,
                                        }
                                    }
                                }
                                ClientRequest::ListSettingsPresets => {
                                    ServerResponse::SettingsPresetsResult {
                                        presets: builtin_settings_presets(),
                                        active_preset: guard
                                            .values
                                            .get("ui.performance_profile")
                                            .and_then(Value::as_str)
                                            .unwrap_or("balanced_flagship")
                                            .to_string(),
                                    }
                                }
                                ClientRequest::ApplySettingsPreset { preset_id } => {
                                    if !is_human_origin {
                                        ServerResponse::Error {
                                            code: "ERR_ORIGIN_FORBIDDEN".into(),
                                            message: "verified human required".into(),
                                        }
                                    } else if let Some(p) = builtin_settings_presets()
                                        .into_iter()
                                        .find(|p| p.id == preset_id)
                                    {
                                        let mut applied_keys = Vec::new();
                                        for (k, v) in p.patches {
                                            applied_keys.push(k.clone());
                                            guard.values.insert(k, v);
                                        }
                                        guard.subagent_gov = p.subagent_governance.clone();
                                        guard.revision += 1;
                                        ServerResponse::SettingsPresetApplied {
                                            preset_id: p.id,
                                            applied_keys,
                                            apply_mode: p.apply_mode,
                                            restart_required_keys: Vec::new(),
                                            subagent_governance: p.subagent_governance,
                                        }
                                    } else {
                                        ServerResponse::Error {
                                            code: "ERR_UNKNOWN_SETTINGS_PRESET".into(),
                                            message: preset_id,
                                        }
                                    }
                                }
                                ClientRequest::RollbackConfig { command_id, .. } => {
                                    if !is_human_origin {
                                        ServerResponse::Error {
                                            code: "ERR_ORIGIN_FORBIDDEN".into(),
                                            message: "config rollback requires verified human"
                                                .into(),
                                        }
                                    } else {
                                        guard.revision += 1;
                                        ServerResponse::CommandApplied {
                                            command_id,
                                            new_state_rev: guard.revision,
                                        }
                                    }
                                }
                                ClientRequest::GitMergeWorktree { .. }
                                | ClientRequest::GitPruneMergedBranches { .. }
                                | ClientRequest::PrCreate { .. }
                                | ClientRequest::IssueCreate { .. } => {
                                    if !is_human_origin {
                                        ServerResponse::Error {
                                            code: "ERR_ORIGIN_FORBIDDEN".into(),
                                            message: "verified human required".into(),
                                        }
                                    } else {
                                        ServerResponse::Error {
                                            code: "ERR_MOCK_OK".into(),
                                            message: "authorized in mock".into(),
                                        }
                                    }
                                }
                                _ => ServerResponse::Error {
                                    code: "ERR_MOCK_UNHANDLED".into(),
                                    message: "unhandled in mock".into(),
                                },
                            }
                        };
                        let encoded = WireFrame {
                            tag: FrameTag::ControlRpc,
                            channel_id: frame.channel_id,
                            payload: Bytes::from(serde_json::to_vec(&resp).unwrap()),
                        }
                        .encode()
                        .unwrap();
                        if stream.write_all(&encoded).await.is_err() {
                            return;
                        }
                    }
                    let Ok(n) = stream.read_buf(&mut buf).await else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                }
            });
        }
    })
}

fn parse_tool_json(resp: &Value) -> Value {
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .expect("MCP content[0].text string");
    serde_json::from_str(text).expect("valid JSON tool payload")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phase4_mcp_server_exposes_45_plus_tools_and_apply_mode_contract() {
    let sock_dir = tempfile::Builder::new()
        .prefix("nx-p4-mcp-")
        .tempdir_in("/tmp")
        .unwrap();
    let sock = sock_dir.path().join("nexusd-ui.sock");
    let server_task = spawn_mock_nexusd_uds(&sock).await;

    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_nexus"))
        .args([
            "--socket",
            sock.to_str().unwrap(),
            "--no-auto-spawn",
            "mcp-server",
            "--stdio",
            "--privileged-ui-socket",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "phase4-test", "version": "1.0"}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "config_catalog", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "preset_apply", "arguments": {"preset_id": "geek_max"}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "wallpaper_set", "arguments": {"scene": "workspace", "mode": "none", "opacity": 0.8, "blurPx": 10, "animate": false, "fpsCap": 30}}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "config_set", "arguments": {"key": "telemetry.otlp_endpoint", "value": "http://127.0.0.1:4318"}}}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "daemon_restart_status", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "config_set", "arguments": {"key": "ui.material", "value": "neural-console"}}}),
        json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "config_rollback", "arguments": {"target_revision": 1}}}),
        json!({"jsonrpc": "2.0", "id": 10, "method": "resources/read", "params": {"uri": "nexus://config/redacted"}}),
    ];

    let mut stdin_bytes = String::new();
    for r in &requests {
        stdin_bytes.push_str(&r.to_string());
        stdin_bytes.push('\n');
    }
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_bytes.as_bytes())
        .await
        .unwrap();

    let output = tokio::time::timeout(Duration::from_secs(10), child.wait_with_output())
        .await
        .expect("mcp-server must finish cleanly on stdin EOF")
        .unwrap();
    server_task.abort();

    assert!(
        output.status.success(),
        "mcp-server failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    let responses: BTreeMap<u64, Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| Some((v.get("id")?.as_u64()?, v)))
        .collect();

    // 0. M4-B3 + M4-F6 + v0.2.1: initialize serverInfo version matches CARGO_PKG_VERSION (0.2.1) & resources capability declared
    let server_name = responses[&1]["result"]["serverInfo"]["name"]
        .as_str()
        .expect("serverInfo.name");
    let server_version = responses[&1]["result"]["serverInfo"]["version"]
        .as_str()
        .expect("serverInfo.version");
    assert_eq!(server_name, "nexus-mcp-server");
    assert_eq!(server_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(server_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        responses[&1]["result"]["capabilities"]["resources"]["listChanged"],
        false
    );

    // 1. tools/list must expose 65 tools including all Phase 4 + Feedback additions
    let tools = responses[&2]["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(
        tools.len(),
        65,
        "expected 65 MCP tools (63 baseline + 2 feedback tools), got {}",
        tools.len()
    );
    let tool_names: BTreeSet<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for required in [
        "config_catalog",
        "config_explain",
        "config_history",
        "config_rollback",
        "preset_list",
        "preset_apply",
        "daemon_restart_status",
        "appearance_get",
        "appearance_set",
        "wallpaper_get",
        "wallpaper_set",
        "subagent_governance_get",
        "subagent_governance_set",
        "subagent_tree_list",
        "subagent_tree_kill",
        "git_defaults_get",
        "git_defaults_set",
        "project_workspace_config_get",
        "git_status",
        "git_worktree_create",
        "git_worktree_merge",
        "git_branch_prune",
        "scheduled_task_list_ex",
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
        "usage_leaderboard_get",
        "feedback_collect_diagnostics",
        "feedback_submit_issue",
    ] {
        assert!(
            tool_names.contains(required),
            "missing required Phase 4 MCP tool: {required}"
        );
    }

    // 2. config_catalog returns apply_mode + fields
    assert_eq!(responses[&3]["result"]["isError"], false);
    let catalog = parse_tool_json(&responses[&3]);
    assert_eq!(catalog["apply_mode"], "hot_reload");
    assert_eq!(catalog["restart_required"], false);
    assert!(catalog["fields"].as_array().is_some_and(|a| !a.is_empty()));

    // 3. preset_apply returns apply_mode = hot_reload + subagent_governance
    assert_eq!(responses[&4]["result"]["isError"], false);
    let preset_res = parse_tool_json(&responses[&4]);
    assert_eq!(preset_res["preset_id"], "geek_max");
    assert_eq!(preset_res["apply_mode"], "hot_reload");
    assert_eq!(preset_res["restart_required"], false);
    assert_eq!(preset_res["subagent_governance"]["max_depth"], 5);

    // 4. wallpaper_set returns apply_mode = hot_reload
    assert_eq!(responses[&5]["result"]["isError"], false);
    let wp_res = parse_tool_json(&responses[&5]);
    assert_eq!(wp_res["scene"], "workspace");
    assert_eq!(wp_res["apply_mode"], "hot_reload");
    assert_eq!(wp_res["restart_required"], false);

    // 5. config_set on restart_required key returns apply_mode = restart_required & restart_required = true
    assert_eq!(responses[&6]["result"]["isError"], false);
    let restart_set = parse_tool_json(&responses[&6]);
    assert_eq!(restart_set["apply_mode"], "restart_required");
    assert_eq!(restart_set["restart_required"], true);
    assert_eq!(
        restart_set["restart_required_keys"],
        json!(["telemetry.otlp_endpoint"])
    );

    // 6. daemon_restart_status reports pending key & boot ID
    assert_eq!(responses[&7]["result"]["isError"], false);
    let restart_status = parse_tool_json(&responses[&7]);
    assert_eq!(restart_status["restart_required"], true);
    assert_eq!(restart_status["apply_mode"], "restart_required");
    assert_eq!(
        restart_status["pending_keys"],
        json!(["telemetry.otlp_endpoint"])
    );
    assert_eq!(restart_status["daemon_boot_id"], "nexusd_phase4_mcp_test");

    // 7. config_set on hot_reload key returns apply_mode = hot_reload & restart_required = false
    assert_eq!(responses[&8]["result"]["isError"], false);
    let hot_set = parse_tool_json(&responses[&8]);
    assert_eq!(hot_set["apply_mode"], "hot_reload");
    assert_eq!(hot_set["restart_required"], false);

    // 8. M4-F6: config_rollback dynamically reflects daemon restart status instead of hardcoding hot_reload
    assert_eq!(responses[&9]["result"]["isError"], false);
    let rollback_res = parse_tool_json(&responses[&9]);
    assert_eq!(rollback_res["apply_mode"], "restart_required");
    assert_eq!(rollback_res["restart_required"], true);
    assert_eq!(
        rollback_res["restart_required_keys"],
        json!(["telemetry.otlp_endpoint"])
    );

    // 9. M4-F6: resources/read nexus://config/redacted returns full catalog tree (not just ui.theme)
    // Per MCP ReadResourceResult spec, success returns `contents` without a JSON-RPC `error`.
    assert!(responses[&10]["error"].is_null());
    assert!(responses[&10]["result"]["contents"].is_array());
    let redacted_text = responses[&10]["result"]["contents"][0]["text"]
        .as_str()
        .expect("redacted resource text");
    let redacted_tree: Value = serde_json::from_str(redacted_text).unwrap();
    assert_eq!(redacted_tree["config"]["ui"]["material"], "neural-console");
    assert_eq!(
        redacted_tree["config"]["telemetry"]["otlp_endpoint"],
        "http://127.0.0.1:4318"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m4_b2_default_external_mcp_blocks_privileged_writes_and_privileged_flag_allows_them() {
    let app_support = tempfile::Builder::new()
        .prefix("nx-m4b2-")
        .tempdir_in("/tmp")
        .unwrap();
    let run_dir = app_support.path().join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let agent_sock = run_dir.join("nexusd-agent.sock");
    let ui_sock = run_dir.join("nexusd-ui.sock");

    let agent_server = spawn_mock_nexusd_uds(&agent_sock).await;
    let ui_server = spawn_mock_nexusd_uds(&ui_sock).await;

    // 1. Default `nexus mcp-server --stdio` (NO --privileged-ui-socket, NO --socket):
    //    connects to nexusd-agent.sock with ClientKind::ExternalMcp.
    let mut default_child = tokio::process::Command::new(env!("CARGO_BIN_EXE_nexus"))
        .env("NEXUS_APP_SUPPORT_DIR", app_support.path())
        .env_remove("NEXUS_UI_SOCKET")
        .env_remove("NEXUS_AGENT_SOCKET")
        .args(["--no-auto-spawn", "mcp-server", "--stdio"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let default_reqs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "external-host", "version": "1.0"}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "config_catalog", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "preset_list", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "daemon_restart_status", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "config_rollback", "arguments": {"target_revision": 1}}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "git_worktree_merge", "arguments": {"repo_path": "/tmp", "source_branch": "feat/a", "target_branch": "main"}}}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "preset_apply", "arguments": {"preset_id": "geek_max"}}}),
    ];
    let mut stdin_bytes = String::new();
    for r in &default_reqs {
        stdin_bytes.push_str(&r.to_string());
        stdin_bytes.push('\n');
    }
    default_child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_bytes.as_bytes())
        .await
        .unwrap();

    let default_out = tokio::time::timeout(Duration::from_secs(10), default_child.wait_with_output())
        .await
        .expect("default mcp-server must exit cleanly")
        .unwrap();
    assert!(default_out.status.success());

    let default_resps: BTreeMap<u64, Value> = String::from_utf8_lossy(&default_out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| Some((v.get("id")?.as_u64()?, v)))
        .collect();

    assert_eq!(
        default_resps[&1]["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(default_resps[&1]["result"]["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    // Read-only tools succeed
    for ok_id in [2u64, 3, 4] {
        assert_eq!(
            default_resps[&ok_id]["result"]["isError"], false,
            "read-only MCP tool id={ok_id} must succeed in default ExternalMcp mode: {:?}",
            default_resps[&ok_id]
        );
    }
    // Privileged write tools MUST fail with ERR_ORIGIN_FORBIDDEN
    for denied_id in [5u64, 6, 7] {
        assert_eq!(
            default_resps[&denied_id]["result"]["isError"], true,
            "privileged MCP write id={denied_id} must be blocked in default ExternalMcp mode"
        );
        let body = parse_tool_json(&default_resps[&denied_id]);
        assert_eq!(
            body["code"], "ERR_ORIGIN_FORBIDDEN",
            "expected ERR_ORIGIN_FORBIDDEN for id={denied_id}, got {body}"
        );
    }

    // 2. Explicit `--privileged-ui-socket`: connects to nexusd-ui.sock with CliHeadless and allows writes!
    let mut priv_child = tokio::process::Command::new(env!("CARGO_BIN_EXE_nexus"))
        .env("NEXUS_APP_SUPPORT_DIR", app_support.path())
        .env_remove("NEXUS_UI_SOCKET")
        .env_remove("NEXUS_AGENT_SOCKET")
        .args([
            "--no-auto-spawn",
            "mcp-server",
            "--stdio",
            "--privileged-ui-socket",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let priv_reqs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "local-privileged", "version": "1.0"}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "preset_apply", "arguments": {"preset_id": "eco_battery"}}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "wallpaper_set", "arguments": {"scene": "workspace", "mode": "none", "animate": false}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "config_set", "arguments": {"key": "ui.material", "value": "neural-console"}}}),
    ];
    let mut priv_stdin = String::new();
    for r in &priv_reqs {
        priv_stdin.push_str(&r.to_string());
        priv_stdin.push('\n');
    }
    priv_child
        .stdin
        .take()
        .unwrap()
        .write_all(priv_stdin.as_bytes())
        .await
        .unwrap();

    let priv_out = tokio::time::timeout(Duration::from_secs(10), priv_child.wait_with_output())
        .await
        .expect("privileged mcp-server must exit cleanly")
        .unwrap();
    agent_server.abort();
    ui_server.abort();
    assert!(priv_out.status.success());

    let priv_resps: BTreeMap<u64, Value> = String::from_utf8_lossy(&priv_out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| Some((v.get("id")?.as_u64()?, v)))
        .collect();
    for ok_id in [2u64, 3, 4] {
        assert_eq!(
            priv_resps[&ok_id]["result"]["isError"], false,
            "privileged MCP write id={ok_id} must succeed with --privileged-ui-socket: {:?}",
            priv_resps[&ok_id]
        );
    }
}

#[test]
fn m3_f4_tui_inline_status_slash_command_works_and_autocompletes() {
    let mut state = TuiState::new();
    state.connection = ConnectionStatus::Connected {
        mode: "uds".into(),
        daemon_boot_id: "nexusd_status_test".into(),
        daemon_version: env!("CARGO_PKG_VERSION").into(),
        catchup_events: 0,
    };

    // Autocomplete exposes /status
    state.input = "/sta".into();
    state.input_cursor = state.input.len();
    let popup = state
        .current_autocomplete()
        .expect("autocomplete must appear for /sta");
    assert!(
        popup.items.iter().any(|item| item.replacement == "/status"),
        "expected /status in slash autocomplete"
    );

    // Dispatching /status must be handled inline and populate a toast with connection, model, mode, disclosure
    let action = try_handle_local_slash_command(&mut state, "/status");
    assert!(
        action.is_some(),
        "/status must be recognized by try_handle_local_slash_command"
    );
    let toast = state.toast.expect("/status must emit a status toast");
    assert!(
        toast.message.contains("nexusd_status_test")
            && toast.message.contains(&state.model_slot)
            && toast.message.contains("ask"),
        "unexpected /status summary: {}",
        toast.message
    );
}

//! `nexus-desktop` (`apps/desktop/src-tauri`): Native macOS Tauri v2 shell.

pub mod commands;
pub mod e2e_probe;
pub mod touch_id;
pub mod uds_client;

use bytes::Bytes;
use commands::DesktopShellState;
use e2e_probe::E2eProbeGate;
use nexus_types::APP_NAMESPACE;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, ShortcutState};
use tokio::sync::broadcast;
use touch_id::L2SecurityBridge;
use uds_client::{ConnectionStateEvent, TransportMode, UdsMultiplexClient};

/// Opt-in global shortcuts registered ONLY when the user explicitly enables
/// macOS global shortcuts in Settings (strictly OFF by default on cold launch
/// to avoid triggering `kTCCServiceListenEvent` / Input Monitoring prompts).
pub const OPT_IN_GLOBAL_SHORTCUTS: &[&str] = &[
    "CommandOrControl+Shift+N",
    "CommandOrControl+Shift+A",
];

const DESKTOP_PREFS_FILENAME: &str = "desktop-prefs.json";
const GLOBAL_SHORTCUT_PREF_KEY: &str = "global_shortcut_enabled";

pub struct GlobalShortcutState {
    enabled: AtomicBool,
    prefs_path: PathBuf,
}

impl GlobalShortcutState {
    pub fn from_prefs_path(prefs_path: PathBuf) -> Self {
        let enabled = load_global_shortcut_enabled(&prefs_path);
        Self {
            enabled: AtomicBool::new(enabled),
            prefs_path,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    pub fn persist_enabled(&self, enabled: bool) -> Result<(), String> {
        save_global_shortcut_enabled(&self.prefs_path, enabled)?;
        self.enabled.store(enabled, Ordering::SeqCst);
        Ok(())
    }
}

fn default_desktop_prefs_path() -> PathBuf {
    let base = std::env::var_os("NEXUS_APP_SUPPORT_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join("Library/Application Support")
                .join(APP_NAMESPACE)
        });
    base.join(DESKTOP_PREFS_FILENAME)
}

pub fn load_global_shortcut_enabled(prefs_path: &Path) -> bool {
    let raw = match std::fs::read_to_string(prefs_path) {
        Ok(content) => content,
        Err(_) => return false,
    };
    let parsed: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(val) => val,
        Err(_) => return false,
    };
    parsed
        .get(GLOBAL_SHORTCUT_PREF_KEY)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub fn save_global_shortcut_enabled(prefs_path: &Path, enabled: bool) -> Result<(), String> {
    let mut root = std::fs::read_to_string(prefs_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|val| val.as_object().cloned())
        .unwrap_or_default();
    root.insert(
        GLOBAL_SHORTCUT_PREF_KEY.to_string(),
        serde_json::Value::Bool(enabled),
    );
    if let Some(parent) = prefs_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create prefs directory {}: {err}", parent.display()))?;
    }
    let payload = serde_json::to_string_pretty(&serde_json::Value::Object(root))
        .map_err(|err| format!("failed to serialize desktop prefs: {err}"))?;
    let tmp_path = prefs_path.with_extension("json.tmp");
    std::fs::write(&tmp_path, payload.as_bytes())
        .map_err(|err| format!("failed to write temp prefs {}: {err}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, prefs_path)
        .map_err(|err| format!("failed to persist prefs {}: {err}", prefs_path.display()))?;
    Ok(())
}

pub fn should_register_global_shortcuts_on_boot(persisted_opt_in: bool) -> bool {
    persisted_opt_in
}

fn apply_global_shortcut_registration<R: tauri::Runtime>(
    app: &AppHandle<R>,
    enabled: bool,
) -> Result<(), String> {
    let gs = app.global_shortcut();
    if enabled {
        let mut newly_registered: Vec<&str> = Vec::new();
        for &accelerator in OPT_IN_GLOBAL_SHORTCUTS {
            if gs.is_registered(accelerator) {
                continue;
            }
            if let Err(err) = gs.register(accelerator) {
                for prev in newly_registered {
                    let _ = gs.unregister(prev);
                }
                return Err(format!("failed to register global shortcut {accelerator}: {err}"));
            }
            newly_registered.push(accelerator);
        }
    } else {
        for &accelerator in OPT_IN_GLOBAL_SHORTCUTS {
            if gs.is_registered(accelerator)
                && let Err(err) = gs.unregister(accelerator)
            {
                return Err(format!(
                    "failed to unregister global shortcut {accelerator}: {err}"
                ));
            }
        }
    }
    Ok(())
}

pub mod global_shortcut_commands {
    use super::{GlobalShortcutState, apply_global_shortcut_registration};
    use std::sync::Arc;
    use tauri::{AppHandle, State};

    #[tauri::command]
    pub fn get_global_shortcut_enabled(state: State<'_, Arc<GlobalShortcutState>>) -> bool {
        state.is_enabled()
    }

    #[tauri::command]
    pub fn set_global_shortcut_enabled(
        app: AppHandle,
        state: State<'_, Arc<GlobalShortcutState>>,
        enabled: bool,
    ) -> Result<bool, String> {
        apply_global_shortcut_registration(&app, enabled)?;
        state.persist_enabled(enabled)?;
        Ok(enabled)
    }
}

fn detect_force_loopback() -> bool {
    if std::env::var("NEXUS_DESKTOP_LOOPBACK").as_deref() == Ok("1") {
        return true;
    }
    std::env::args().any(|arg| arg == "--loopback" || arg == "--dev-mock")
}

pub fn run() {
    let force_loopback = detect_force_loopback();
    let e2e_gate = E2eProbeGate::from_env();
    let (shared_wire_tx, _) = broadcast::channel::<Bytes>(4096);

    let uds_client = tauri::async_runtime::block_on(async {
        UdsMultiplexClient::connect_or_loopback(force_loopback, shared_wire_tx.clone())
            .await
            .expect("Failed to initialize UdsMultiplexClient or LoopbackDaemon")
    });

    // Security invariant (Red-Team H4): NEVER permit Touch ID dev fallback in release builds
    // unless an explicit E2E verification session (`NEXUS_E2E_SESSION_TOKEN` + `--loopback`) is active!
    let dev_fallback_ok = cfg!(debug_assertions) || (force_loopback && e2e_gate.is_active());

    let shell_state = Arc::new(DesktopShellState {
        uds: tokio::sync::RwLock::new(uds_client),
        shared_wire_tx,
        wire_stream_task: tokio::sync::Mutex::new(None),
        l2_security: L2SecurityBridge::new(dev_fallback_ok),
        e2e_gate: e2e_gate.clone(),
        dev_controls_permitted: dev_fallback_ok,
    });

    let shortcut_state = Arc::new(GlobalShortcutState::from_prefs_path(
        default_desktop_prefs_path(),
    ));

    tauri::Builder::default()
        .manage(shell_state.clone())
        .manage(shortcut_state.clone())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if let Some(win) = app.get_webview_window("main") {
                        let _ = win.show();
                        let _ = win.set_focus();
                        if shortcut.matches(Modifiers::SUPER | Modifiers::SHIFT, Code::KeyA)
                            || shortcut.matches(Modifiers::CONTROL | Modifiers::SHIFT, Code::KeyA)
                        {
                            let _ = win.emit("nx://shortcut", "jump_approval");
                        } else {
                            let _ = win.emit("nx://shortcut", "focus_composer");
                        }
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let app_handle = app.handle().clone();
            #[cfg(target_os = "macos")]
            {
                use tauri::menu::{Menu, PredefinedMenuItem, Submenu};

                let app_menu = Submenu::with_items(
                    app,
                    "Nexus",
                    true,
                    &[
                        &PredefinedMenuItem::about(app, None, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::services(app, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::hide(app, None)?,
                        &PredefinedMenuItem::hide_others(app, None)?,
                        &PredefinedMenuItem::show_all(app, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::quit(app, None)?,
                    ],
                )?;
                let edit_menu = Submenu::with_items(
                    app,
                    "Edit",
                    true,
                    &[
                        &PredefinedMenuItem::undo(app, None)?,
                        &PredefinedMenuItem::redo(app, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::cut(app, None)?,
                        &PredefinedMenuItem::copy(app, None)?,
                        &PredefinedMenuItem::paste(app, None)?,
                        &PredefinedMenuItem::select_all(app, None)?,
                    ],
                )?;
                let window_menu = Submenu::with_items(
                    app,
                    "Window",
                    true,
                    &[
                        &PredefinedMenuItem::minimize(app, None)?,
                        &PredefinedMenuItem::maximize(app, None)?,
                        &PredefinedMenuItem::close_window(app, None)?,
                    ],
                )?;
                app.set_menu(Menu::with_items(app, &[&app_menu, &edit_menu, &window_menu])?)?;
            }
            if let Some(main_win) = app.get_webview_window("main") {
                let enforced_title = shell_state.e2e_gate.enforced_window_title();
                let _ = main_win.set_title(enforced_title);

                #[cfg(target_os = "macos")]
                {
                    use window_vibrancy::{
                        NSVisualEffectMaterial, NSVisualEffectState, apply_vibrancy,
                    };
                    if let Err(err) = apply_vibrancy(
                        &main_win,
                        NSVisualEffectMaterial::Sidebar,
                        Some(NSVisualEffectState::FollowsWindowActiveState),
                        Some(12.0),
                    ) {
                        tracing::warn!("Failed applying NSVisualEffectView vibrancy: {err}");
                    }
                }
            }

            // Spawn background UDS connection lifecycle monitor & auto-reconnector.
            // Note: SemanticEvent forwarding happens over the binary `subscribe_wire_stream`
            // channel exclusively (eliminating double-delivery via `nexus://semantic-event`).
            if !force_loopback {
                let state_for_reconnect = shell_state.clone();
                let app_for_conn = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        let current = state_for_reconnect.uds.read().await.clone();
                        if current.mode() == TransportMode::LoopbackWire {
                            // User explicitly opted into loopback mode; wait before checking again
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                            continue;
                        }
                        if current.mode() == TransportMode::LiveUds {
                            current.wait_disconnected().await;
                        }
                        let reason = current.disconnect_reason().await;
                        let socket_path = current.socket_path().to_path_buf();
                        let _ = app_for_conn.emit(
                            "nexus://connection-state",
                            ConnectionStateEvent {
                                status: "disconnected".to_string(),
                                transport_mode: TransportMode::Offline.as_str().to_string(),
                                socket_path: socket_path.display().to_string(),
                                daemon_boot_id: "offline".to_string(),
                                daemon_version: String::new(),
                                error: reason.clone(),
                                attempt: 0,
                            },
                        );

                        let mut attempt: u32 = 0;
                        let mut backoff_ms: u64 = 500;
                        loop {
                            // If a manual reconnect already swapped in a connected live/loopback client, stop looping
                            let latest = state_for_reconnect.uds.read().await.clone();
                            if !Arc::ptr_eq(&latest, &current)
                                && ((latest.mode() == TransportMode::LiveUds
                                    && !latest.is_disconnected())
                                    || latest.mode() == TransportMode::LoopbackWire)
                            {
                                break;
                            }

                            attempt = attempt.saturating_add(1);
                            let _ = app_for_conn.emit(
                                "nexus://connection-state",
                                ConnectionStateEvent {
                                    status: "reconnecting".to_string(),
                                    transport_mode: TransportMode::Offline.as_str().to_string(),
                                    socket_path: socket_path.display().to_string(),
                                    daemon_boot_id: "offline".to_string(),
                                    daemon_version: String::new(),
                                    error: reason.clone(),
                                    attempt,
                                },
                            );

                            match UdsMultiplexClient::connect_live_or_spawn(
                                &socket_path,
                                state_for_reconnect.shared_wire_tx.clone(),
                            )
                            .await
                            {
                                Ok(next_client) => {
                                    let boot_id = next_client.daemon_boot_id().await;
                                    let daemon_version = next_client.daemon_version().await;
                                    let mode_str = next_client.mode().as_str().to_string();
                                    let sock_str = next_client.socket_path().display().to_string();
                                    *state_for_reconnect.uds.write().await = next_client;
                                    let _ = app_for_conn.emit(
                                        "nexus://connection-state",
                                        ConnectionStateEvent {
                                            status: "connected".to_string(),
                                            transport_mode: mode_str,
                                            socket_path: sock_str,
                                            daemon_boot_id: boot_id,
                                            daemon_version,
                                            error: None,
                                            attempt,
                                        },
                                    );
                                    break;
                                }
                                Err(err) => {
                                    let _ = app_for_conn.emit(
                                        "nexus://connection-state",
                                        ConnectionStateEvent {
                                            status: "disconnected".to_string(),
                                            transport_mode: TransportMode::Offline.as_str().to_string(),
                                            socket_path: socket_path.display().to_string(),
                                            daemon_boot_id: "offline".to_string(),
                                            daemon_version: String::new(),
                                            error: Some(err),
                                            attempt,
                                        },
                                    );
                                    tokio::time::sleep(std::time::Duration::from_millis(
                                        backoff_ms,
                                    ))
                                    .await;
                                    backoff_ms = (backoff_ms * 2).min(15_000);
                                }
                            }
                        }
                    }
                });
            }

            // Spawn purely async external E2E probe socket (zero `blocking_read` / `block_on`)
            let state_for_probe = shell_state.clone();
            shell_state.e2e_gate.spawn_optional_external_probe_socket(move || {
                let st = state_for_probe.clone();
                let handle = app_handle.clone();
                Box::pin(async move {
                    let uds = st.uds.read().await.clone();
                    let boot_id = uds.daemon_boot_id().await;
                    let enforced = st.e2e_gate.enforced_window_title();
                    let live_title = handle
                        .get_webview_window("main")
                        .and_then(|w| {
                            if st.e2e_gate.is_active() {
                                let _ = w.set_title(enforced);
                            }
                            w.title().ok()
                        })
                        .unwrap_or_else(|| enforced.to_string());
                    (
                        uds.mode().as_str().to_string(),
                        uds.socket_path().display().to_string(),
                        boot_id,
                        uds.daemon_stream_seq(),
                        live_title,
                    )
                })
            });

            // MM-P0-5: Global shortcuts are strictly OFF by default on cold launch so macOS
            // never triggers a `kTCCServiceListenEvent` / Input Monitoring popup unless the
            // user explicitly opted in via Settings.
            if should_register_global_shortcuts_on_boot(shortcut_state.is_enabled())
                && let Err(err) = apply_global_shortcut_registration(&app.handle().clone(), true)
            {
                tracing::warn!("Failed to restore opt-in global shortcuts: {err}");
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_shell_bootstrap,
            commands::set_native_window_appearance,
            commands::subscribe_wire_stream,
            commands::reconnect_daemon_socket,
            commands::rpc_list_sessions,
            commands::rpc_create_session,
            commands::pick_workspace_directory,
            commands::rpc_attach_session,
            commands::rpc_get_session_timeline_meta,
            commands::rpc_submit_prompt,
            commands::rpc_apply_diff_hunk_decision,
            commands::spawn_session_pty,
            commands::close_session_pty,
            commands::write_session_pty_stdin,
            commands::rpc_resize_session_pty,
            commands::list_model_capabilities,
            commands::list_available_models,
            commands::set_session_model_options,
            commands::set_output_disclosure,
            commands::upsert_tool_icon,
            commands::list_tool_icons,
            commands::rpc_resolve_tool_icon,
            commands::rpc_read_workspace_file_preview,
            commands::get_prompt_x_ray,
            commands::preview_html_card,
            commands::render_html_card,
            commands::upsert_scheduled_task,
            commands::list_scheduled_tasks,
            commands::delete_scheduled_task,
            commands::run_scheduled_task_now,
            commands::search_public_marketplace,
            commands::install_marketplace_package,
            commands::uninstall_marketplace_package,
            commands::set_session_budget,
            commands::set_session_sse_policy,
            commands::rpc_resolve_approval,
            commands::rpc_get_config,
            commands::rpc_set_config,
            commands::rpc_explain_config,
            commands::rpc_config_history,
            commands::rpc_rollback_config,
            commands::rpc_get_config_catalog,
            commands::rpc_get_daemon_restart_status,
            commands::rpc_list_settings_presets,
            commands::rpc_apply_settings_preset,
            commands::rpc_restart_daemon,
            commands::rpc_seal_secret,
            commands::rpc_list_secret_sidecars,
            commands::rpc_rwi_status,
            commands::rpc_rwi_targets,
            commands::rpc_rwi_route,
            commands::rpc_rwi_emergency_stop,
            commands::rpc_list_mcp_servers,
            commands::rpc_list_plugins,
            commands::list_projects,
            commands::register_project,
            commands::list_sections,
            commands::upsert_section,
            commands::list_session_meta,
            commands::move_session_to_section,
            commands::fork_session,
            commands::rpc_delete_session,
            commands::rpc_archive_session,
            commands::rpc_git_status,
            commands::rpc_git_checkout_branch,
            commands::rpc_git_create_worktree,
            commands::rpc_git_remove_worktree,
            commands::rpc_git_stage_and_commit,
            commands::set_session_permission_mode,
            commands::list_permission_rules,
            commands::upsert_permission_rule,
            commands::delete_permission_rule,
            commands::answer_user_question,
            commands::list_artifacts,
            commands::create_artifact,
            commands::rollback_diff_batch,
            commands::provider_health_status,
            commands::rag_index_paths,
            commands::rag_query,
            commands::rag_status,
            commands::web_search,
            commands::web_fetch,
            commands::toggle_plugin,
            commands::dispatch_subagent,
            commands::rpc_submit_prompt_rich,
            commands::rpc_cancel_turn,
            commands::rpc_steer_turn,
            commands::rpc_queue_prompt,
            commands::rpc_list_queued_prompts,
            commands::rpc_edit_queued_prompt,
            commands::rpc_reorder_queued_prompt,
            commands::rpc_cancel_queued_prompt,
            commands::rpc_promote_queued_to_steer,
            commands::rpc_ask_side_question,
            commands::rpc_upsert_annotation,
            commands::rpc_delete_annotation,
            commands::rpc_list_annotations,
            commands::rpc_get_context_budget,
            commands::rpc_get_session_cost,
            commands::rpc_compact_session,
            commands::rpc_switch_session_model,
            commands::rpc_get_session_plan,
            commands::rpc_approve_plan,
            commands::rpc_reject_plan,
            commands::rpc_set_session_goal,
            commands::rpc_stop_session_goal,
            commands::rpc_undo_last_turn,
            commands::rpc_list_skills,
            commands::rpc_invoke_skill,
            commands::rpc_upsert_external_mcp_server,
            commands::rpc_remove_external_mcp_server,
            commands::rpc_restart_external_mcp_server,
            commands::rpc_mcp_list_resources,
            commands::rpc_mcp_read_resource,
            commands::rpc_mcp_list_prompts,
            commands::rpc_mcp_get_prompt,
            commands::rpc_list_background_tasks,
            commands::rpc_read_background_task,
            commands::rpc_send_background_task_input,
            commands::rpc_kill_background_task,
            commands::rpc_list_sub_agents,
            commands::rpc_message_sub_agent,
            commands::rpc_kill_sub_agent,
            commands::rpc_get_sub_agent_governance,
            commands::rpc_set_sub_agent_governance,
            commands::rpc_list_sub_agent_tree,
            commands::rpc_kill_sub_agent_tree,
            commands::rpc_dispatch_child_sub_agent,
            commands::rpc_init_workspace_project,
            commands::rpc_get_project_workspace_config,
            commands::rpc_list_scheduled_tasks_ex,
            commands::rpc_upsert_scheduled_task_ex,
            commands::rpc_run_scheduled_task_now,
            commands::rpc_git_merge_worktree,
            commands::rpc_git_prune_merged_branches,
            commands::rpc_git_push_branch,
            commands::rpc_pr_list,
            commands::rpc_pr_detail,
            commands::rpc_pr_create,
            commands::rpc_pr_comment,
            commands::rpc_pr_link_session,
            commands::rpc_pr_checkout_worktree,
            commands::rpc_issue_list,
            commands::rpc_issue_create,
            commands::rpc_issue_comment,
            commands::rpc_issue_set_state,
            commands::rpc_issue_open_worktree_session,
            commands::rpc_usage_leaderboard,
            commands::rpc_collect_diagnostics,
            commands::rpc_submit_feedback_issue,
            commands::rpc_search_sessions,
            commands::rpc_rename_session,
            commands::rpc_export_session,
            commands::list_workspace_files,
            commands::write_pty_stdin,
            commands::dev_inject_l1_approval,
            commands::dev_simulate_cli_approval_race,
            commands::authenticate_l2_touch_id,
            commands::list_l2_secret_presence,
            commands::get_l2_policy_state,
            commands::seal_l2_write_only_secret,
            commands::toggle_l2_security_policy,
            commands::send_macos_notification,
            commands::report_ui_telemetry,
            commands::e2e_inspect_whitebox_state,
            global_shortcut_commands::get_global_shortcut_enabled,
            global_shortcut_commands::set_global_shortcut_enabled,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event
                && window.label() == "main"
                && let Some(state) = window.try_state::<Arc<DesktopShellState>>()
            {
                state.abort_wire_stream_task_now();
            }
            #[cfg(target_os = "macos")]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                // Standard macOS ⌘W behavior: hide main window so clicking Dock restores instantly
                // without losing WebView state or becoming a zombie process.
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Nexus macOS Desktop")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event
                && let Some(state) = app_handle.try_state::<Arc<DesktopShellState>>()
            {
                state.abort_wire_stream_task_now();
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } = event
                && !has_visible_windows
            {
                if let Some(win) = app_handle.get_webview_window("main") {
                    let _ = win.unminimize();
                    let _ = win.show();
                    let _ = win.set_focus();
                } else if let Some(win_cfg) = app_handle.config().app.windows.first()
                    && let Ok(recreated) =
                        tauri::WebviewWindowBuilder::from_config(app_handle, win_cfg)
                            .and_then(|builder| builder.build())
                {
                    let _ = recreated.show();
                    let _ = recreated.set_focus();
                }
            }
            let _ = (app_handle, event);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    use tauri_plugin_global_shortcut::Shortcut;

    fn temp_prefs_path(tag: &str) -> PathBuf {
        let unique = format!(
            "nexus-desktop-prefs-{}-{}-{}",
            tag,
            std::process::id(),
            ulid::Ulid::new()
        );
        std::env::temp_dir().join(unique).join(DESKTOP_PREFS_FILENAME)
    }

    #[test]
    fn global_shortcut_defaults_to_off_on_cold_boot() {
        let prefs = temp_prefs_path("default-off");
        assert!(
            !load_global_shortcut_enabled(&prefs),
            "global shortcut must default to OFF when no prefs file exists"
        );
        let state = GlobalShortcutState::from_prefs_path(prefs);
        assert!(!state.is_enabled());
        assert!(
            !should_register_global_shortcuts_on_boot(state.is_enabled()),
            "cold boot must NOT register any global shortcuts by default"
        );
    }

    #[test]
    fn global_shortcut_opt_in_roundtrips_and_preserves_other_keys() {
        let prefs = temp_prefs_path("roundtrip");
        if let Some(parent) = prefs.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&prefs, r#"{"other_key": 42}"#).unwrap();

        let state = GlobalShortcutState::from_prefs_path(prefs.clone());
        assert!(!state.is_enabled());

        state.persist_enabled(true).unwrap();
        assert!(state.is_enabled());
        assert!(load_global_shortcut_enabled(&prefs));
        assert!(should_register_global_shortcuts_on_boot(state.is_enabled()));

        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&prefs).unwrap()).unwrap();
        assert_eq!(raw.get("other_key").and_then(|v| v.as_i64()), Some(42));
        assert_eq!(
            raw.get(GLOBAL_SHORTCUT_PREF_KEY).and_then(|v| v.as_bool()),
            Some(true)
        );

        state.persist_enabled(false).unwrap();
        assert!(!state.is_enabled());
        assert!(!load_global_shortcut_enabled(&prefs));

        let _ = std::fs::remove_dir_all(prefs.parent().unwrap());
    }

    #[test]
    fn global_shortcut_corrupt_prefs_safely_defaults_off() {
        let prefs = temp_prefs_path("corrupt");
        if let Some(parent) = prefs.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&prefs, "{not-valid-json").unwrap();
        assert!(!load_global_shortcut_enabled(&prefs));
        let _ = std::fs::remove_dir_all(prefs.parent().unwrap());
    }

    #[test]
    fn opt_in_global_shortcuts_parse_validly() {
        assert!(!OPT_IN_GLOBAL_SHORTCUTS.is_empty());
        for &accel in OPT_IN_GLOBAL_SHORTCUTS {
            assert!(
                Shortcut::from_str(accel).is_ok(),
                "expected valid shortcut accelerator: {accel}"
            );
        }
    }
}

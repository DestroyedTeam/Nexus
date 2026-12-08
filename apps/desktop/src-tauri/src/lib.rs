//! `nexus-desktop` (`apps/desktop/src-tauri`): Native macOS Tauri v2 shell.

pub mod commands;
pub mod e2e_probe;
pub mod touch_id;
pub mod uds_client;

use bytes::Bytes;
use commands::DesktopShellState;
use e2e_probe::E2eProbeGate;
use std::sync::Arc;
use tauri::{Emitter, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, ShortcutState};
use tokio::sync::broadcast;
use touch_id::L2SecurityBridge;
use uds_client::UdsMultiplexClient;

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
        l2_security: L2SecurityBridge::new(dev_fallback_ok),
        e2e_gate: e2e_gate.clone(),
        dev_controls_permitted: dev_fallback_ok,
    });

    tauri::Builder::default()
        .manage(shell_state.clone())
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
                        if shortcut.matches(Modifiers::SUPER | Modifiers::SHIFT, Code::KeyA) {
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

            let app_for_events = app.handle().clone();
            uds_client::spawn_semantic_event_forwarder(
                shell_state.shared_wire_tx.subscribe(),
                move |event| {
                    let _ = app_for_events.emit("nexus://semantic-event", &event);
                },
            );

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

            let gs = app.global_shortcut();
            let _ = gs.register("CommandOrControl+Shift+Space");
            let _ = gs.register("CommandOrControl+Shift+A");

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_shell_bootstrap,
            commands::set_native_window_appearance,
            commands::subscribe_wire_stream,
            commands::reconnect_daemon_socket,
            commands::rpc_list_sessions,
            commands::rpc_create_session,
            commands::rpc_attach_session,
            commands::rpc_get_session_timeline_meta,
            commands::rpc_submit_prompt,
            commands::rpc_apply_diff_hunk_decision,
            commands::spawn_session_pty,
            commands::close_session_pty,
            commands::write_session_pty_stdin,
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running Nexus macOS Desktop");
}

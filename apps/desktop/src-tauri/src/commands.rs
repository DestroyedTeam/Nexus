//! Tauri IPC commands bridging the React 19 thin view to `UdsMultiplexClient`,
//! `L2SecurityBridge` (Touch ID), native notifications, and `E2eProbeGate`.

use crate::e2e_probe::{E2eProbeGate, UiTelemetryReport, WhiteboxInspectionSnapshot};
use crate::touch_id::{
    BiometricCapabilityInfo, L2SecurityBridge, L2SecurityPolicyState, SecretPresenceRecord,
    TouchIdUnlockReceipt,
};
use crate::uds_client::{TransportMode, UdsMultiplexClient};
use bytes::Bytes;
use nexus_protocol::{
    AttachCursor, ClientRequest, FrameTag, SemanticEvent, SemanticEventPayload, ServerResponse,
    WireFrame,
};
use nexus_types::{
    AnnotationId, ApprovalDecision, ApprovalId, ApprovalRequest, ArtifactKind, CommandId,
    ConfigPatchOp, DiffBatchId, ExternalMcpServerConfig, PROTOCOL_VERSION, PermissionMode,
    PermissionRuleId, PlanId, ProjectId, ProjectInitKind, PromptAttachment, QuestionId,
    QueuedPromptId, RewindScope, SectionId, SessionId, SubAgentGovernanceConfig, SubAgentRequest,
    SubAgentRunId, ToolPermissionRule, UserQuestionAnswer,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager, State, Theme, WebviewWindow};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{Mutex, RwLock, broadcast};
use zeroize::Zeroizing;

pub struct DesktopShellState {
    pub uds: RwLock<Arc<UdsMultiplexClient>>,
    pub shared_wire_tx: broadcast::Sender<Bytes>,
    pub wire_stream_task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    pub l2_security: L2SecurityBridge,
    pub e2e_gate: E2eProbeGate,
    pub dev_controls_permitted: bool,
}

impl DesktopShellState {
    /// Aborts any active wire-stream forwarding task (e.g. before resubscribing or on window destroy/exit).
    pub fn abort_wire_stream_task_now(&self) {
        if let Ok(mut guard) = self.wire_stream_task.try_lock()
            && let Some(prev) = guard.take()
        {
            prev.abort();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellBootstrapInfo {
    pub protocol_version: u32,
    pub transport_mode: String,
    pub socket_path: String,
    pub daemon_boot_id: String,
    pub e2e_mode_active: bool,
    pub window_title: String,
    pub biometrics: BiometricCapabilityInfo,
}

#[tauri::command]
pub async fn get_shell_bootstrap(
    app: AppHandle,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ShellBootstrapInfo, String> {
    let uds = state.uds.read().await.clone();
    let enforced = state.e2e_gate.enforced_window_title();

    let live_title = if let Some(win) = app.get_webview_window("main") {
        if state.e2e_gate.is_active() {
            let _ = win.set_title(enforced);
        }
        win.title().unwrap_or_else(|_| enforced.to_string())
    } else {
        enforced.to_string()
    };

    Ok(ShellBootstrapInfo {
        protocol_version: PROTOCOL_VERSION,
        transport_mode: uds.mode().as_str().to_string(),
        socket_path: uds.socket_path().display().to_string(),
        daemon_boot_id: uds.daemon_boot_id().await,
        e2e_mode_active: state.e2e_gate.is_active(),
        window_title: live_title,
        biometrics: state.l2_security.probe_capability(),
    })
}

/// Subscribes a Tauri v2 Raw Binary Channel (`Channel<InvokeResponseBody>`) to the persistent
/// `shared_wire_tx` stream so hot daemon reconnects never orphan active UI channels, and
/// `RecvError::Lagged` bursts continue seamlessly without dropping the subscription.
#[tauri::command]
pub async fn subscribe_wire_stream(
    state: State<'_, Arc<DesktopShellState>>,
    on_frame: Channel<InvokeResponseBody>,
) -> Result<(), String> {
    let mut rx = state.shared_wire_tx.subscribe();
    let uds = state.uds.read().await.clone();

    let mut task_guard = state.wire_stream_task.lock().await;
    if let Some(prev) = task_guard.take() {
        prev.abort();
    }

    let handle = tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(raw_frame_bytes) => {
                    if on_frame
                        .send(InvokeResponseBody::Raw(raw_frame_bytes.to_vec()))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!("UI raw channel lagged by {skipped} frames; emitting StreamLagged");
                    let lagged_ev = SemanticEvent {
                        session_id: SessionId(String::new()),
                        ledger_seq: 0,
                        state_rev: 0,
                        payload: SemanticEventPayload::StreamLagged { skipped },
                    };
                    if let Ok(payload) = serde_json::to_vec(&lagged_ev) {
                        let frame = WireFrame {
                            tag: FrameTag::SemanticEvent,
                            channel_id: 0,
                            payload: Bytes::from(payload),
                        };
                        if let Ok(encoded) = frame.encode()
                            && on_frame
                                .send(InvokeResponseBody::Raw(encoded.to_vec()))
                                .is_err()
                        {
                            break;
                        }
                    }
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    *task_guard = Some(handle);
    drop(task_guard);

    uds.replay_loopback_pty_banner();
    Ok(())
}

#[tauri::command]
pub async fn reconnect_daemon_socket(
    force_loopback: bool,
    app: AppHandle,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ShellBootstrapInfo, String> {
    let next_client =
        UdsMultiplexClient::connect_or_loopback(force_loopback, state.shared_wire_tx.clone())
            .await?;
    let boot_id = next_client.daemon_boot_id().await;
    let mode = next_client.mode().as_str().to_string();
    let sock = next_client.socket_path().display().to_string();
    next_client.replay_loopback_pty_banner();
    *state.uds.write().await = next_client;

    let enforced = state.e2e_gate.enforced_window_title();
    let live_title = app
        .get_webview_window("main")
        .and_then(|w| {
            if state.e2e_gate.is_active() {
                let _ = w.set_title(enforced);
            }
            w.title().ok()
        })
        .unwrap_or_else(|| enforced.to_string());

    Ok(ShellBootstrapInfo {
        protocol_version: PROTOCOL_VERSION,
        transport_mode: mode,
        socket_path: sock,
        daemon_boot_id: boot_id,
        e2e_mode_active: state.e2e_gate.is_active(),
        window_title: live_title,
        biometrics: state.l2_security.probe_capability(),
    })
}

#[tauri::command]
pub async fn rpc_list_sessions(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListSessions).await
}

pub(crate) fn apply_fallback_session_branch(
    response: ServerResponse,
    branch: Option<String>,
) -> ServerResponse {
    let normalized_branch = branch
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match response {
        ServerResponse::SessionCreated { mut summary } => {
            if summary.branch.is_none()
                && let Some(branch_name) = normalized_branch
            {
                summary.branch = Some(branch_name);
            }
            ServerResponse::SessionCreated { summary }
        }
        other => other,
    }
}

#[tauri::command]
pub async fn rpc_create_session(
    project_id: String,
    title: String,
    workspace_root: Option<String>,
    branch: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    let normalized_branch = branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let response = uds
        .send_rpc(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId(project_id),
            title,
            workspace_root: workspace_root
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from),
            permission_mode: None,
        })
        .await?;
    if let ServerResponse::SessionCreated { ref summary } = response
        && let Some(ref branch_name) = normalized_branch
        && let Err(err) = uds
            .send_rpc(ClientRequest::SetSessionBranch {
                command_id: CommandId::new(),
                session_id: summary.session_id.clone(),
                branch: branch_name.clone(),
            })
            .await
    {
        tracing::warn!(
            "Failed to persist session branch '{}' for {}: {err}",
            branch_name,
            summary.session_id
        );
    }
    Ok(apply_fallback_session_branch(response, normalized_branch))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn build_macos_folder_picker_script(prompt: Option<&str>) -> String {
    let prompt_text = prompt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Select workspace folder");
    let sanitized: String = prompt_text
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    let escaped = sanitized.replace('\\', "\\\\").replace('"', "\\\"");
    format!("POSIX path of (choose folder with prompt \"{escaped}\")")
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn normalize_picked_directory_output(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() > 1 {
        Some(trimmed.trim_end_matches('/').to_string())
    } else {
        Some(trimmed.to_string())
    }
}

#[tauri::command]
pub async fn pick_workspace_directory(prompt: Option<String>) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let script = build_macos_folder_picker_script(prompt.as_deref());
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new("osascript")
                .arg("-e")
                .arg(&script)
                .output()
        })
        .await
        .map_err(|err| format!("directory picker task join failed: {err}"))?
        .map_err(|err| format!("failed to launch macOS folder picker: {err}"))?;

        if output.status.success() {
            let raw = String::from_utf8_lossy(&output.stdout);
            Ok(normalize_picked_directory_output(&raw))
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("-128") || stderr.to_ascii_lowercase().contains("user canceled") {
                Ok(None)
            } else {
                Err(format!("folder picker failed: {}", stderr.trim()))
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = prompt;
        Ok(None)
    }
}

#[tauri::command]
pub async fn rpc_attach_session(
    session_id: String,
    last_ledger_seq: u64,
    last_stream_seq: u64,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::AttachSession {
        session_id: SessionId(session_id),
        cursor: AttachCursor {
            last_ledger_seq,
            last_stream_seq,
        },
    })
    .await
}

#[tauri::command]
pub async fn rpc_get_session_timeline_meta(
    session_id: String,
    after_ledger_seq: Option<u64>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetSessionTimelineMeta {
        session_id: SessionId(session_id),
        after_ledger_seq: after_ledger_seq.unwrap_or(0),
    })
    .await
}

#[tauri::command]
pub async fn rpc_submit_prompt(
    session_id: String,
    expected_state_rev: u64,
    prompt: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SubmitPrompt {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        expected_state_rev,
        prompt,
    })
    .await
}

#[tauri::command]
pub async fn rpc_apply_diff_hunk_decision(
    state: State<'_, Arc<DesktopShellState>>,
    decision: nexus_types::ApplyDiffHunkDecision,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ApplyDiffHunkDecision { decision }).await
}

#[tauri::command]
pub async fn spawn_session_pty(
    state: State<'_, Arc<DesktopShellState>>, session_id: String,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SpawnSessionPty { session_id: SessionId(session_id) }).await
}

#[tauri::command]
pub async fn close_session_pty(
    state: State<'_, Arc<DesktopShellState>>, session_id: String, pty_id: u64,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::CloseSessionPty { session_id: SessionId(session_id), pty_id }).await
}

#[tauri::command]
pub async fn write_session_pty_stdin(
    state: State<'_, Arc<DesktopShellState>>,
    session_id: String,
    pty_id: u64,
    data: String,
) -> Result<(), String> {
    let uds = state.uds.read().await.clone();
    match uds
        .send_rpc(ClientRequest::WriteSessionPtyStdin {
            session_id: SessionId(session_id),
            pty_id,
            data,
        })
        .await?
    {
        ServerResponse::Error { code, message } => Err(format!("{code}: {message}")),
        _ => Ok(()),
    }
}

#[tauri::command]
pub async fn rpc_resize_session_pty(
    state: State<'_, Arc<DesktopShellState>>,
    session_id: String,
    pty_id: u64,
    rows: u16,
    cols: u16,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ResizeSessionPty {
        session_id: SessionId(session_id),
        pty_id,
        rows,
        cols,
    })
    .await
}

#[tauri::command]
pub async fn list_model_capabilities(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListModelCapabilities).await
}

#[tauri::command]
pub async fn list_available_models(
    state: State<'_, Arc<DesktopShellState>>, force_refresh: Option<bool>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListAvailableModels { force_refresh: force_refresh.unwrap_or(false) }).await
}

#[tauri::command]
pub async fn set_session_model_options(
    state: State<'_, Arc<DesktopShellState>>, session_id: String, options: nexus_types::ModelRuntimeOptions,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SetSessionModelOptions { session_id: SessionId(session_id), options }).await
}

#[tauri::command]
pub async fn set_output_disclosure(
    state: State<'_, Arc<DesktopShellState>>, level: nexus_types::OutputDisclosureLevel,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SetOutputDisclosure { level }).await
}

#[tauri::command]
pub async fn upsert_tool_icon(
    state: State<'_, Arc<DesktopShellState>>, tool_name: String, icon: nexus_types::ToolIconSpec,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UpsertToolIcon { tool_name, icon }).await
}

#[tauri::command]
pub async fn list_tool_icons(state: State<'_, Arc<DesktopShellState>>) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListToolIcons).await
}

#[tauri::command]
pub async fn rpc_resolve_tool_icon(
    tool_name: String,
    arguments_preview: Option<String>,
    output_preview: Option<String>,
    workspace_root: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ResolveToolIcon {
        tool_name,
        arguments_preview,
        output_preview,
        workspace_root: workspace_root
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
    })
    .await
}

#[tauri::command]
pub async fn rpc_read_workspace_file_preview(
    workspace_root: String,
    rel_path: String,
    max_bytes: Option<usize>,
    around_line: Option<usize>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let _ = around_line;
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ReadWorkspaceFilePreview {
        workspace_root: PathBuf::from(workspace_root),
        rel_path,
        max_bytes,
    })
    .await
}

#[tauri::command]
pub async fn get_prompt_x_ray(
    state: State<'_, Arc<DesktopShellState>>, session_id: String,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetPromptXRay { session_id: SessionId(session_id) }).await
}

#[tauri::command]
pub async fn preview_html_card(
    state: State<'_, Arc<DesktopShellState>>, card: nexus_types::HtmlCardSpec,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PreviewHtmlCard { card }).await
}

#[tauri::command]
pub async fn render_html_card(
    state: State<'_, Arc<DesktopShellState>>, session_id: String, card: nexus_types::HtmlCardSpec,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RenderHtmlCard { session_id: SessionId(session_id), card }).await
}

#[tauri::command]
pub async fn upsert_scheduled_task(
    state: State<'_, Arc<DesktopShellState>>, task: nexus_types::ScheduledTaskRecord,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UpsertScheduledTask { task }).await
}

#[tauri::command]
pub async fn list_scheduled_tasks(state: State<'_, Arc<DesktopShellState>>) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListScheduledTasks).await
}

#[tauri::command]
pub async fn delete_scheduled_task(
    state: State<'_, Arc<DesktopShellState>>, task_id: String,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::DeleteScheduledTask { task_id }).await
}

#[tauri::command]
pub async fn run_scheduled_task_now(
    state: State<'_, Arc<DesktopShellState>>, task_id: String,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RunScheduledTaskNow { task_id }).await
}

#[tauri::command]
pub async fn search_public_marketplace(
    state: State<'_, Arc<DesktopShellState>>, query: nexus_types::MarketplaceSearchQuery,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SearchPublicMarketplace { query }).await
}

#[tauri::command]
pub async fn install_marketplace_package(
    state: State<'_, Arc<DesktopShellState>>, package_id: String, local_source_path: Option<PathBuf>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::InstallMarketplacePackage { package_id, local_source_path }).await
}

#[tauri::command]
pub async fn uninstall_marketplace_package(
    state: State<'_, Arc<DesktopShellState>>, package_id: String,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UninstallMarketplacePackage { package_id }).await
}

#[tauri::command]
pub async fn set_session_budget(
    state: State<'_, Arc<DesktopShellState>>, session_id: String, budget: nexus_types::SessionBudget,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SetSessionBudget { session_id: SessionId(session_id), budget }).await
}

#[tauri::command]
pub async fn set_session_sse_policy(
    state: State<'_, Arc<DesktopShellState>>, session_id: String, policy: nexus_types::SseStallPolicy,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SetSessionSsePolicy { session_id: SessionId(session_id), policy }).await
}

#[tauri::command]
pub async fn rpc_resolve_approval(
    session_id: String,
    approval_id: String,
    expected_state_rev: u64,
    decision: ApprovalDecision,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ResolveApproval {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        approval_id: ApprovalId(approval_id),
        expected_state_rev,
        decision,
    })
    .await
}

#[tauri::command]
pub async fn write_pty_stdin(
    pane_channel_id: u32,
    data: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<(), String> {
    let uds = state.uds.read().await.clone();
    uds.send_pty_stdin(pane_channel_id, data.as_bytes())
}

#[tauri::command]
pub async fn dev_inject_l1_approval(
    session_id: String,
    title: String,
    summary: String,
    diff_preview: Option<String>,
    app: AppHandle,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ApprovalRequest, String> {
    if !state.dev_controls_permitted
        && state.uds.read().await.mode() != crate::uds_client::TransportMode::LoopbackWire
    {
        return Err("ERR_DEV_CONTROLS_DISABLED: loopback simulation disabled in live release".to_string());
    }
    let uds = state.uds.read().await.clone();
    let req = uds
        .inject_loopback_approval(&SessionId(session_id), title.clone(), summary.clone(), diff_preview)
        .await?;
    let _ = app
        .notification()
        .builder()
        .title(format!("Nexus L1 Approval Required · {}", title))
        .body(summary)
        .show();
    Ok(req)
}

#[tauri::command]
pub async fn dev_simulate_cli_approval_race(
    session_id: String,
    approval_id: String,
    expected_state_rev: u64,
    decision: ApprovalDecision,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    if !state.dev_controls_permitted
        && state.uds.read().await.mode() != crate::uds_client::TransportMode::LoopbackWire
    {
        return Err("ERR_DEV_CONTROLS_DISABLED: CLI simulation disabled in live release".to_string());
    }
    let uds = state.uds.read().await.clone();
    uds.simulate_peer_cli_resolve(
        SessionId(session_id),
        ApprovalId(approval_id),
        expected_state_rev,
        decision,
    )
    .await
}

#[tauri::command]
pub async fn authenticate_l2_touch_id(
    reason: String,
    prefer_dev_fallback: bool,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<TouchIdUnlockReceipt, String> {
    state
        .l2_security
        .authenticate(&reason, prefer_dev_fallback)
        .await
}

#[tauri::command]
pub async fn set_native_window_appearance(
    window: WebviewWindow,
    mode: String,
) -> Result<String, String> {
    let normalized = match mode.trim().to_ascii_lowercase().as_str() {
        "auto" | "system" => {
            window.set_theme(None).map_err(|e| e.to_string())?;
            "auto"
        }
        "dark" => {
            window
                .set_theme(Some(Theme::Dark))
                .map_err(|e| e.to_string())?;
            "dark"
        }
        "light" => {
            window
                .set_theme(Some(Theme::Light))
                .map_err(|e| e.to_string())?;
            "light"
        }
        other => {
            return Err(format!(
                "ERR_INVALID_APPEARANCE_MODE: expected auto | system | dark | light, got '{other}'"
            ));
        }
    };
    Ok(normalized.to_string())
}

#[tauri::command]
pub async fn rpc_get_config(
    key: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetConfig { key }).await
}

#[tauri::command]
pub async fn rpc_set_config(
    key: String,
    value: serde_json::Value,
    expected_revision: Option<u64>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    let path: Vec<String> = key
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    if path.is_empty() {
        return Err("ERR_INVALID_CONFIG_KEY: key must not be empty".to_string());
    }

    let mut rev = expected_revision.unwrap_or(0);
    if rev == 0
        && let Ok(ServerResponse::ConfigValue {
            current_revision, ..
        }) = uds.send_rpc(ClientRequest::GetConfig { key: key.clone() }).await
    {
        rev = current_revision;
    }

    let ops = vec![ConfigPatchOp::Set { path, value }];
    let first = uds
        .send_rpc(ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: rev,
            ops: ops.clone(),
        })
        .await?;

    // Retry once transparently if another surface (e.g. CLI) bumped config revision concurrently
    if let ServerResponse::Error { ref code, .. } = first
        && (code.contains("CONFLICT") || code.contains("REVISION"))
        && let Ok(ServerResponse::ConfigValue {
            current_revision, ..
        }) = uds.send_rpc(ClientRequest::GetConfig { key }).await
    {
        return uds
            .send_rpc(ClientRequest::ProposeConfigPatch {
                command_id: CommandId::new(),
                expected_revision: current_revision,
                ops,
            })
            .await;
    }

    Ok(first)
}

#[tauri::command]
pub async fn rpc_explain_config(
    key: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ExplainConfig { key }).await
}

#[tauri::command]
pub async fn rpc_config_history(
    limit: Option<usize>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ConfigHistory {
        limit: limit.unwrap_or(20).clamp(1, 100),
    })
    .await
}

#[tauri::command]
pub async fn rpc_rollback_config(
    target_revision: u64,
    expected_revision: Option<u64>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RollbackConfig {
        command_id: CommandId::new(),
        target_revision,
        expected_revision: expected_revision.unwrap_or(0),
    })
    .await
}

#[tauri::command]
pub async fn rpc_get_config_catalog(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetConfigCatalog).await
}

#[tauri::command]
pub async fn rpc_get_daemon_restart_status(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetDaemonRestartStatus).await
}

#[tauri::command]
pub async fn rpc_list_settings_presets(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListSettingsPresets).await
}

#[tauri::command]
pub async fn rpc_apply_settings_preset(
    preset_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ApplySettingsPreset { preset_id })
        .await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonRestartActionResult {
    pub restarted: bool,
    pub reconnected: bool,
    pub managed: bool,
    pub previous_boot_id: String,
    pub daemon_boot_id: String,
    pub transport_mode: String,
    pub socket_path: String,
    pub note: String,
}

pub(crate) fn parse_lockfile_pid(raw: &str) -> Option<u32> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("pid=") {
            if let Ok(pid) = rest.trim().parse::<u32>()
                && pid > 0
            {
                return Some(pid);
            }
            return None;
        }
    }
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty()
            && let Ok(pid) = trimmed.parse::<u32>()
            && pid > 0
        {
            return Some(pid);
        }
    }
    None
}

#[tauri::command]
pub async fn rpc_restart_daemon(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<DaemonRestartActionResult, String> {
    let current = state.uds.read().await.clone();
    let previous_boot_id = current.daemon_boot_id().await;
    let current_mode = current.mode();
    let current_sock = current.socket_path().to_path_buf();

    if current_mode == TransportMode::LoopbackWire {
        let next_client =
            UdsMultiplexClient::connect_or_loopback(false, state.shared_wire_tx.clone()).await?;
        let new_boot_id = next_client.daemon_boot_id().await;
        let next_mode = next_client.mode();
        let mode_str = next_mode.as_str().to_string();
        let sock_str = next_client.socket_path().display().to_string();
        next_client.replay_loopback_pty_banner();
        *state.uds.write().await = next_client;
        let note = if next_mode == TransportMode::LiveUds {
            "Connected to live nexusd daemon from loopback.".to_string()
        } else {
            "Reinitialized embedded loopback daemon with a fresh boot ID.".to_string()
        };
        return Ok(DaemonRestartActionResult {
            restarted: new_boot_id != previous_boot_id,
            reconnected: true,
            managed: next_mode == TransportMode::LiveUds,
            previous_boot_id,
            daemon_boot_id: new_boot_id,
            transport_mode: mode_str,
            socket_path: sock_str,
            note,
        });
    }

    let is_external_isolated = state.e2e_gate.is_active()
        || std::env::var("NEXUS_UI_SOCKET")
            .ok()
            .is_some_and(|v| !v.trim().is_empty());

    if is_external_isolated {
        let next_client =
            UdsMultiplexClient::connect_or_loopback(false, state.shared_wire_tx.clone()).await?;
        let new_boot_id = next_client.daemon_boot_id().await;
        let mode_str = next_client.mode().as_str().to_string();
        let sock_str = next_client.socket_path().display().to_string();
        *state.uds.write().await = next_client;
        return Ok(DaemonRestartActionResult {
            restarted: new_boot_id != previous_boot_id,
            reconnected: true,
            managed: false,
            previous_boot_id,
            daemon_boot_id: new_boot_id,
            transport_mode: mode_str,
            socket_path: sock_str,
            note: "Isolated/external nexusd detected; safely reconnected without terminating external daemon.".to_string(),
        });
    }

    // Managed local nexusd: verify lockfile PID belongs to `nexusd` before requesting graceful SIGTERM.
    let mut terminated_managed = false;
    if let Some(lock_path) = current_sock
        .parent()
        .and_then(|run_dir| run_dir.parent())
        .map(|data_dir| data_dir.join("nexusd.lock"))
        && let Ok(raw_pid) = std::fs::read_to_string(&lock_path)
        && let Some(pid) = parse_lockfile_pid(&raw_pid)
        && pid > 1
        && pid != std::process::id()
    {
        let comm_ok = tokio::process::Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase())
            .is_some_and(|comm| comm.contains("nexusd"));
        if comm_ok {
            let pid_str = pid.to_string();
            let _ = tokio::process::Command::new("/bin/kill")
                .args(["-TERM", &pid_str])
                .status()
                .await;
            terminated_managed = true;
            let mut exited = false;
            for _ in 0..20 {
                let still_alive = tokio::process::Command::new("/bin/kill")
                    .args(["-0", &pid_str])
                    .status()
                    .await
                    .is_ok_and(|s| s.success());
                if !still_alive && tokio::net::UnixStream::connect(&current_sock).await.is_err() {
                    exited = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            if !exited {
                let still_nexusd = tokio::process::Command::new("/bin/ps")
                    .args(["-p", &pid_str, "-o", "comm="])
                    .output()
                    .await
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase())
                    .is_some_and(|comm| comm.contains("nexusd"));
                if still_nexusd {
                    tracing::warn!(
                        "Managed nexusd PID {pid} stayed alive after SIGTERM grace period; escalating to SIGKILL"
                    );
                    let _ = tokio::process::Command::new("/bin/kill")
                        .args(["-KILL", &pid_str])
                        .status()
                        .await;
                    for _ in 0..10 {
                        let alive = tokio::process::Command::new("/bin/kill")
                            .args(["-0", &pid_str])
                            .status()
                            .await
                            .is_ok_and(|s| s.success());
                        if !alive {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }

    let next_client =
        UdsMultiplexClient::connect_or_loopback(false, state.shared_wire_tx.clone()).await?;
    let new_boot_id = next_client.daemon_boot_id().await;
    let mode_str = next_client.mode().as_str().to_string();
    let sock_str = next_client.socket_path().display().to_string();
    *state.uds.write().await = next_client;

    let restarted = new_boot_id != previous_boot_id;
    let note = if restarted {
        "Managed local nexusd restarted and reconnected with a fresh boot ID.".to_string()
    } else if terminated_managed {
        "Signaled managed local nexusd and reconnected.".to_string()
    } else {
        "Reconnected to local nexusd socket.".to_string()
    };

    Ok(DaemonRestartActionResult {
        restarted,
        reconnected: true,
        managed: true,
        previous_boot_id,
        daemon_boot_id: new_boot_id,
        transport_mode: mode_str,
        socket_path: sock_str,
        note,
    })
}

#[tauri::command]
pub async fn rpc_seal_secret(
    cred_id: String,
    provider_scope: String,
    secret_value: Zeroizing<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let receipt = state.l2_security.authenticate("验证身份以保存 Nexus 密钥", false).await?;
    state.l2_security.verify_ticket(&receipt.seal_ticket_nonce).await?;
    let uds = state.uds.read().await.clone();
    if uds.mode() == TransportMode::LiveUds {
        let resp = uds
            .send_rpc(ClientRequest::SealSecret {
                command_id: CommandId::new(),
                cred_id,
                provider_scope,
                secret_value: (*secret_value).clone(),
            })
            .await;
        drop(secret_value);
        resp
    } else {
        let sidecar = state
            .l2_security
            .seal_secret_fallback(cred_id.clone(), provider_scope, secret_value)
            .await?;
        Ok(ServerResponse::SecretSealed { cred_id, sidecar })
    }
}

#[tauri::command]
pub async fn rpc_list_secret_sidecars(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    if uds.mode() == TransportMode::LiveUds {
        uds.send_rpc(ClientRequest::ListSecretSidecars).await
    } else {
        Ok(ServerResponse::SecretSidecarList {
            sidecars: state.l2_security.list_secret_sidecars_fallback().await,
        })
    }
}

#[tauri::command]
pub async fn rpc_rwi_status(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ComputerUseStatus).await
}

#[tauri::command]
pub async fn rpc_rwi_targets(
    device_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ComputerUseTargets { device_id })
        .await
}

#[tauri::command]
pub async fn rpc_rwi_route(
    prompt: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ComputerUseRoute { prompt }).await
}

#[tauri::command]
pub async fn rpc_rwi_emergency_stop(
    reason: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ComputerUseEmergencyStop {
        command_id: CommandId::new(),
        reason,
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_mcp_servers(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListMcpServers).await
}

#[tauri::command]
pub async fn rpc_list_plugins(
    query: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListPlugins { query }).await
}

// ============================================================================
// V2 Protocol RPC Commands (Direct pass-through via UdsMultiplexClient)
// ============================================================================

#[tauri::command]
pub async fn list_projects(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListProjects).await
}

#[tauri::command]
pub async fn register_project(
    name: String,
    root_path: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RegisterProject {
        command_id: CommandId::new(),
        name,
        root_path,
    })
    .await
}

#[tauri::command]
pub async fn list_sections(
    project_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListSections {
        project_id: project_id.map(ProjectId),
    })
    .await
}

#[tauri::command]
pub async fn upsert_section(
    section_id: Option<String>,
    project_id: String,
    name: String,
    sort_order: i32,
    collapsed: bool,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UpsertSection {
        command_id: CommandId::new(),
        section_id: section_id.map(SectionId),
        project_id: ProjectId(project_id),
        name,
        sort_order,
        collapsed,
    })
    .await
}

#[tauri::command]
pub async fn list_session_meta(
    project_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListSessionMeta {
        project_id: project_id.map(ProjectId),
    })
    .await
}

#[tauri::command]
pub async fn move_session_to_section(
    session_id: String,
    section_id: Option<String>,
    pinned: Option<bool>,
    target_project_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::MoveSessionToSection {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        section_id: section_id.map(SectionId),
        pinned,
        target_project_id: target_project_id.map(ProjectId),
    })
    .await
}

#[tauri::command]
pub async fn fork_session(
    parent_session_id: String,
    at_ledger_seq: Option<u64>,
    title: Option<String>,
    target_project_id: Option<String>,
    target_section_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ForkSession {
        command_id: CommandId::new(),
        parent_session_id: SessionId(parent_session_id),
        at_ledger_seq,
        title,
        target_project_id: target_project_id.map(ProjectId),
        target_section_id,
    })
    .await
}

#[tauri::command]
pub async fn rpc_delete_session(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::DeleteSession {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_archive_session(
    session_id: String,
    archived: bool,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ArchiveSession {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        archived,
    })
    .await
}

#[tauri::command]
pub async fn rpc_git_status(
    workspace_root: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitStatus {
        workspace_root: PathBuf::from(workspace_root),
    })
    .await
}

#[tauri::command]
pub async fn rpc_git_checkout_branch(
    workspace_root: String,
    branch: String,
    create: Option<bool>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitCheckoutBranch {
        command_id: CommandId::new(),
        workspace_root: PathBuf::from(workspace_root),
        branch,
        create: create.unwrap_or(false),
    })
    .await
}

#[tauri::command]
pub async fn rpc_git_create_worktree(
    workspace_root: String,
    worktree_path: String,
    branch: String,
    base_ref: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitCreateWorktree {
        command_id: CommandId::new(),
        workspace_root: PathBuf::from(workspace_root),
        worktree_path: PathBuf::from(worktree_path),
        branch,
        base_ref,
    })
    .await
}

#[tauri::command]
pub async fn rpc_git_remove_worktree(
    workspace_root: String,
    worktree_path: String,
    force: Option<bool>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitRemoveWorktree {
        command_id: CommandId::new(),
        workspace_root: PathBuf::from(workspace_root),
        worktree_path: PathBuf::from(worktree_path),
        force: force.unwrap_or(false),
    })
    .await
}

#[tauri::command]
pub async fn rpc_git_stage_and_commit(
    workspace_root: String,
    paths: Vec<String>,
    message: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitStageAndCommit {
        command_id: CommandId::new(),
        workspace_root: PathBuf::from(workspace_root),
        paths,
        message,
    })
    .await
}

#[tauri::command]
pub async fn set_session_permission_mode(
    session_id: String,
    mode: PermissionMode,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SetSessionPermissionMode {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        mode,
    })
    .await
}

#[tauri::command]
pub async fn list_permission_rules(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListPermissionRules).await
}

#[tauri::command]
pub async fn upsert_permission_rule(
    rule: ToolPermissionRule,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UpsertPermissionRule {
        command_id: CommandId::new(),
        rule,
    })
    .await
}

#[tauri::command]
pub async fn delete_permission_rule(
    rule_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::DeletePermissionRule {
        command_id: CommandId::new(),
        rule_id: PermissionRuleId(rule_id),
    })
    .await
}

#[tauri::command]
pub async fn answer_user_question(
    session_id: String,
    question_id: String,
    answers: Vec<UserQuestionAnswer>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::AnswerUserQuestion {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        question_id: QuestionId(question_id),
        answers,
    })
    .await
}

#[tauri::command]
pub async fn list_artifacts(
    session_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListArtifacts {
        session_id: session_id.map(SessionId),
    })
    .await
}

#[tauri::command]
pub async fn create_artifact(
    session_id: String,
    title: String,
    kind: ArtifactKind,
    language: Option<String>,
    content: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::CreateArtifact {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        title,
        kind,
        language,
        content,
    })
    .await
}

#[tauri::command]
pub async fn rollback_diff_batch(
    session_id: String,
    batch_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RollbackDiffBatch {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        batch_id: DiffBatchId(batch_id),
    })
    .await
}

#[tauri::command]
pub async fn provider_health_status(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ProviderHealthStatus).await
}

#[tauri::command]
pub async fn rag_index_paths(
    paths: Vec<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RagIndexPaths {
        command_id: CommandId::new(),
        paths,
    })
    .await
}

#[tauri::command]
pub async fn rag_query(
    query: String,
    top_k: Option<usize>,
    project_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RagQuery {
        query,
        top_k: top_k.unwrap_or(8).clamp(1, 32),
        project_id: project_id.map(ProjectId),
    })
    .await
}

#[tauri::command]
pub async fn rag_status(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RagStatus).await
}

#[tauri::command]
pub async fn web_search(
    query: String,
    limit: Option<usize>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::WebSearch {
        query,
        limit: limit.unwrap_or(5).clamp(1, 20),
    })
    .await
}

#[tauri::command]
pub async fn web_fetch(
    url: String,
    max_bytes: Option<usize>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::WebFetch { url, max_bytes }).await
}

#[tauri::command]
pub async fn toggle_plugin(
    plugin_id: String,
    enabled: bool,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::TogglePlugin {
        command_id: CommandId::new(),
        plugin_id,
        enabled,
    })
    .await
}

#[tauri::command]
pub async fn dispatch_subagent(
    request: SubAgentRequest,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::DispatchSubAgent {
        command_id: CommandId::new(),
        request,
    })
    .await
}

// ============================================================================
// V3 Flagship Parity RPC Commands (Direct pass-through via UdsMultiplexClient)
// ============================================================================

#[tauri::command]
pub async fn rpc_submit_prompt_rich(
    session_id: String,
    expected_state_rev: u64,
    prompt: String,
    attachments: Option<Vec<PromptAttachment>>,
    output_schema: Option<serde_json::Value>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SubmitPromptRich {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        expected_state_rev,
        prompt,
        attachments: attachments.unwrap_or_default(),
        output_schema,
    })
    .await
}

#[tauri::command]
pub async fn rpc_cancel_turn(
    session_id: String,
    reason: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::CancelTurn {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        reason,
    })
    .await
}

#[tauri::command]
pub async fn rpc_steer_turn(
    session_id: String,
    guidance: String,
    weight: Option<f32>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SteerTurn {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        guidance,
        weight,
    })
    .await
}

#[tauri::command]
pub async fn rpc_queue_prompt(
    session_id: String,
    prompt: String,
    attachments: Option<Vec<PromptAttachment>>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::QueuePrompt {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        prompt,
        attachments: attachments.unwrap_or_default(),
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_queued_prompts(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListQueuedPrompts {
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_edit_queued_prompt(
    session_id: String,
    queue_id: String,
    prompt: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::EditQueuedPrompt {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        queue_id: QueuedPromptId(queue_id),
        prompt,
    })
    .await
}

#[tauri::command]
pub async fn rpc_reorder_queued_prompt(
    session_id: String,
    queue_id: String,
    before_queue_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ReorderQueuedPrompt {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        queue_id: QueuedPromptId(queue_id),
        before_queue_id: before_queue_id.map(QueuedPromptId),
    })
    .await
}

#[tauri::command]
pub async fn rpc_cancel_queued_prompt(
    session_id: String,
    queue_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::CancelQueuedPrompt {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        queue_id: QueuedPromptId(queue_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_promote_queued_to_steer(
    session_id: String,
    queue_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PromoteQueuedToSteer {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        queue_id: QueuedPromptId(queue_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_ask_side_question(
    session_id: String,
    question: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::AskSideQuestion {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        question,
    })
    .await
}

#[tauri::command]
pub async fn rpc_upsert_annotation(
    session_id: String,
    annotation_id: Option<String>,
    text: String,
    weight: f32,
    pinned: bool,
    scope: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UpsertAnnotation {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        annotation_id: annotation_id.map(AnnotationId),
        text,
        weight,
        pinned,
        scope,
    })
    .await
}

#[tauri::command]
pub async fn rpc_delete_annotation(
    session_id: String,
    annotation_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::DeleteAnnotation {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        annotation_id: AnnotationId(annotation_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_annotations(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListAnnotations {
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_get_context_budget(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetContextBudget {
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_get_session_cost(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetSessionCost {
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_compact_session(
    session_id: String,
    focus_instructions: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::CompactSession {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        focus_instructions,
    })
    .await
}

#[tauri::command]
pub async fn rpc_switch_session_model(
    session_id: String,
    model_id: String,
    reasoning_effort: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SwitchSessionModel {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        model_id,
        reasoning_effort,
    })
    .await
}

#[tauri::command]
pub async fn rpc_get_session_plan(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetSessionPlan {
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_approve_plan(
    session_id: String,
    plan_id: String,
    target_mode: Option<PermissionMode>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ApprovePlan {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        plan_id: PlanId(plan_id),
        target_mode,
    })
    .await
}

#[tauri::command]
pub async fn rpc_reject_plan(
    session_id: String,
    plan_id: String,
    feedback: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RejectPlan {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        plan_id: PlanId(plan_id),
        feedback,
    })
    .await
}

#[tauri::command]
pub async fn rpc_set_session_goal(
    session_id: String,
    objective: String,
    verification_command: Option<String>,
    max_iterations: u32,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SetSessionGoal {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        objective,
        verification_command,
        max_iterations,
    })
    .await
}

#[tauri::command]
pub async fn rpc_stop_session_goal(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::StopSessionGoal {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_undo_last_turn(
    session_id: String,
    target_ledger_seq: Option<u64>,
    scope: Option<RewindScope>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UndoLastTurn {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        target_ledger_seq,
        scope: scope.unwrap_or_default(),
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_skills(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListSkills).await
}

#[tauri::command]
pub async fn rpc_invoke_skill(
    session_id: String,
    skill_id: String,
    arguments: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::InvokeSkill {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        skill_id,
        arguments,
    })
    .await
}

#[tauri::command]
pub async fn rpc_upsert_external_mcp_server(
    config: ExternalMcpServerConfig,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UpsertExternalMcpServer {
        command_id: CommandId::new(),
        config,
    })
    .await
}

#[tauri::command]
pub async fn rpc_remove_external_mcp_server(
    server_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RemoveExternalMcpServer {
        command_id: CommandId::new(),
        server_id,
    })
    .await
}

#[tauri::command]
pub async fn rpc_restart_external_mcp_server(
    server_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RestartExternalMcpServer {
        command_id: CommandId::new(),
        server_id,
    })
    .await
}

#[tauri::command]
pub async fn rpc_mcp_list_resources(
    server_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::McpListResources { server_id })
        .await
}

#[tauri::command]
pub async fn rpc_mcp_read_resource(
    server_id: String,
    uri: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::McpReadResource { server_id, uri })
        .await
}

#[tauri::command]
pub async fn rpc_mcp_list_prompts(
    server_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::McpListPrompts { server_id })
        .await
}

#[tauri::command]
pub async fn rpc_mcp_get_prompt(
    server_id: String,
    name: String,
    arguments: Option<BTreeMap<String, String>>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::McpGetPrompt {
        server_id,
        name,
        arguments: arguments.unwrap_or_default(),
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_background_tasks(
    session_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListBackgroundTasks {
        session_id: session_id.map(SessionId),
    })
    .await
}

#[tauri::command]
pub async fn rpc_read_background_task(
    task_id: String,
    tail_lines: Option<usize>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ReadBackgroundTask {
        task_id,
        tail_lines,
    })
    .await
}

#[tauri::command]
pub async fn rpc_send_background_task_input(
    task_id: String,
    input: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SendBackgroundTaskInput {
        command_id: CommandId::new(),
        task_id,
        input,
    })
    .await
}

#[tauri::command]
pub async fn rpc_kill_background_task(
    task_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::KillBackgroundTask {
        command_id: CommandId::new(),
        task_id,
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_sub_agents(
    parent_session_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListSubAgents {
        parent_session_id: parent_session_id.map(SessionId),
    })
    .await
}

#[tauri::command]
pub async fn rpc_message_sub_agent(
    run_id: String,
    message: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::MessageSubAgent {
        command_id: CommandId::new(),
        run_id: SubAgentRunId(run_id),
        message,
    })
    .await
}

#[tauri::command]
pub async fn rpc_kill_sub_agent(
    run_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::KillSubAgent {
        command_id: CommandId::new(),
        run_id: SubAgentRunId(run_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_get_sub_agent_governance(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetSubAgentGovernance).await
}

#[tauri::command]
pub async fn rpc_set_sub_agent_governance(
    config: SubAgentGovernanceConfig,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SetSubAgentGovernance {
        command_id: CommandId::new(),
        config,
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_sub_agent_tree(
    session_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListSubAgentTree {
        session_id: SessionId(session_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_kill_sub_agent_tree(
    session_id: String,
    run_id: String,
    cascade: bool,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::KillSubAgentTree {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        run_id: SubAgentRunId(run_id),
        cascade,
    })
    .await
}

#[tauri::command]
pub async fn rpc_dispatch_child_sub_agent(
    request: SubAgentRequest,
    parent_run_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::DispatchChildSubAgent {
        command_id: CommandId::new(),
        parent_run_id: parent_run_id.map(SubAgentRunId),
        request,
    })
    .await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn rpc_init_workspace_project(
    kind: ProjectInitKind,
    name: String,
    local_path: String,
    remote_url: Option<String>,
    default_branch: Option<String>,
    worktree_by_default: Option<bool>,
    init_script: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::InitWorkspaceProject {
        command_id: CommandId::new(),
        kind,
        name,
        local_path: PathBuf::from(local_path),
        remote_url,
        default_branch,
        worktree_by_default: worktree_by_default.unwrap_or(false),
        init_script,
    })
    .await
}

#[tauri::command]
pub async fn rpc_get_project_workspace_config(
    project_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GetProjectWorkspaceConfig {
        project_id: ProjectId(project_id),
    })
    .await
}

#[tauri::command]
pub async fn rpc_list_scheduled_tasks_ex(
    project_id: Option<String>,
    session_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ListScheduledTasksEx {
        project_id,
        session_id,
    })
    .await
}

#[tauri::command]
pub async fn rpc_upsert_scheduled_task_ex(
    task: nexus_types::ScheduledTaskRecord,
    prompt: String,
    project_id: Option<String>,
    session_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UpsertScheduledTaskEx {
        task,
        prompt,
        project_id,
        session_id,
    })
    .await
}

#[tauri::command]
pub async fn rpc_run_scheduled_task_now(
    task_id: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RunScheduledTaskNowEx { task_id })
        .await
}

#[tauri::command]
pub async fn rpc_git_merge_worktree(
    repo_path: String,
    source_branch: String,
    target_branch: String,
    delete_source_worktree: Option<bool>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitMergeWorktree {
        repo_path,
        source_branch,
        target_branch,
        delete_source_worktree: delete_source_worktree.unwrap_or(false),
    })
    .await
}

#[tauri::command]
pub async fn rpc_git_prune_merged_branches(
    repo_path: String,
    base_branch: Option<String>,
    dry_run: Option<bool>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitPruneMergedBranches {
        repo_path,
        base_branch,
        dry_run: dry_run.unwrap_or(true),
    })
    .await
}

#[tauri::command]
pub async fn rpc_git_push_branch(
    repo_path: String,
    branch: Option<String>,
    set_upstream: Option<bool>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::GitPushBranch {
        repo_path,
        branch,
        set_upstream: set_upstream.unwrap_or(false),
    })
    .await
}

#[tauri::command]
pub async fn rpc_pr_list(
    repo_path: String,
    state_filter: Option<String>,
    limit: Option<u32>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PrList {
        repo_path,
        state: state_filter,
        limit,
    })
    .await
}

#[tauri::command]
pub async fn rpc_pr_detail(
    repo_path: String,
    number: u64,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PrDetail { repo_path, number })
        .await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn rpc_pr_create(
    repo_path: String,
    title: String,
    body: String,
    base: Option<String>,
    head: Option<String>,
    draft: Option<bool>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PrCreate {
        repo_path,
        title,
        body,
        base,
        head,
        draft: draft.unwrap_or(false),
    })
    .await
}

#[tauri::command]
pub async fn rpc_pr_comment(
    repo_path: String,
    number: u64,
    body: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PrComment {
        repo_path,
        number,
        body,
    })
    .await
}

#[tauri::command]
pub async fn rpc_pr_link_session(
    session_id: String,
    repo_path: String,
    pr_number: u64,
    pr_url: String,
    pr_title: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PrLinkSession {
        session_id,
        repo_path,
        pr_number,
        pr_url,
        pr_title,
    })
    .await
}

#[tauri::command]
pub async fn rpc_pr_checkout_worktree(
    repo_path: String,
    number: u64,
    project_id: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::PrCheckoutWorktree {
        repo_path,
        number,
        project_id,
    })
    .await
}

#[tauri::command]
pub async fn rpc_issue_list(
    repo_path: String,
    state_filter: Option<String>,
    query: Option<String>,
    limit: Option<u32>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::IssueList {
        repo_path,
        state: state_filter,
        query,
        limit,
    })
    .await
}

#[tauri::command]
pub async fn rpc_issue_create(
    repo_path: String,
    title: String,
    body: String,
    labels: Option<Vec<String>>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::IssueCreate {
        repo_path,
        title,
        body,
        labels: labels.unwrap_or_default(),
    })
    .await
}

#[tauri::command]
pub async fn rpc_issue_comment(
    repo_path: String,
    number: u64,
    body: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::IssueComment {
        repo_path,
        number,
        body,
    })
    .await
}

#[tauri::command]
pub async fn rpc_issue_set_state(
    repo_path: String,
    number: u64,
    target_state: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::IssueSetState {
        repo_path,
        number,
        state: target_state,
    })
    .await
}

#[tauri::command]
pub async fn rpc_issue_open_worktree_session(
    repo_path: String,
    project_id: String,
    number: u64,
    title: String,
    body: Option<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::IssueOpenWorktreeSession {
        repo_path,
        project_id,
        number,
        title,
        body,
    })
    .await
}

#[tauri::command]
pub async fn rpc_usage_leaderboard(
    days: Option<u32>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::UsageLeaderboard { days })
        .await
}

#[tauri::command]
pub async fn rpc_collect_diagnostics(
    client_context: Option<String>,
    recent_client_errors: Option<Vec<String>>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::CollectDiagnostics {
        client_context,
        recent_client_errors: recent_client_errors.unwrap_or_default(),
    })
    .await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn rpc_submit_feedback_issue(
    title: String,
    body: String,
    category: Option<String>,
    repo_slug: Option<String>,
    include_diagnostics: Option<bool>,
    recent_client_errors: Option<Vec<String>>,
    dry_run: Option<bool>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SubmitFeedbackIssue {
        title,
        body,
        category: category.unwrap_or_else(|| "bug".to_string()),
        repo_slug,
        include_diagnostics: include_diagnostics.unwrap_or(true),
        recent_client_errors: recent_client_errors.unwrap_or_default(),
        dry_run: dry_run.unwrap_or(false),
    })
    .await
}

#[tauri::command]
pub async fn rpc_search_sessions(
    query: String,
    limit: Option<usize>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::SearchSessions {
        query,
        limit: limit.unwrap_or(20).clamp(1, 100),
    })
    .await
}

#[tauri::command]
pub async fn rpc_rename_session(
    session_id: String,
    title: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::RenameSession {
        command_id: CommandId::new(),
        session_id: SessionId(session_id),
        title,
    })
    .await
}

#[tauri::command]
pub async fn rpc_export_session(
    session_id: String,
    format: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::ExportSession {
        session_id: SessionId(session_id),
        format,
    })
    .await
}

const IGNORED_WORKSPACE_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "dist",
    ".next",
    ".turbo",
    "Library",
    "Applications",
    ".Trash",
    "Caches",
    ".cache",
    "System",
    "Volumes",
    ".Spotlight-V100",
];
const MAX_WORKSPACE_FILE_MATCHES: usize = 200;
const MAX_WORKSPACE_FILE_VISITED: usize = 50_000;

fn safe_default_tauri_workspace_root() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir()
        && cwd.parent().is_some()
        && cwd.is_dir()
    {
        return cwd;
    }
    if let Some(home) = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        && home.parent().is_some()
        && home.is_dir()
    {
        return home;
    }
    std::env::temp_dir()
}

/// Walks `root` breadth-first skipping `.git`, `target`, `node_modules`, `dist`
/// and returns up to 200 relative file paths matching `query` (case-insensitive).
pub fn scan_workspace_files(root: &Path, query: Option<&str>) -> Result<Vec<String>, String> {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    if root.parent().is_none() || canonical.parent().is_none() {
        return Err(format!(
            "Refusing to recursively scan filesystem root '{}'. Please select a concrete project directory.",
            root.display()
        ));
    }
    if !root.exists() {
        return Err(format!("Workspace path does not exist: {}", root.display()));
    }
    let needle = query
        .map(|q| q.trim().to_ascii_lowercase())
        .filter(|q| !q.is_empty());

    let mut matches: Vec<String> = Vec::new();
    let mut visited: usize = 0;
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        if matches.len() >= MAX_WORKSPACE_FILE_MATCHES || visited >= MAX_WORKSPACE_FILE_VISITED {
            break;
        }
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            if matches.len() >= MAX_WORKSPACE_FILE_MATCHES || visited >= MAX_WORKSPACE_FILE_VISITED
            {
                break;
            }
            visited += 1;
            let file_name = entry.file_name();
            let name_str = file_name.to_string_lossy();
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if IGNORED_WORKSPACE_DIRS.contains(&name_str.as_ref()) {
                    continue;
                }
                queue.push_back(path);
            } else if ft.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let matched = match &needle {
                    Some(q) => rel.to_ascii_lowercase().contains(q),
                    None => true,
                };
                if matched {
                    matches.push(rel);
                }
            }
        }
    }

    matches.sort();
    Ok(matches)
}

#[tauri::command]
pub async fn list_workspace_files(
    root_path: Option<String>,
    query: Option<String>,
) -> Result<Vec<String>, String> {
    let root = match root_path.filter(|p| !p.trim().is_empty()) {
        Some(p) => PathBuf::from(p),
        None => safe_default_tauri_workspace_root(),
    };
    tokio::task::spawn_blocking(move || scan_workspace_files(&root, query.as_deref()))
        .await
        .map_err(|e| format!("workspace scan join error: {e}"))?
}

#[tauri::command]
pub async fn list_l2_secret_presence(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<Vec<SecretPresenceRecord>, String> {
    let uds = state.uds.read().await.clone();
    if uds.mode() == TransportMode::LiveUds
        && let Ok(ServerResponse::SecretSidecarList { sidecars }) =
            uds.send_rpc(ClientRequest::ListSecretSidecars).await
    {
        return Ok(sidecars
            .into_iter()
            .map(|sc| SecretPresenceRecord {
                env_key: sc.cred_id.to_ascii_uppercase().replace('.', "_"),
                cred_id: sc.cred_id,
                provider_label: sc.provider_scope,
                configured: true,
                vault_generation: 1,
                last_rotated_ms: sc.updated_at_ms,
                fingerprint_prefix: sc.fingerprint_prefix,
            })
            .collect());
    }
    Ok(state.l2_security.list_secret_presence().await)
}

#[tauri::command]
pub async fn get_l2_policy_state(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<L2SecurityPolicyState, String> {
    Ok(state.l2_security.get_l2_policy_state().await)
}

#[tauri::command]
pub async fn seal_l2_write_only_secret(
    ticket_nonce: String,
    cred_id: String,
    provider_label: String,
    env_key: String,
    plaintext_secret: Zeroizing<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<SecretPresenceRecord, String> {
    let uds = state.uds.read().await.clone();
    if uds.mode() == TransportMode::LiveUds {
        state.l2_security.verify_ticket(&ticket_nonce).await?;
        let resp = uds
            .send_rpc(ClientRequest::SealSecret {
                command_id: CommandId::new(),
                cred_id: cred_id.clone(),
                provider_scope: provider_label.clone(),
                secret_value: (*plaintext_secret).clone(),
            })
            .await?;
        drop(plaintext_secret);
        return match resp {
            ServerResponse::SecretSealed { sidecar, .. } => Ok(SecretPresenceRecord {
                cred_id: sidecar.cred_id,
                provider_label: sidecar.provider_scope,
                env_key,
                configured: true,
                vault_generation: state.l2_security.get_l2_policy_state().await.vault_generation,
                last_rotated_ms: sidecar.updated_at_ms,
                fingerprint_prefix: sidecar.fingerprint_prefix,
            }),
            ServerResponse::Error { code, message } => Err(format!("{code}: {message}")),
            other => Err(format!("Unexpected SealSecret response: {other:?}")),
        };
    }

    state
        .l2_security
        .seal_write_only_secret(&ticket_nonce, cred_id, provider_label, env_key, plaintext_secret)
        .await
}

#[tauri::command]
pub async fn toggle_l2_security_policy(
    ticket_nonce: String,
    field: String,
    enabled: bool,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<L2SecurityPolicyState, String> {
    // Reject the legacy fake in-memory L2 toggle instead of silently mutating ephemeral RAM
    // without persisting to `nexusd`'s Touch ID-sealed Vault.
    state.l2_security.verify_ticket(&ticket_nonce).await?;
    let _ = (field, enabled);
    Err(
        "ERR_L2_TOUCH_ID_RPC_UNWIRED: fake in-memory L2 toggle is disabled; L2 policy mutations require a persistent nexusd Touch ID vault RPC"
            .to_string(),
    )
}

#[tauri::command]
pub async fn send_macos_notification(
    title: String,
    body: String,
    app: AppHandle,
) -> Result<(), String> {
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn report_ui_telemetry(
    report: UiTelemetryReport,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<(), String> {
    state.e2e_gate.record_telemetry(report).await;
    Ok(())
}

#[tauri::command]
pub async fn e2e_inspect_whitebox_state(
    token: String,
    app: AppHandle,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<WhiteboxInspectionSnapshot, String> {
    let uds = state.uds.read().await.clone();
    let enforced = state.e2e_gate.enforced_window_title();
    let live_title = app
        .get_webview_window("main")
        .and_then(|w| {
            if state.e2e_gate.is_active() {
                let _ = w.set_title(enforced);
            }
            w.title().ok()
        })
        .unwrap_or_else(|| enforced.to_string());

    state
        .e2e_gate
        .inspect(
            &token,
            uds.mode().as_str().to_string(),
            uds.socket_path().display().to_string(),
            uds.daemon_boot_id().await,
            uds.daemon_stream_seq(),
            live_title,
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_workspace_files_skips_ignored_dirs_and_filters_query() {
        let tmp = std::env::temp_dir().join(format!("nexus_scan_test_{}", ulid::Ulid::new()));
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::create_dir_all(tmp.join(".git")).unwrap();
        std::fs::create_dir_all(tmp.join("target")).unwrap();
        std::fs::create_dir_all(tmp.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(tmp.join("dist")).unwrap();

        std::fs::write(tmp.join("src/App.tsx"), "// app").unwrap();
        std::fs::write(tmp.join("README.md"), "# readme").unwrap();
        std::fs::write(tmp.join(".git/HEAD"), "ref").unwrap();
        std::fs::write(tmp.join("target/out.bin"), "bin").unwrap();
        std::fs::write(tmp.join("node_modules/pkg/index.js"), "js").unwrap();
        std::fs::write(tmp.join("dist/bundle.js"), "js").unwrap();

        let all = scan_workspace_files(&tmp, None).unwrap();
        assert_eq!(all, vec!["README.md".to_string(), "src/App.tsx".to_string()]);

        let filtered = scan_workspace_files(&tmp, Some("app")).unwrap();
        assert_eq!(filtered, vec!["src/App.tsx".to_string()]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_lockfile_pid_handles_kv_multiline_legacy_and_invalid_inputs() {
        assert_eq!(parse_lockfile_pid("pid=12345\n"), Some(12345));
        assert_eq!(parse_lockfile_pid("pid=42\nboot=abc\n"), Some(42));
        assert_eq!(parse_lockfile_pid("boot=abc\npid=77\n"), Some(77));
        assert_eq!(parse_lockfile_pid("9876\n"), Some(9876));
        assert_eq!(parse_lockfile_pid(""), None);
        assert_eq!(parse_lockfile_pid("   \n"), None);
        assert_eq!(parse_lockfile_pid("pid=notanumber\n"), None);
        assert_eq!(parse_lockfile_pid("pid=0\n"), None);
        assert_eq!(parse_lockfile_pid("pid=-1\n"), None);
        assert_eq!(parse_lockfile_pid("invalid_lock_content\n"), None);
    }

    #[test]
    fn apply_fallback_session_branch_preserves_branch_without_overwriting_daemon_branch() {
        let base_summary = nexus_types::SessionSummary {
            session_id: SessionId("ses_branch_test".into()),
            project_id: ProjectId("prj_test".into()),
            title: "Branch Test".into(),
            worktree_path: None,
            branch: None,
            status: nexus_types::SessionStatus::Idle,
            state_rev: 1,
            last_ledger_seq: 1,
            last_stream_seq: 0,
            updated_at_ms: 0,
        };

        let applied = apply_fallback_session_branch(
            ServerResponse::SessionCreated {
                summary: base_summary.clone(),
            },
            Some("  feat/native-picker  ".into()),
        );
        match applied {
            ServerResponse::SessionCreated { summary } => {
                assert_eq!(summary.branch.as_deref(), Some("feat/native-picker"));
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let mut daemon_summary = base_summary;
        daemon_summary.branch = Some("main".into());
        let preserved = apply_fallback_session_branch(
            ServerResponse::SessionCreated {
                summary: daemon_summary,
            },
            Some("feat/other".into()),
        );
        match preserved {
            ServerResponse::SessionCreated { summary } => {
                assert_eq!(summary.branch.as_deref(), Some("main"));
            }
            other => panic!("unexpected response: {other:?}"),
        }
    }

    #[test]
    fn macos_folder_picker_helpers_escape_prompt_and_normalize_path() {
        let script = build_macos_folder_picker_script(Some("Pick \"Repo\" \\ dir\n"));
        assert_eq!(
            script,
            "POSIX path of (choose folder with prompt \"Pick \\\"Repo\\\" \\\\ dir\")"
        );
        assert_eq!(
            build_macos_folder_picker_script(None),
            "POSIX path of (choose folder with prompt \"Select workspace folder\")"
        );
        assert_eq!(
            normalize_picked_directory_output("/Users/dev/nexus/\n"),
            Some("/Users/dev/nexus".to_string())
        );
        assert_eq!(
            normalize_picked_directory_output("/\n"),
            Some("/".to_string())
        );
        assert_eq!(normalize_picked_directory_output("   \n"), None);
    }
}

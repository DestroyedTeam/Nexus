//! Tauri IPC commands bridging the React 19 thin view to `UdsMultiplexClient`,
//! `L2SecurityBridge` (Touch ID), native notifications, and `E2eProbeGate`.

use crate::e2e_probe::{E2eProbeGate, UiTelemetryReport, WhiteboxInspectionSnapshot};
use crate::touch_id::{
    BiometricCapabilityInfo, L2SecurityBridge, L2SecurityPolicyState, SecretPresenceRecord,
    TouchIdUnlockReceipt,
};
use crate::uds_client::UdsMultiplexClient;
use bytes::Bytes;
use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::{
    ApprovalDecision, ApprovalId, ApprovalRequest, CommandId, PROTOCOL_VERSION, ProjectId,
    SessionId,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{RwLock, broadcast};
use zeroize::Zeroizing;

pub struct DesktopShellState {
    pub uds: RwLock<Arc<UdsMultiplexClient>>,
    pub shared_wire_tx: broadcast::Sender<Bytes>,
    pub l2_security: L2SecurityBridge,
    pub e2e_gate: E2eProbeGate,
    pub dev_controls_permitted: bool,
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

    tauri::async_runtime::spawn(async move {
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
                    tracing::warn!("UI raw channel lagged by {skipped} frames; continuing stream");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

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

#[tauri::command]
pub async fn rpc_create_session(
    project_id: String,
    title: String,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
    let uds = state.uds.read().await.clone();
    uds.send_rpc(ClientRequest::CreateSession {
        command_id: CommandId::new(),
        project_id: ProjectId(project_id),
        title,
    })
    .await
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
pub async fn list_l2_secret_presence(
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<Vec<SecretPresenceRecord>, String> {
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
    state
        .l2_security
        .update_l2_policy_toggle(&ticket_nonce, &field, enabled)
        .await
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

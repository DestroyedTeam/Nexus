//! Tauri IPC commands bridging the React 19 thin view to `UdsMultiplexClient`,
//! `L2SecurityBridge` (Touch ID), native notifications, and `E2eProbeGate`.

use crate::e2e_probe::{E2eProbeGate, UiTelemetryReport, WhiteboxInspectionSnapshot};
use crate::touch_id::{
    BiometricCapabilityInfo, L2SecurityBridge, L2SecurityPolicyState, SecretPresenceRecord,
    TouchIdUnlockReceipt,
};
use crate::uds_client::{TransportMode, UdsMultiplexClient};
use bytes::Bytes;
use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::{
    ApprovalDecision, ApprovalId, ApprovalRequest, CommandId, ConfigPatchOp, PROTOCOL_VERSION,
    ProjectId, SessionId,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager, State, Theme, WebviewWindow};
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
pub async fn rpc_seal_secret(
    cred_id: String,
    provider_scope: String,
    secret_value: Zeroizing<String>,
    state: State<'_, Arc<DesktopShellState>>,
) -> Result<ServerResponse, String> {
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

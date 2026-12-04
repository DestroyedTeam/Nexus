//! `nexus status [--json]` live daemon, session, RWI substrate, and provider health summary.

use nexus_protocol::{ClientRequest, ServerResponse};

use crate::transport::{ConnectionStatus, NexusClient, TransportError};

pub async fn execute_status(client: &NexusClient, json_mode: bool) -> Result<(), TransportError> {
    let conn = client.connection_status();
    let (transport_mode, daemon_version) = match &conn {
        ConnectionStatus::Connected {
            mode,
            daemon_version,
            ..
        } => (mode.clone(), daemon_version.clone()),
        other => (format!("{other:?}"), "unknown".to_string()),
    };

    let sessions = match client.request(ClientRequest::ListSessions).await? {
        ServerResponse::SessionList { sessions } => sessions,
        _ => Vec::new(),
    };

    let rwi_running = match client.request(ClientRequest::ComputerUseStatus).await {
        Ok(ServerResponse::ComputerUseStatusReport { status }) => status.rwi_agent_running,
        _ => false,
    };

    let (provider_count, total_cost_usd) =
        match client.request(ClientRequest::ProviderHealthStatus).await {
            Ok(ServerResponse::ProviderHealthReport {
                entries,
                total_cost_usd,
            }) => (entries.len(), total_cost_usd),
            _ => (0, 0.0),
        };

    if json_mode {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "ok": true,
                "transport": transport_mode,
                "daemon_version": daemon_version,
                "active_sessions": sessions.len(),
                "rwi_agent_running": rwi_running,
                "provider_slots_tracked": provider_count,
                "total_cost_usd": total_cost_usd,
                "tui_default_surface": "primary_screen_inline",
            }))
            .unwrap_or_default()
        );
    } else {
        println!(
            "Nexus Harness Status — transport={transport_mode} (v{daemon_version}) · sessions={} · rwi={} · surface=primary-inline",
            sessions.len(),
            if rwi_running { "active" } else { "standby" }
        );
    }
    Ok(())
}

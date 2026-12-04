//! `nexus doctor` thin-client diagnostics: APFS local storage, UDS socket permissions,
//! protocol version handshake latency, and zero-plaintext credential boundary checks.

use nexus_protocol::{ClientKind, ClientRequest, ServerResponse};
use nexus_types::{APP_NAMESPACE, ComputerUseSubstrateStatus, PROTOCOL_VERSION};
use serde::Serialize;
use std::path::Path;
use std::time::Instant;

use crate::transport::{
    ConnectConfig, FsHealthReport, NexusClient, default_app_support_dir, inspect_filesystem,
};

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub app_namespace: &'static str,
    pub protocol_version: u32,
    pub app_support_dir: String,
    pub ui_socket_path: String,
    pub filesystem: Option<FsHealthReport>,
    pub daemon_reachable: bool,
    pub daemon_mode: String,
    pub handshake_rtt_us: Option<u64>,
    pub socket_mode_octal: Option<String>,
    pub socket_permissions_secure: bool,
    pub zero_local_plaintext_secrets: bool,
    pub computer_use: Option<ComputerUseSubstrateStatus>,
    pub notes: Vec<String>,
}

pub async fn execute_doctor(
    loopback: bool,
    socket_path: &Path,
    auto_spawn: bool,
    json_mode: bool,
) -> DoctorReport {
    let app_dir = default_app_support_dir();
    let fs_report = inspect_filesystem(&app_dir).ok();
    let mut notes = Vec::new();

    if let Some(fs) = &fs_report {
        if !fs.is_local {
            notes.push(format!(
                "WARNING: {} is not on a local disk (fs={})",
                fs.checked_path, fs.fs_type
            ));
        }
        #[cfg(target_os = "macos")]
        if !fs.is_apfs {
            notes.push(format!(
                "NOTE: filesystem is `{}` (APFS recommended on macOS)",
                fs.fs_type
            ));
        }
    }

    let started = Instant::now();
    let conn_res = NexusClient::connect(ConnectConfig {
        loopback,
        socket_path: socket_path.to_path_buf(),
        client_kind: ClientKind::CliHeadless,
        auto_spawn,
    })
    .await;

    let (daemon_reachable, daemon_mode, handshake_rtt_us, computer_use) = match conn_res {
        Ok(client) => {
            let rtt_start = Instant::now();
            let ok = matches!(
                client
                    .request(ClientRequest::Hello {
                        protocol_version: PROTOCOL_VERSION,
                        client_kind: ClientKind::CliHeadless,
                        client_version: env!("CARGO_PKG_VERSION").to_string(),
                    })
                    .await,
                Ok(ServerResponse::HelloAck { .. })
            );
            let rtt = rtt_start.elapsed().as_micros() as u64;
            let cu_status = if ok {
                match client.request(ClientRequest::ComputerUseStatus).await {
                    Ok(ServerResponse::ComputerUseStatusReport { status }) => Some(status),
                    _ => None,
                }
            } else {
                None
            };
            client.shutdown().await;
            (
                ok,
                if loopback {
                    "loopback".to_string()
                } else {
                    "uds".to_string()
                },
                Some(rtt.max(started.elapsed().as_micros() as u64 / 2)),
                cu_status,
            )
        }
        Err(err) => {
            notes.push(format!("daemon unreachable: {err}"));
            (
                false,
                if loopback {
                    "loopback".to_string()
                } else {
                    "uds-offline".to_string()
                },
                None,
                None,
            )
        }
    };

    let (socket_mode_octal, socket_permissions_secure) = if loopback {
        (None, true)
    } else {
        match std::fs::symlink_metadata(socket_path) {
            Ok(meta) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
                    let mode = meta.permissions().mode() & 0o777;
                    let is_sock = meta.file_type().is_socket();
                    let owner_only = (mode & 0o077) == 0;
                    if !is_sock {
                        notes.push("SECURITY ALERT: socket path is not a Unix Domain Socket".into());
                    }
                    if !owner_only {
                        notes.push(format!(
                            "SECURITY ALERT: socket permissions {:04o} allow group/world access (expected 0600)",
                            mode
                        ));
                    }
                    (Some(format!("{mode:04o}")), is_sock && owner_only)
                }
                #[cfg(not(unix))]
                {
                    let _ = meta;
                    (Some("n/a".to_string()), true)
                }
            }
            Err(_) => (None, !daemon_reachable),
        }
    };

    let forbidden_plaintext = ["auth.json", "credentials.json", "secrets.toml", "settings.json"];
    let zero_local_plaintext_secrets = forbidden_plaintext
        .iter()
        .all(|name| !app_dir.join(name).exists());
    if !zero_local_plaintext_secrets {
        notes.push(
            "SECURITY ALERT: unexpected plaintext credential/settings file detected in app_support_dir".into(),
        );
    }

    let fs_ok = fs_report.as_ref().is_none_or(|f| f.is_local);
    let healthy =
        daemon_reachable && fs_ok && socket_permissions_secure && zero_local_plaintext_secrets;

    let report = DoctorReport {
        healthy,
        app_namespace: APP_NAMESPACE,
        protocol_version: PROTOCOL_VERSION,
        app_support_dir: app_dir.display().to_string(),
        ui_socket_path: socket_path.display().to_string(),
        filesystem: fs_report,
        daemon_reachable,
        daemon_mode,
        handshake_rtt_us,
        socket_mode_octal,
        socket_permissions_secure,
        zero_local_plaintext_secrets,
        computer_use,
        notes,
    };

    if json_mode {
        println!("{}", serde_json::to_string(&report).unwrap_or_default());
    } else {
        println!(
            "Nexus Doctor — {} (protocol v{})",
            if report.healthy { "HEALTHY ✓" } else { "DEGRADED !" },
            report.protocol_version
        );
        println!("  Namespace:     {}", report.app_namespace);
        println!("  App Support:   {}", report.app_support_dir);
        println!(
            "  UI Socket:     {} (mode={:?}, secure={})",
            report.ui_socket_path, report.socket_mode_octal, report.socket_permissions_secure
        );
        if let Some(fs) = &report.filesystem {
            println!(
                "  Filesystem:    {} (local={}, apfs={})",
                fs.fs_type, fs.is_local, fs.is_apfs
            );
        }
        println!(
            "  Daemon:        reachable={} mode={} rtt_us={:?}",
            report.daemon_reachable, report.daemon_mode, report.handshake_rtt_us
        );
        println!(
            "  Vault Hygiene: zero_local_plaintext_secrets={}",
            report.zero_local_plaintext_secrets
        );
        if let Some(cu) = &report.computer_use {
            println!(
                "  Computer Use:  substrate={} (default-primary) rwi_bin={} rwi_agent={} version={:?} tools={} l2_self_tamper_lock={}",
                cu.preferred_substrate,
                cu.rwi_binary_found,
                cu.rwi_agent_running,
                cu.rwi_version,
                cu.tool_count,
                cu.self_tamper_lock
            );
        }
        for note in &report.notes {
            println!("  - {note}");
        }
    }

    report
}

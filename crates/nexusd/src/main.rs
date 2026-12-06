//! T1 Backend: Unified `nexusd` daemon entrypoint (`dev.nexus.harness`).

use nexus_types::{APP_NAMESPACE, PROTOCOL_VERSION};
use nexus_vault::FileAnchorKeyProvider;
#[cfg(target_os = "macos")]
use nexus_vault::{KEYCHAIN_ACCOUNT_DEFAULT, MacOsDataProtectionKeychainProvider};
use nexusd::{DaemonConfig, NexusDaemon};
use std::path::PathBuf;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut data_dir: Option<PathBuf> = std::env::var_os("NEXUS_APP_SUPPORT_DIR").map(PathBuf::from);
    let mut socket_dir: Option<PathBuf> = std::env::var_os("NEXUS_UI_SOCKET")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(PathBuf::from));
    let mut pty_shim_socket: Option<PathBuf> = std::env::var_os("NEXUS_PTY_SHIM_SOCKET")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let mut enforce_apfs_override: Option<bool> = std::env::var("NEXUS_ENFORCE_APFS")
        .ok()
        .and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" => Some(true),
            "0" | "false" | "no" => Some(false),
            _ => None,
        });
    let mut use_file_key_anchor =
        std::env::var("NEXUS_FILE_KEY_ANCHOR").as_deref() == Ok("1");
    let mut serve_mode = std::env::var("NEXUS_AUTO_SERVE").as_deref() == Ok("1")
        || std::env::var_os("NEXUS_UI_SOCKET").is_some();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--serve" => serve_mode = true,
            "--data-dir" => {
                data_dir = args.next().map(PathBuf::from);
                serve_mode = true;
            }
            "--socket-dir" => {
                socket_dir = args.next().map(PathBuf::from);
                serve_mode = true;
            }
            "--pty-shim-socket" => pty_shim_socket = args.next().map(PathBuf::from),
            "--enforce-apfs" => enforce_apfs_override = Some(true),
            "--no-enforce-apfs" => enforce_apfs_override = Some(false),
            "--file-key-anchor" => use_file_key_anchor = true,
            "--version" | "-V" | "--help" | "-h" => {
                println!(
                    "nexusd {} (namespace: {}, protocol v{})",
                    env!("CARGO_PKG_VERSION"),
                    APP_NAMESPACE,
                    PROTOCOL_VERSION
                );
                return Ok(());
            }
            _ => {}
        }
    }

    if !serve_mode {
        println!(
            "nexusd {} (namespace: {}, protocol v{})",
            env!("CARGO_PKG_VERSION"),
            APP_NAMESPACE,
            PROTOCOL_VERSION
        );
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    if std::env::var("NEXUSD_HARDENED_RUNTIME").as_deref() == Ok("1") {
        let _ = nexusd::enable_macos_pt_deny_attach();
    }

    let default_base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Library/Application Support")
        .join(APP_NAMESPACE);

    let resolved_data = data_dir.unwrap_or_else(|| default_base.clone());
    let socket_dir_overridden = socket_dir.is_some();
    let resolved_sock = socket_dir.unwrap_or_else(|| resolved_data.join("run"));

    let mut cfg = DaemonConfig::new(&resolved_data, &resolved_sock);
    cfg.socket_dir_overridden = socket_dir_overridden;
    cfg.pty_shim_socket_overridden = pty_shim_socket.is_some();
    cfg.pty_shim_socket = pty_shim_socket;
    if let Some(enforce) = enforce_apfs_override {
        cfg.enforce_apfs = enforce;
        cfg.enforce_apfs_overridden = true;
    }
    cfg.otlp_endpoint = std::env::var("NEXUS_OTLP_ENDPOINT")
        .ok()
        .or_else(|| std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.proxy_url = std::env::var("HTTPS_PROXY")
        .ok()
        .or_else(|| std::env::var("https_proxy").ok())
        .or_else(|| std::env::var("HTTP_PROXY").ok())
        .or_else(|| std::env::var("http_proxy").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.e2e_session_token = std::env::var("NEXUS_E2E_SESSION_TOKEN").ok();

    let provider: Arc<dyn nexus_vault::VaultKeyProvider> = if use_file_key_anchor {
        Arc::new(FileAnchorKeyProvider::new(resolved_data.join("key_anchor"))?)
    } else {
        #[cfg(target_os = "macos")]
        {
            let keychain = MacOsDataProtectionKeychainProvider::new(
                KEYCHAIN_ACCOUNT_DEFAULT,
                None,
            );
            match keychain.probe_access() {
                Ok(()) => Arc::new(keychain),
                Err(err) if nexus_vault::is_missing_entitlement_error(&err) => {
                    let anchor_dir = resolved_data.join("key_anchor");
                    eprintln!(
                        "nexusd: macOS Data Protection Keychain entitlement unavailable ({err}); \
                         falling back to 0700/0600 FileAnchorKeyProvider at {}",
                        anchor_dir.display()
                    );
                    tracing::warn!(
                        error = %err,
                        anchor_dir = %anchor_dir.display(),
                        "macOS Data Protection Keychain entitlement missing; falling back to FileAnchorKeyProvider"
                    );
                    Arc::new(FileAnchorKeyProvider::new(anchor_dir)?)
                }
                Err(err) => return Err(err.into()),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Arc::new(FileAnchorKeyProvider::new(resolved_data.join("key_anchor"))?)
        }
    };

    let daemon = NexusDaemon::boot(cfg, provider, None).await?;
    daemon.run().await?;
    Ok(())
}

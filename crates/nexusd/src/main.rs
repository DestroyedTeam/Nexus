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
    let mut pty_shim_socket: Option<PathBuf> = None;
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
    let resolved_sock = socket_dir.unwrap_or_else(|| resolved_data.join("run"));

    let mut cfg = DaemonConfig::new(&resolved_data, &resolved_sock);
    cfg.pty_shim_socket = pty_shim_socket;
    cfg.e2e_session_token = std::env::var("NEXUS_E2E_SESSION_TOKEN").ok();

    let provider: Arc<dyn nexus_vault::VaultKeyProvider> = if use_file_key_anchor {
        Arc::new(FileAnchorKeyProvider::new(resolved_data.join("key_anchor"))?)
    } else {
        #[cfg(target_os = "macos")]
        {
            Arc::new(MacOsDataProtectionKeychainProvider::new(
                KEYCHAIN_ACCOUNT_DEFAULT,
                None,
            ))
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

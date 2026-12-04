//! Standalone `nexus-pty-shim` daemon binary holding PTY master FDs across `nexusd` hot upgrades.

use nexus_pty_shim::PtyShimServer;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use tokio::net::UnixListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut socket_path: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket_path = args.next().map(PathBuf::from);
            }
            "--version" | "-V" => {
                println!("nexus-pty-shim {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => {}
        }
    }

    let Some(sock) = socket_path else {
        println!(
            "nexus-pty-shim {} (usage: nexus-pty-shim --socket <path>)",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    };

    if let Some(parent) = sock.parent() {
        fs::create_dir_all(parent)?;
    }
    if sock.exists() {
        let _ = fs::remove_file(&sock);
    }
    let listener = UnixListener::bind(&sock)?;
    fs::set_permissions(&sock, fs::Permissions::from_mode(0o600))?;

    let server = PtyShimServer::new();
    server.serve_unix_listener(listener).await?;
    Ok(())
}

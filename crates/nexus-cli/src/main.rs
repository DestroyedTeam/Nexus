//! T3 CLI: Thin Ratatui TUI + Headless JSON CLI surface talking to nexusd via nexus-protocol.

use nexus_protocol::{ClientKind, ClientRequest, LoopbackDaemon};
use nexus_types::PROTOCOL_VERSION;

#[tokio::main]
async fn main() {
    let daemon = LoopbackDaemon::new();
    let ack = daemon
        .handle(
            "nexus-cli",
            ClientRequest::Hello {
                protocol_version: PROTOCOL_VERSION,
                client_kind: ClientKind::CliHeadless,
                client_version: env!("CARGO_PKG_VERSION").to_string(),
            },
        )
        .await
        .expect("loopback hello");
    println!("nexus-cli {} -> {:?}", env!("CARGO_PKG_VERSION"), ack);
}

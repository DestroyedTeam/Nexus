//! T1 Backend: Unified Nexus daemon serving CLI and macOS Desktop over nexus-protocol UDS.

fn main() {
    println!(
        "nexusd {} (namespace: {}, protocol v{})",
        env!("CARGO_PKG_VERSION"),
        nexus_types::APP_NAMESPACE,
        nexus_types::PROTOCOL_VERSION
    );
}

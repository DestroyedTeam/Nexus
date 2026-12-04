//! `nexus-cli` binary alias delegating 100% to `nexus_cli::run_entrypoint`.

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    nexus_cli::run_entrypoint().await
}

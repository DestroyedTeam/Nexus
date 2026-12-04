//! `nexus` primary binary entrypoint (`default-run = "nexus"`).

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    nexus_cli::run_entrypoint().await
}

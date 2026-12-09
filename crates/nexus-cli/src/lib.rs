//! `nexus-cli` (`T3`): Pure-Rust `pi`/`omp`-grade Primary-Screen Inline TUI & Headless JSON CLI
//! talking to `nexusd` over `nexus-protocol` (`nexusd-ui.sock` 9-byte multiplexed framing + `LoopbackDaemon`).
//!
//! Architectural invariant: Zero embedded Agent loop, zero LLM HTTP requests, and zero
//! local `vault.nxcfg` / Keychain decryption.

pub mod cli;
pub mod commands;
pub mod transport;
pub mod tui;

use clap::Parser;
use nexus_protocol::ClientKind;
use nexus_types::SessionId;
use std::process::ExitCode;

use cli::{Cli, Commands, SessionCommand};
use transport::{
    ConnectConfig, NexusClient, TransportError, default_agent_socket_path, default_ui_socket_path,
};

pub async fn run_entrypoint() -> ExitCode {
    let parsed = Cli::parse();
    let json_mode = parsed.json;
    match execute_cli(parsed).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if json_mode {
                let (code, message) = match &err {
                    TransportError::ServerError { code, message } => {
                        (code.as_str(), message.clone())
                    }
                    other => ("ERR_CLI_TRANSPORT", other.to_string()),
                };
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "ok": false,
                        "error": { "code": code, "message": message },
                    }))
                    .unwrap_or_default()
                );
            }
            eprintln!("nexus error: {err}");
            ExitCode::FAILURE
        }
    }
}

pub async fn run_from_env() -> Result<(), TransportError> {
    let parsed = Cli::parse();
    execute_cli(parsed).await
}

pub async fn execute_cli(cli: Cli) -> Result<(), TransportError> {
    let socket_path = cli.socket.clone().unwrap_or_else(default_ui_socket_path);
    let auto_spawn = !cli.no_auto_spawn;

    if matches!(cli.command, Some(Commands::Doctor)) {
        let report =
            commands::doctor::execute_doctor(cli.loopback, &socket_path, auto_spawn, cli.json)
                .await;
        if !report.healthy {
            return Err(TransportError::ServerError {
                code: "ERR_DOCTOR_UNHEALTHY".to_string(),
                message: report.notes.join("; "),
            });
        }
        return Ok(());
    }

    if let Some(Commands::McpServer {
        privileged_ui_socket,
        ..
    }) = cli.command
    {
        let (mcp_socket, mcp_client_kind) = if privileged_ui_socket {
            (
                cli.socket.clone().unwrap_or_else(default_ui_socket_path),
                ClientKind::CliHeadless,
            )
        } else {
            (
                cli.socket.clone().unwrap_or_else(default_agent_socket_path),
                ClientKind::ExternalMcp,
            )
        };
        let connected = NexusClient::connect(ConnectConfig {
            loopback: cli.loopback,
            socket_path: mcp_socket,
            client_kind: mcp_client_kind,
            auto_spawn,
        })
        .await
        .ok();
        return commands::mcp_server::execute_mcp_server_stdio(connected.as_ref()).await;
    }

    let is_tui_entry = match &cli.command {
        None => true,
        Some(Commands::Attach { headless, .. }) => !*headless,
        Some(Commands::Session {
            action: SessionCommand::Attach { headless, .. },
        }) => !*headless,
        _ => false,
    };

    let client_kind = if is_tui_entry {
        ClientKind::CliTui
    } else {
        ClientKind::CliHeadless
    };

    let client = NexusClient::connect(ConnectConfig {
        loopback: cli.loopback,
        socket_path,
        client_kind,
        auto_spawn,
    })
    .await?;

    let res = match &cli.command {
        None => tui::run_interactive_tui_with_mode(&client, None, cli.fullscreen).await,
        Some(Commands::Attach {
            session_id,
            headless,
            last_ledger_seq,
            last_stream_seq,
        }) => {
            if *headless {
                commands::session::execute_session_command(
                    &client,
                    &SessionCommand::Attach {
                        session_id: session_id.clone(),
                        headless: true,
                        last_ledger_seq: *last_ledger_seq,
                        last_stream_seq: *last_stream_seq,
                    },
                    cli.json,
                )
                .await
                .map(|_| ())
            } else {
                tui::run_interactive_tui_with_mode(
                    &client,
                    Some(SessionId(session_id.clone())),
                    cli.fullscreen,
                )
                .await
            }
        }
        Some(Commands::Run {
            prompt,
            project,
            permission_mode,
            session,
            model,
            output_schema,
            attach,
            wait_approval,
            idle_timeout_ms,
            reasoning_effort,
        }) => {
            commands::run::execute_run_with_options(
                &client,
                commands::run::RunCommandOptions {
                    prompt,
                    project: project.as_deref(),
                    permission_mode,
                    existing_session: session.as_deref(),
                    model: model.as_deref(),
                    output_schema: output_schema.as_deref(),
                    attachments: attach,
                    json_mode: cli.json,
                    wait_approval: *wait_approval,
                    idle_timeout_ms: *idle_timeout_ms,
                    reasoning_effort: reasoning_effort.as_deref(),
                },
            )
            .await
        }
        Some(Commands::Session { action }) => {
            if let Some(tui_sid) =
                commands::session::execute_session_command(&client, action, cli.json).await?
            {
                tui::run_interactive_tui_with_mode(&client, Some(tui_sid), cli.fullscreen).await
            } else {
                Ok(())
            }
        }
        Some(Commands::Config { action }) => {
            commands::config::execute_config_command(&client, action, cli.json).await
        }
        Some(Commands::Mcp { action }) => {
            commands::ecosystem::execute_mcp_command(&client, action, cli.json).await
        }
        Some(Commands::Skill { action }) => {
            commands::skill::execute_skill_command(&client, action, cli.json).await
        }
        Some(Commands::Computer { action }) => {
            commands::computer::execute_computer_command(&client, action, cli.json).await
        }
        Some(Commands::Plugin { action }) => {
            commands::ecosystem::execute_plugin_command(&client, action, cli.json).await
        }
        Some(Commands::Status) => commands::status::execute_status(&client, cli.json).await,
        Some(Commands::Models { action }) => commands::models::execute_models_command(&client, action, cli.json).await,
        Some(Commands::Acp { .. }) => commands::acp::execute_acp_stdio(&client).await,
        Some(Commands::McpServer { .. }) => {
            commands::mcp_server::execute_mcp_server_stdio(Some(&client)).await
        }
        Some(Commands::Doctor) => unreachable!(),
    };

    client.shutdown().await;
    res
}

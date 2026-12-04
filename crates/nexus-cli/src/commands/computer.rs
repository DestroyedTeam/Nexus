//! `nexus computer status | targets | route | call | stop` — Native Computer Use (RWI) CLI surface.

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::CommandId;

use crate::cli::ComputerCommand;
use crate::transport::{NexusClient, TransportError};

pub async fn execute_computer_command(
    client: &NexusClient,
    cmd: &ComputerCommand,
    json_mode: bool,
) -> Result<(), TransportError> {
    match cmd {
        ComputerCommand::Status => {
            let resp = client.request(ClientRequest::ComputerUseStatus).await?;
            match resp {
                ServerResponse::ComputerUseStatusReport { status } => {
                    if json_mode {
                        println!("{}", serde_json::to_string(&status).unwrap_or_default());
                    } else {
                        println!(
                            "Nexus Native Computer Use — substrate={} (DEFAULT PRIMARY)",
                            status.preferred_substrate
                        );
                        println!(
                            "  RWI Binary:       {} (found={})",
                            status.rwi_binary_path, status.rwi_binary_found
                        );
                        println!(
                            "  RWI Profile:      {} (found={})",
                            status.rwi_profile_path, status.rwi_profile_found
                        );
                        println!(
                            "  RWI Agent Daemon: running={} version={:?} tools={}",
                            status.rwi_agent_running, status.rwi_version, status.tool_count
                        );
                        println!("  Paired Devices:   {:?}", status.paired_devices);
                        println!("  Active Leases:    {:?}", status.active_leases);
                        println!(
                            "  Security & HUD:   l2_self_tamper_lock={} live_hud_default={}",
                            status.self_tamper_lock, status.live_hud_default
                        );
                        for note in &status.notes {
                            println!("  - {note}");
                        }
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        ComputerCommand::Targets { device_id } => {
            let resp = client
                .request(ClientRequest::ComputerUseTargets {
                    device_id: device_id.clone(),
                })
                .await?;
            match resp {
                ServerResponse::ComputerUseTargetsReport { substrate, targets } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "substrate": substrate,
                                "targets": targets,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("RWI Computer Use Targets (substrate={substrate}):");
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&targets).unwrap_or_default()
                        );
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        ComputerCommand::Route { prompt } => {
            let resp = client
                .request(ClientRequest::ComputerUseRoute {
                    prompt: prompt.clone(),
                })
                .await?;
            match resp {
                ServerResponse::ComputerUseRouteReport { decision } => {
                    if json_mode {
                        println!("{}", serde_json::to_string(&decision).unwrap_or_default());
                    } else {
                        println!(
                            "Computer Use Required: {} (preferred_substrate={} -> {})",
                            decision.computer_use_required,
                            decision.preferred_substrate,
                            decision.server_id
                        );
                        println!("  Matched Signals:        {:?}", decision.matched_signals);
                        println!("  Recommended RWI Tools:  {:?}", decision.recommended_tools);
                        println!(
                            "  Deprioritized Fallbacks:{:?}",
                            decision.deprioritized_fallbacks
                        );
                        println!("  Policy:                 {}", decision.policy_summary);
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        ComputerCommand::Call { tool_name, args } => {
            let parsed_args: serde_json::Value =
                serde_json::from_str(args).map_err(|e| TransportError::ServerError {
                    code: "ERR_INVALID_TOOL_ARGS_JSON".to_string(),
                    message: format!("invalid JSON for --args: {e}"),
                })?;
            let resp = client
                .request(ClientRequest::ComputerUseCall {
                    command_id: CommandId::new(),
                    session_id: None,
                    tool_name: tool_name.clone(),
                    arguments: parsed_args,
                })
                .await?;
            match resp {
                ServerResponse::ComputerUseCallResult {
                    tool_name,
                    risk_level,
                    output,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "substrate": "rwi",
                                "tool_name": tool_name,
                                "risk_level": risk_level,
                                "output": output,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("RWI Tool `{tool_name}` [{risk_level:?}]:");
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&output).unwrap_or_default()
                        );
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        ComputerCommand::Stop { reason } => {
            let resp = client
                .request(ClientRequest::ComputerUseEmergencyStop {
                    command_id: CommandId::new(),
                    reason: reason.clone(),
                })
                .await?;
            match resp {
                ServerResponse::ComputerUseStopped {
                    released_leases,
                    canceled_ops,
                    note,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "stopped",
                                "released_leases": released_leases,
                                "canceled_ops": canceled_ops,
                                "note": note,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "Emergency Stop Complete: released_leases={released_leases}, canceled_ops={canceled_ops} ({note})"
                        );
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
    }
}

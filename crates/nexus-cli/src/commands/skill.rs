//! `nexus skill list | run <skill_id> [--session <id>] [--args ...]` commands wired to
//! `ClientRequest::ListSkills` and `ClientRequest::InvokeSkill`.

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CommandId, SessionId};

use crate::cli::SkillCommand;
use crate::commands::run::derive_project_id;
use crate::transport::{NexusClient, TransportError};

pub async fn execute_skill_command(
    client: &NexusClient,
    cmd: &SkillCommand,
    json_mode: bool,
) -> Result<(), TransportError> {
    match cmd {
        SkillCommand::List => {
            let resp = client.request(ClientRequest::ListSkills).await?;
            match resp {
                ServerResponse::SkillCatalog { skills } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "count": skills.len(),
                                "skills": skills,
                            }))
                            .unwrap_or_default()
                        );
                    } else if skills.is_empty() {
                        println!("0 skills discovered.");
                    } else {
                        println!(
                            "{:<28}  {:<10}  {:<18}  DESCRIPTION",
                            "SKILL_ID", "ENABLED", "FORMAT"
                        );
                        for s in skills {
                            println!(
                                "{:<28}  {:<10}  {:<18}  {}",
                                s.id, s.enabled, s.source_format, s.description
                            );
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
        SkillCommand::Run {
            skill_id,
            session,
            args,
        } => {
            let sid = if let Some(existing) = session {
                SessionId(existing.clone())
            } else {
                let (project_id, _) = derive_project_id(None);
                match client
                    .request(ClientRequest::CreateSession {
                        command_id: CommandId::new(),
                        project_id,
                        title: format!("Skill: {skill_id}"),
                        workspace_root: None,
                        permission_mode: None,
                    })
                    .await?
                {
                    ServerResponse::SessionCreated { summary } => summary.session_id,
                    ServerResponse::Error { code, message } => {
                        return Err(TransportError::ServerError { code, message });
                    }
                    other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
                }
            };

            let resp = client
                .request(ClientRequest::InvokeSkill {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    skill_id: skill_id.clone(),
                    arguments: args.clone(),
                })
                .await?;
            match resp {
                ServerResponse::SkillInvoked {
                    skill_id,
                    name,
                    allowed_tools,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "invoked",
                                "session_id": sid,
                                "skill_id": skill_id,
                                "name": name,
                                "allowed_tools": allowed_tools,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "Invoked skill `{name}` ({skill_id}) on session {sid} (allowed_tools={:?})",
                            allowed_tools
                        );
                    }
                    Ok(())
                }
                ServerResponse::CommandApplied { .. } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "invoked",
                                "session_id": sid,
                                "skill_id": skill_id,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Invoked skill `{skill_id}` on session {sid}");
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

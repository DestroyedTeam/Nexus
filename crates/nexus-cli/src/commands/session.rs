//! `nexus session list | create | attach | fork | delegate` thin projection commands.

use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::{
    CommandId, ContextSlice, FileSpanRef, ModelRole, SessionId, SubAgentRequest, SubAgentRunId,
};

use crate::cli::SessionCommand;
use crate::commands::run::derive_project_id;
use crate::transport::{NexusClient, TransportError};

pub const MAX_CLEAN_ROOM_SLICE_TOKENS: u32 = 4_000;

pub async fn execute_session_command(
    client: &NexusClient,
    cmd: &SessionCommand,
    json_mode: bool,
) -> Result<Option<SessionId>, TransportError> {
    match cmd {
        SessionCommand::List => {
            let resp = client.request(ClientRequest::ListSessions).await?;
            match resp {
                ServerResponse::SessionList { sessions } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({ "sessions": sessions }))
                                .unwrap_or_default()
                        );
                    } else if sessions.is_empty() {
                        println!("No active sessions.");
                    } else {
                        println!(
                            "{:<30}  {:<12}  {:<8}  TITLE",
                            "SESSION_ID", "STATUS", "REV"
                        );
                        for s in sessions {
                            println!(
                                "{:<30}  {:<12?}  rev#{:<4}  {}",
                                s.session_id, s.status, s.state_rev, s.title
                            );
                        }
                    }
                    Ok(None)
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        SessionCommand::Create { title, project } => {
            let (project_id, _) = derive_project_id(project.as_deref());
            let resp = client
                .request(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id,
                    title: title.clone(),
                })
                .await?;
            match resp {
                ServerResponse::SessionCreated { summary } => {
                    if json_mode {
                        println!("{}", serde_json::to_string(&summary).unwrap_or_default());
                    } else {
                        println!(
                            "Created session {} (project={}, rev=#{}) — {}",
                            summary.session_id, summary.project_id, summary.state_rev, summary.title
                        );
                    }
                    Ok(None)
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        SessionCommand::Attach {
            session_id,
            headless,
            last_ledger_seq,
            last_stream_seq,
        } => {
            let sid = SessionId(session_id.clone());
            if *headless {
                let resp = client
                    .request(ClientRequest::AttachSession {
                        session_id: sid,
                        cursor: AttachCursor {
                            last_ledger_seq: *last_ledger_seq,
                            last_stream_seq: *last_stream_seq,
                        },
                    })
                    .await?;
                match resp {
                    ServerResponse::Attached {
                        summary,
                        missed_events,
                    } => {
                        if json_mode {
                            println!(
                                "{}",
                                serde_json::to_string(&serde_json::json!({
                                    "summary": summary,
                                    "missed_events": missed_events,
                                }))
                                .unwrap_or_default()
                            );
                        } else {
                            println!(
                                "Attached to {} (status={:?}, rev=#{}, catchup_events={})",
                                summary.session_id,
                                summary.status,
                                summary.state_rev,
                                missed_events.len()
                            );
                        }
                        Ok(None)
                    }
                    ServerResponse::Error { code, message } => {
                        Err(TransportError::ServerError { code, message })
                    }
                    other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
                }
            } else {
                Ok(Some(sid))
            }
        }
        SessionCommand::Fork {
            session_id,
            at_ledger_seq,
            title,
        } => {
            let source_sid = SessionId(session_id.clone());
            let attached = client
                .request(ClientRequest::AttachSession {
                    session_id: source_sid.clone(),
                    cursor: AttachCursor::default(),
                })
                .await?;
            let (source_summary, events) = match attached {
                ServerResponse::Attached {
                    summary,
                    missed_events,
                } => (summary, missed_events),
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            };
            let target_seq = at_ledger_seq
                .unwrap_or(source_summary.last_ledger_seq)
                .min(source_summary.last_ledger_seq);
            let replayed_count = events.iter().filter(|e| e.ledger_seq <= target_seq).count();
            let fork_title = title.clone().unwrap_or_else(|| {
                format!("{} [fork@{}#{}]", source_summary.title, source_sid, target_seq)
            });

            let created = client
                .request(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: source_summary.project_id.clone(),
                    title: fork_title,
                })
                .await?;
            match created {
                ServerResponse::SessionCreated { summary } => {
                    let payload = serde_json::json!({
                        "forked_from": source_sid,
                        "at_ledger_seq": target_seq,
                        "replayed_events": replayed_count,
                        "new_session": summary,
                    });
                    if json_mode {
                        println!("{}", serde_json::to_string(&payload).unwrap_or_default());
                    } else {
                        println!(
                            "Forked {} @ ledger#{} -> {} ({})",
                            source_sid, target_seq, summary.session_id, summary.title
                        );
                    }
                    Ok(None)
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        SessionCommand::Delegate {
            session_id,
            objective,
            role,
            facts,
            files,
            max_tokens,
        } => {
            if *max_tokens == 0 || *max_tokens > MAX_CLEAN_ROOM_SLICE_TOKENS {
                return Err(TransportError::ServerError {
                    code: "ERR_CONTEXT_SLICE_BUDGET_EXCEEDED".to_string(),
                    message: format!(
                        "Clean-Room SubAgent ContextSlice max_input_tokens ({max_tokens}) must be within 1..={MAX_CLEAN_ROOM_SLICE_TOKENS}"
                    ),
                });
            }
            let parsed_role = parse_model_role(role)?;
            let mut file_refs = Vec::with_capacity(files.len());
            for spec in files {
                file_refs.push(parse_file_span(spec)?);
            }
            let slice = ContextSlice {
                objective: objective.clone(),
                explicit_facts: facts.clone(),
                file_refs,
                memory_snippets: Vec::new(),
                max_input_tokens: *max_tokens,
            };
            let sub_req = SubAgentRequest {
                run_id: SubAgentRunId::new(),
                parent_session_id: SessionId(session_id.clone()),
                role: parsed_role,
                context_slice: slice,
                allowed_tools: vec!["fs_read".to_string(), "code_intel".to_string()],
                write_paths: Vec::new(),
                token_budget: *max_tokens,
                timeout_ms: 60_000,
                output_schema: None,
            };

            let attached = client
                .request(ClientRequest::AttachSession {
                    session_id: sub_req.parent_session_id.clone(),
                    cursor: AttachCursor::default(),
                })
                .await?;
            let state_rev = match attached {
                ServerResponse::Attached { summary, .. } => summary.state_rev,
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            };

            let serialized_req = serde_json::to_string(&sub_req)
                .map_err(nexus_protocol::ProtocolError::Serde)?;
            let dispatch = client
                .request(ClientRequest::SubmitPrompt {
                    command_id: CommandId::new(),
                    session_id: sub_req.parent_session_id.clone(),
                    expected_state_rev: state_rev,
                    prompt: format!("@subagent/dispatch {serialized_req}"),
                })
                .await?;

            let new_rev = match dispatch {
                ServerResponse::CommandApplied { new_state_rev, .. } => new_state_rev,
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            };

            let out = serde_json::json!({
                "status": "dispatched",
                "new_state_rev": new_rev,
                "subagent_request": sub_req,
            });
            if json_mode {
                println!("{}", serde_json::to_string(&out).unwrap_or_default());
            } else {
                println!(
                    "Dispatched Clean-Room SubAgent {} (role={:?}, slice<={} tok, rev=#{})",
                    sub_req.run_id, sub_req.role, sub_req.token_budget, new_rev
                );
            }
            Ok(None)
        }
    }
}

pub fn parse_model_role(raw: &str) -> Result<ModelRole, TransportError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "primary" | "session_primary" => Ok(ModelRole::SessionPrimary),
        "explore" | "subagent_explore" => Ok(ModelRole::SubagentExplore),
        "implement" | "subagent_implement" => Ok(ModelRole::SubagentImplement),
        "review" | "subagent_review" => Ok(ModelRole::SubagentReview),
        "utility" | "background_utility" => Ok(ModelRole::BackgroundUtility),
        other => Err(TransportError::ServerError {
            code: "ERR_INVALID_MODEL_ROLE".to_string(),
            message: format!(
                "unknown model role `{other}` (expected: session_primary | subagent_explore | subagent_implement | subagent_review | background_utility)"
            ),
        }),
    }
}

pub fn parse_file_span(spec: &str) -> Result<FileSpanRef, TransportError> {
    if let Some((path, range)) = spec.rsplit_once(':')
        && let Some((start_s, end_s)) = range.split_once('-')
        && let (Ok(s), Ok(e)) = (start_s.parse::<u32>(), end_s.parse::<u32>())
    {
        if s == 0 || s > e {
            return Err(TransportError::ServerError {
                code: "ERR_INVALID_FILE_SPAN".to_string(),
                message: format!(
                    "invalid file line span `{spec}`: start_line ({s}) must be >= 1 and <= end_line ({e})"
                ),
            });
        }
        return Ok(FileSpanRef {
            path: path.to_string(),
            start_line: Some(s),
            end_line: Some(e),
        });
    }
    Ok(FileSpanRef {
        path: spec.to_string(),
        start_line: None,
        end_line: None,
    })
}

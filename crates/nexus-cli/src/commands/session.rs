//! `nexus session list | create | attach | fork | delegate | search | rename | export` thin projection commands.

use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::{
    CommandId, ContextSlice, FileSpanRef, ModelRole, SessionId, SubAgentRequest, SubAgentRunId,
};

use crate::cli::SessionCommand;
use crate::commands::run::derive_project_id;
use crate::transport::{NexusClient, TransportError};

pub const MAX_CLEAN_ROOM_SLICE_TOKENS: u32 = 4_000;

pub fn format_local_timestamp_ms(timestamp_ms: i64) -> String {
    if timestamp_ms <= 0 {
        return "-".to_string();
    }
    let seconds = timestamp_ms / 1_000;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `localtime_r` initializes the provided tm on success.
    let ok = unsafe { libc::localtime_r(&seconds, tm.as_mut_ptr()) };
    if ok.is_null() {
        return "-".to_string();
    }
    // SAFETY: localtime_r returned a non-null pointer to the initialized value.
    let tm = unsafe { tm.assume_init() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

fn format_btw_guidance(guidance: &str) -> String {
    format!("[User Annotation] {guidance}")
}

pub async fn execute_session_command(
    client: &NexusClient,
    cmd: &SessionCommand,
    json_mode: bool,
) -> Result<Option<SessionId>, TransportError> {
    match cmd {
        SessionCommand::List => {
            let resp = client.request(ClientRequest::ListSessions).await?;
            match resp {
                ServerResponse::SessionList { mut sessions } => {
                    sessions.sort_by(|a, b| {
                        b.updated_at_ms
                            .cmp(&a.updated_at_ms)
                            .then_with(|| b.session_id.0.cmp(&a.session_id.0))
                    });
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
                            "{:<30}  {:<12}  {:<8}  {:<16}  TITLE",
                            "SESSION_ID", "STATUS", "REV", "RECENT_ACTIVITY"
                        );
                        for s in sessions {
                            println!(
                                "{:<30}  {:<12?}  rev#{:<4}  {:<16}  {}",
                                s.session_id,
                                s.status,
                                s.state_rev,
                                format_local_timestamp_ms(s.updated_at_ms),
                                s.title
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
                    workspace_root: None,
                    permission_mode: None,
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
            at_seq,
            title,
        } => {
            let source_sid = SessionId(session_id.clone());
            let forked = client
                .request(ClientRequest::ForkSession {
                    command_id: CommandId::new(),
                    parent_session_id: source_sid.clone(),
                    at_ledger_seq: *at_seq,
                    title: title.clone(),
                    target_project_id: None,
                    target_section_id: None,
                })
                .await?;
            match forked {
                ServerResponse::SessionForked { summary, meta } => {
                    let replayed_count = match client
                        .request(ClientRequest::AttachSession {
                            session_id: summary.session_id.clone(),
                            cursor: AttachCursor::default(),
                        })
                        .await
                    {
                        Ok(ServerResponse::Attached { missed_events, .. }) => missed_events.len(),
                        _ => summary.last_ledger_seq as usize,
                    };
                    let target_seq = meta
                        .forked_from_ledger_seq
                        .or(*at_seq)
                        .unwrap_or(summary.last_ledger_seq);
                    let payload = serde_json::json!({
                        "forked_from": source_sid,
                        "at_ledger_seq": target_seq,
                        "replayed_events": replayed_count,
                        "new_session": summary,
                        "meta": meta,
                    });
                    if json_mode {
                        println!("{}", serde_json::to_string(&payload).unwrap_or_default());
                    } else {
                        println!(
                            "Forked {} @ ledger#{} ({} events) -> {} ({})",
                            source_sid, target_seq, replayed_count, summary.session_id, summary.title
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

            let dispatch = client
                .request(ClientRequest::DispatchSubAgent {
                    command_id: CommandId::new(),
                    request: sub_req.clone(),
                })
                .await?;

            let (run_id, backend_status) = match dispatch {
                ServerResponse::SubAgentDispatched { run_id, status } => (run_id, status),
                ServerResponse::CommandApplied { .. } => {
                    (sub_req.run_id.clone(), "dispatched".to_string())
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            };

            let out = serde_json::json!({
                "status": "dispatched",
                "backend_status": backend_status,
                "run_id": run_id,
                "subagent_request": sub_req,
            });
            if json_mode {
                println!("{}", serde_json::to_string(&out).unwrap_or_default());
            } else {
                println!(
                    "Dispatched Clean-Room SubAgent {} (role={:?}, slice<={} tok, status={})",
                    run_id, sub_req.role, sub_req.token_budget, backend_status
                );
            }
            Ok(None)
        }
        SessionCommand::Steer {
            session_id,
            guidance,
            btw,
            weight,
        } => {
            let (guidance, effective_weight) = if *btw {
                (
                    format_btw_guidance(guidance),
                    Some(weight.unwrap_or(1.8)),
                )
            } else {
                (guidance.clone(), *weight)
            };
            let sid = SessionId(session_id.clone());
            let resp = client
                .request(ClientRequest::SteerTurn {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    guidance: guidance.clone(),
                    weight: effective_weight,
                })
                .await?;
            match resp {
                ServerResponse::CommandApplied { new_state_rev, .. } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "steered",
                                "session_id": sid,
                                "guidance": guidance,
                                "weight": effective_weight,
                                "new_state_rev": new_state_rev,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "Steered {} (weight={:?}, rev#{new_state_rev}): {}",
                            sid, effective_weight, guidance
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
        SessionCommand::Queue { session_id, prompt } => {
            let sid = SessionId(session_id.clone());
            let resp = client
                .request(ClientRequest::QueuePrompt {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    prompt: prompt.clone(),
                    attachments: Vec::new(),
                })
                .await?;
            match resp {
                ServerResponse::CommandApplied { new_state_rev, .. } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "queued",
                                "session_id": sid,
                                "prompt": prompt,
                                "new_state_rev": new_state_rev,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Queued prompt for {} (rev#{new_state_rev})", sid);
                    }
                    Ok(None)
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        SessionCommand::Search { query, limit } => {
            let resp = client
                .request(ClientRequest::SearchSessions {
                    query: query.clone(),
                    limit: *limit,
                })
                .await?;
            match resp {
                ServerResponse::SessionSearchResults { hits } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "query": query,
                                "hits": hits,
                            }))
                            .unwrap_or_default()
                        );
                    } else if hits.is_empty() {
                        println!("No sessions matched `{query}`.");
                    } else {
                        for hit in hits {
                            println!(
                                "{} [seq#{:<4} score={:.2}] {} — {}",
                                hit.session_id,
                                hit.ledger_seq,
                                hit.score,
                                hit.title,
                                hit.snippet.replace('\n', " ")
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
        SessionCommand::Rename { session_id, title } => {
            let sid = SessionId(session_id.clone());
            let resp = client
                .request(ClientRequest::RenameSession {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    title: title.clone(),
                })
                .await?;
            match resp {
                ServerResponse::CommandApplied { new_state_rev, .. } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "renamed",
                                "session_id": sid,
                                "title": title,
                                "new_state_rev": new_state_rev,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Renamed {} -> {} (rev#{new_state_rev})", sid, title);
                    }
                    Ok(None)
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        SessionCommand::Export { session_id, format } => {
            let sid = SessionId(session_id.clone());
            let fmt = format.trim().to_ascii_lowercase();
            if !matches!(fmt.as_str(), "markdown" | "md" | "json") {
                return Err(TransportError::ServerError {
                    code: "ERR_INVALID_EXPORT_FORMAT".to_string(),
                    message: format!(
                        "unsupported export format `{format}` (expected: markdown | json)"
                    ),
                });
            }
            let normalized_fmt = if fmt == "md" { "markdown".to_string() } else { fmt };
            let resp = client
                .request(ClientRequest::ExportSession {
                    session_id: sid.clone(),
                    format: normalized_fmt,
                })
                .await?;
            match resp {
                ServerResponse::SessionExported {
                    session_id,
                    format,
                    content,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "session_id": session_id,
                                "format": format,
                                "content": content,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("{content}");
                    }
                    Ok(None)
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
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

#[cfg(test)]
mod tests {
    use super::format_btw_guidance;

    #[test]
    fn btw_guidance_uses_clean_english_annotation_framing() {
        let formatted = format_btw_guidance("tighten the answer");
        assert_eq!(formatted, "[User Annotation] tighten the answer");
        assert!(!formatted.contains('用'));
    }
}

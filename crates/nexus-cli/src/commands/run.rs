//! Headless `nexus run <prompt> [--json] [--project <path>]` streaming command.

use nexus_protocol::{AttachCursor, ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CommandId, ProjectId, SessionId};
use serde::Serialize;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::transport::{ClientStreamItem, NexusClient, TokenLane, TransportError};

#[derive(Debug, Serialize)]
pub struct RunStreamEnvelope {
    pub seq: u64,
    pub session_id: String,
    pub kind: String,
    pub state_rev: Option<u64>,
    pub ledger_seq: Option<u64>,
    pub stream_seq: Option<u64>,
    pub data: serde_json::Value,
}

pub fn derive_project_id(project: Option<&Path>) -> (ProjectId, String) {
    let raw = project
        .map(|p| {
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(p)
            }
        })
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let normalized = std::fs::canonicalize(&raw).unwrap_or(raw);
    let display = normalized.display().to_string();
    let digest = blake3::hash(display.as_bytes()).to_hex();
    (ProjectId(format!("prj_{}", &digest[..16])), display)
}

pub async fn execute_run(
    client: &NexusClient,
    prompt: &str,
    project: Option<&Path>,
    existing_session: Option<&str>,
    json_mode: bool,
    wait_approval: bool,
    idle_timeout_ms: u64,
) -> Result<(), TransportError> {
    let mut rx = client.subscribe();
    let mut out_seq = 0u64;

    let (project_id, project_display) = derive_project_id(project);

    let (session_id, mut state_rev, baseline_ledger_seq) = if let Some(sid_raw) = existing_session {
        let sid = SessionId(sid_raw.to_string());
        match client
            .request(ClientRequest::AttachSession {
                session_id: sid.clone(),
                cursor: AttachCursor::default(),
            })
            .await?
        {
            ServerResponse::Attached { summary, .. } => {
                while rx.try_recv().is_ok() {}
                (sid, summary.state_rev, summary.last_ledger_seq)
            }
            ServerResponse::Error { code, message } => {
                return Err(TransportError::ServerError { code, message });
            }
            other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
        }
    } else {
        let clean_title = crate::tui::text_width::truncate_to_cols(
            &prompt.replace(['\r', '\n', '\t'], " "),
            48,
            "…",
        );
        let created = client
            .request(ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: project_id.clone(),
                title: clean_title,
            })
            .await?;
        let summary = match created {
            ServerResponse::SessionCreated { summary } => summary,
            ServerResponse::Error { code, message } => {
                return Err(TransportError::ServerError { code, message });
            }
            other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
        };
        let _ = client
            .request(ClientRequest::AttachSession {
                session_id: summary.session_id.clone(),
                cursor: AttachCursor {
                    last_ledger_seq: summary.last_ledger_seq,
                    last_stream_seq: summary.last_stream_seq,
                },
            })
            .await?;
        (summary.session_id, summary.state_rev, 0)
    };

    emit_event(
        &mut out_seq,
        &session_id,
        json_mode,
        "run_started",
        Some(state_rev),
        None,
        None,
        serde_json::json!({
            "project_id": project_id,
            "project_path": project_display,
            "loopback": client.is_loopback(),
        }),
    );

    let submit = client
        .request(ClientRequest::SubmitPrompt {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            expected_state_rev: state_rev,
            prompt: prompt.to_string(),
        })
        .await?;

    match submit {
        ServerResponse::CommandApplied { new_state_rev, .. } => {
            state_rev = new_state_rev;
        }
        ServerResponse::Error { code, message } => {
            return Err(TransportError::ServerError { code, message });
        }
        other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
    }

    let idle_budget = if client.is_loopback() && !wait_approval {
        Duration::from_millis(40)
    } else {
        Duration::from_millis(idle_timeout_ms.max(25))
    };

    let mut saw_prompt_commit = false;
    let mut awaiting_approval = false;

    loop {
        match tokio::time::timeout(idle_budget, rx.recv()).await {
            Ok(Ok(item)) => match item {
                ClientStreamItem::Semantic(ev)
                    if ev.session_id == session_id && ev.ledger_seq > baseline_ledger_seq =>
                {
                    state_rev = ev.state_rev;
                    match &ev.payload {
                        SemanticEventPayload::SessionCreated { title } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                json_mode,
                                "session_created",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({ "title": title }),
                            );
                        }
                        SemanticEventPayload::UserPromptCommitted { prompt } => {
                            saw_prompt_commit = true;
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                json_mode,
                                "user_prompt_committed",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({ "prompt": prompt }),
                            );
                        }
                        SemanticEventPayload::ApprovalPending { request } => {
                            awaiting_approval = true;
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                json_mode,
                                "approval_pending",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::to_value(request).unwrap_or_default(),
                            );
                            if !wait_approval {
                                break;
                            }
                        }
                        SemanticEventPayload::ApprovalResolved {
                            approval_id,
                            decision,
                            resolved_by,
                        } => {
                            awaiting_approval = false;
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                json_mode,
                                "approval_resolved",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({
                                    "approval_id": approval_id,
                                    "decision": decision,
                                    "resolved_by": resolved_by,
                                }),
                            );
                        }
                        SemanticEventPayload::TurnCompleted { summary } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                json_mode,
                                "turn_completed",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({ "summary": summary }),
                            );
                            return Ok(());
                        }
                        other => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                json_mode,
                                "semantic_v2",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::to_value(&other).unwrap_or(serde_json::Value::Null),
                            );
                        }
                    }
                }
                ClientStreamItem::TokenDelta(tok)
                    if tok
                        .session_id
                        .as_ref()
                        .is_none_or(|sid| sid == &session_id) =>
                {
                    if json_mode {
                        emit_event(
                            &mut out_seq,
                            &session_id,
                            true,
                            "token_delta",
                            Some(state_rev),
                            None,
                            Some(tok.stream_seq),
                            serde_json::json!({
                                "lane": tok.lane,
                                "delta": tok.delta,
                            }),
                        );
                    } else {
                        match tok.lane {
                            TokenLane::Reasoning => eprint!("{}", tok.delta),
                            TokenLane::Assistant => print!("{}", tok.delta),
                        }
                        let _ = io::stdout().flush();
                    }
                }
                ClientStreamItem::PtyOutput(pty)
                    if pty
                        .session_id
                        .as_ref()
                        .is_none_or(|sid| sid == &session_id) =>
                {
                    let text = String::from_utf8_lossy(&pty.data).into_owned();
                    emit_event(
                        &mut out_seq,
                        &session_id,
                        json_mode,
                        "pty_output",
                        Some(state_rev),
                        None,
                        Some(pty.stream_seq),
                        serde_json::json!({
                            "channel_id": pty.channel_id,
                            "text": text,
                        }),
                    );
                }
                ClientStreamItem::ConnectionChanged(
                    crate::transport::ConnectionStatus::Disconnected { reason },
                ) => {
                    return Err(TransportError::Disconnected(reason));
                }
                _ => {}
            },
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped))) => {
                emit_event(
                    &mut out_seq,
                    &session_id,
                    json_mode,
                    "stream_lag_recovered",
                    Some(state_rev),
                    None,
                    None,
                    serde_json::json!({ "skipped": skipped }),
                );
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                return Err(TransportError::Disconnected(
                    "event stream closed unexpectedly".into(),
                ));
            }
            Err(_) => {
                if awaiting_approval && wait_approval {
                    return Err(TransportError::ServerError {
                        code: "ERR_APPROVAL_WAIT_TIMEOUT".to_string(),
                        message: "timed out waiting for L1 approval resolution".to_string(),
                    });
                }
                break;
            }
        }
    }

    if !saw_prompt_commit {
        emit_event(
            &mut out_seq,
            &session_id,
            json_mode,
            "user_prompt_committed",
            Some(state_rev),
            None,
            None,
            serde_json::json!({ "prompt": prompt }),
        );
    }

    emit_event(
        &mut out_seq,
        &session_id,
        json_mode,
        "stream_settled",
        Some(state_rev),
        None,
        None,
        serde_json::json!({
            "status": if awaiting_approval { "awaiting_approval" } else { "ok" }
        }),
    );

    if !json_mode {
        println!();
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_event(
    seq: &mut u64,
    session_id: &SessionId,
    json_mode: bool,
    kind: &str,
    state_rev: Option<u64>,
    ledger_seq: Option<u64>,
    stream_seq: Option<u64>,
    data: serde_json::Value,
) {
    *seq += 1;
    if json_mode {
        let env = RunStreamEnvelope {
            seq: *seq,
            session_id: session_id.to_string(),
            kind: kind.to_string(),
            state_rev,
            ledger_seq,
            stream_seq,
            data,
        };
        if let Ok(line) = serde_json::to_string(&env) {
            println!("{line}");
            let _ = io::stdout().flush();
        }
    } else {
        match kind {
            "run_started" => {
                println!("[nexus] session={} started (rev={:?})", session_id, state_rev);
            }
            "user_prompt_committed" => {
                println!("[nexus] prompt committed (ledger_seq={:?})", ledger_seq);
            }
            "approval_pending" => {
                let title = data.get("title").and_then(|v| v.as_str()).unwrap_or("L1 Gate");
                let summary = data.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                println!("[nexus] L1 Approval Pending: {title} — {summary}");
            }
            "approval_resolved" => {
                let by = data
                    .get("resolved_by")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Nexus.app");
                let dec = data.get("decision").and_then(|v| v.as_str()).unwrap_or("approve_once");
                if dec == "deny" {
                    println!("✗ Denied on {by}");
                } else {
                    println!("✓ Approved on {by}");
                }
            }
            "turn_completed" => {
                let summary = data.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                if !summary.is_empty() {
                    println!("{summary}");
                }
            }
            _ => {}
        }
    }
}

//! Headless `nexus run <prompt> [--json] [--project <path>] [--output-schema <path-or-json>]`
//! streaming command with automatic piped `stdin` detection (`!std::io::stdin().is_terminal()`)
//! and `ClientRequest::SubmitPromptRich` dispatch.

use nexus_protocol::{AttachCursor, ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CommandId, PermissionMode, ProjectId, PromptAttachment, SessionId};
use serde::Serialize;
use std::io::{self, IsTerminal, Read, Write};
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

pub struct RunCommandOptions<'a> {
    pub prompt: &'a str,
    pub project: Option<&'a Path>,
    pub permission_mode: &'a str,
    pub existing_session: Option<&'a str>,
    /// Optional session-scoped model identifier, applied before submitting the prompt.
    pub model: Option<&'a str>,
    pub output_schema: Option<&'a str>,
    pub attachments: &'a [PathBuf],
    pub json_mode: bool,
    pub wait_approval: bool,
    pub idle_timeout_ms: u64,
    /// Optional session-scoped reasoning effort, applied via `SetSessionModelOptions`
    /// after the session is created/attached and before the prompt is submitted.
    pub reasoning_effort: Option<&'a str>,
    /// Skip reading piped stdin even when stdin is not a terminal.
    pub no_stdin: bool,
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

/// Parses `--output-schema <path-or-json>` from either an existing JSON file or inline JSON text.
pub fn parse_output_schema(raw: &str) -> Result<serde_json::Value, TransportError> {
    let trimmed = raw.trim();
    let content = if Path::new(trimmed).is_file() {
        std::fs::read_to_string(trimmed).map_err(TransportError::Io)?
    } else {
        trimmed.to_string()
    };
    serde_json::from_str(&content).map_err(|e| TransportError::ServerError {
        code: "ERR_INVALID_OUTPUT_SCHEMA".to_string(),
        message: format!("invalid JSON Schema for --output-schema: {e}"),
    })
}

pub fn load_prompt_attachments(paths: &[PathBuf]) -> Result<Vec<PromptAttachment>, TransportError> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        if !path.is_file() {
            return Err(TransportError::ServerError {
                code: "ERR_ATTACHMENT_NOT_FOUND".to_string(),
                message: format!("attachment file not found: {}", path.display()),
            });
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".to_string());
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let (kind, mime_type) = match ext.as_str() {
            "png" => ("image", "image/png"),
            "jpg" | "jpeg" => ("image", "image/jpeg"),
            "webp" => ("image", "image/webp"),
            "gif" => ("image", "image/gif"),
            "json" => ("file", "application/json"),
            "md" => ("file", "text/markdown"),
            _ => ("file", "text/plain"),
        };
        let canonical_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        out.push(PromptAttachment {
            kind: kind.to_string(),
            name,
            mime_type: mime_type.to_string(),
            data_base64: None,
            file_path: Some(canonical_path.display().to_string()),
        });
    }
    Ok(out)
}

/// Detects piped `stdin` (`!std::io::stdin().is_terminal()`) safely without hanging on `/dev/null`
/// and without dropping slow real pipes (`S_IFIFO` / `S_IFREG`).
fn read_piped_stdin_if_present(prompt_was_empty: bool, no_stdin: bool) -> io::Result<Option<String>> {
    if no_stdin || io::stdin().is_terminal() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(libc::STDIN_FILENO, &mut st) } != 0 {
            return Ok(None);
        }
        let mode_type = st.st_mode & libc::S_IFMT;
        // Skip `/dev/null` and character devices (`S_IFCHR`); only read regular files, pipes, or sockets.
        if mode_type != libc::S_IFIFO && mode_type != libc::S_IFREG && mode_type != libc::S_IFSOCK {
            return Ok(None);
        }
        // Only poll for sockets (which may be inherited non-EOF daemon/test FDs); real pipes
        // (`S_IFIFO`) and regular files (`S_IFREG`) are read cleanly until EOF so slow producers
        // (e.g. `git diff | nexus run "review"`) are never silently dropped after 25ms.
        if mode_type == libc::S_IFSOCK {
            let mut pfd = libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            };
            let wait_ms = if prompt_was_empty { 250 } else { 50 };
            let ready = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
            if ready <= 0 || (pfd.revents & (libc::POLLIN | libc::POLLHUP)) == 0 {
                return Ok(None);
            }
        }
    }
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    if buf.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(buf))
    }
}

pub fn combine_prompt_and_stdin(prompt: &str, piped_stdin: Option<&str>) -> String {
    let p = prompt.trim();
    match piped_stdin.map(str::trim).filter(|s| !s.is_empty()) {
        None => p.to_string(),
        Some(stdin_txt) if p.is_empty() || p == "-" => stdin_txt.to_string(),
        Some(stdin_txt) => format!("<stdin>\n{stdin_txt}\n</stdin>\n\n{p}"),
    }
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
    execute_run_with_options(
        client,
        RunCommandOptions {
            prompt,
            project,
            permission_mode: "ask",
            existing_session,
            model: None,
            output_schema: None,
            attachments: &[],
            json_mode,
            wait_approval,
            idle_timeout_ms,
            reasoning_effort: None,
            no_stdin: false,
        },
    )
    .await
}

pub async fn execute_run_with_options(
    client: &NexusClient,
    opts: RunCommandOptions<'_>,
) -> Result<(), TransportError> {
    let parsed_schema = match opts.output_schema {
        Some(raw) => Some(parse_output_schema(raw)?),
        None => None,
    };
    let parsed_attachments = load_prompt_attachments(opts.attachments)?;
    let piped_stdin =
        read_piped_stdin_if_present(opts.prompt.trim().is_empty(), opts.no_stdin)?;
    let effective_prompt = combine_prompt_and_stdin(opts.prompt, piped_stdin.as_deref());

    if effective_prompt.trim().is_empty() {
        return Err(TransportError::ServerError {
            code: "ERR_EMPTY_PROMPT".to_string(),
            message: "prompt must not be empty (pass `<prompt>` or pipe input via stdin)"
                .to_string(),
        });
    }

    let use_rich_submit =
        parsed_schema.is_some() || !parsed_attachments.is_empty() || piped_stdin.is_some();

    let mut rx = client.subscribe();
    let mut out_seq = 0u64;

    let (project_id, project_display) = derive_project_id(opts.project);
    let permission_mode = match opts.permission_mode {
        "ask" => PermissionMode::Ask,
        "plan" => PermissionMode::Plan,
        "auto-edit" => PermissionMode::AutoEdit,
        "full-access" => PermissionMode::FullAccess,
        _ => {
            return Err(TransportError::ServerError {
                code: "ERR_INVALID_PERMISSION_MODE".into(),
                message: "permission mode must be ask, plan, auto-edit, or full-access".into(),
            });
        }
    };

    let (session_id, mut state_rev, mut baseline_ledger_seq) =
        if let Some(sid_raw) = opts.existing_session {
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
                    let mut rev = summary.state_rev;
                    let mut ledger_seq = summary.last_ledger_seq;
                    // Apply requested `--permission-mode` on existing sessions too.
                    if opts.permission_mode != "ask"
                        && let Ok(resp) = client
                            .request(ClientRequest::SetSessionPermissionMode {
                                command_id: CommandId::new(),
                                session_id: sid.clone(),
                                mode: permission_mode,
                            })
                            .await
                    {
                        match resp {
                            ServerResponse::CommandApplied { new_state_rev, .. } => {
                                rev = new_state_rev;
                                while let Ok(evt) = rx.try_recv() {
                                    if let ClientStreamItem::Semantic(event) = evt {
                                        ledger_seq = ledger_seq.max(event.ledger_seq);
                                    }
                                }
                            }
                            ServerResponse::Error { code, message } => {
                                return Err(TransportError::ServerError { code, message });
                            }
                            _ => {}
                        }
                    }
                    (sid, rev, ledger_seq)
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        } else {
            let clean_title = crate::tui::text_width::truncate_to_cols(
                &effective_prompt.replace(['\r', '\n', '\t'], " "),
                48,
                "…",
            );
            let created = client
                .request(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: project_id.clone(),
                    title: clean_title,
                    workspace_root: Some(PathBuf::from(&project_display)),
                    permission_mode: Some(permission_mode),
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

    if !opts.wait_approval {
        // Inform `nexusd` this session is running headlessly so `ask_user_question` fast-fails
        // instead of waiting for interactive input. Bounded timeout keeps minimal mock servers
        // (which ignore unknown RPCs) snappy.
        let _ = tokio::time::timeout(
            Duration::from_millis(250),
            client.request(ClientRequest::MarkSessionHeadless {
                session_id: session_id.clone(),
                headless: true,
            }),
        )
        .await;
    }

    if let Some(effort) = opts.reasoning_effort {
        match client
            .request(ClientRequest::SetSessionModelOptions {
                session_id: session_id.clone(),
                options: nexus_types::ModelRuntimeOptions {
                    reasoning_effort: Some(effort.to_string()),
                    ..Default::default()
                },
            })
            .await?
        {
            ServerResponse::SessionModelOptionsSet { .. } => {}
            ServerResponse::Error { code, message } => {
                return Err(TransportError::ServerError { code, message });
            }
            other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
        }
    }

    if let Some(model) = opts.model.filter(|model| !model.trim().is_empty()) {
        match client
            .request(ClientRequest::SwitchSessionModel {
                command_id: CommandId::new(),
                session_id: session_id.clone(),
                model_id: model.to_string(),
                reasoning_effort: opts.reasoning_effort.map(str::to_string),
            })
            .await?
        {
            ServerResponse::CommandApplied { new_state_rev, .. } => {
                state_rev = new_state_rev;
            }
            ServerResponse::SessionModelSwitchedReport { .. }
            | ServerResponse::SessionModelOptionsSet { .. } => {
                // `SwitchSessionModel` commits a ledger event and bumps `state_rev` on live
                // `nexusd`; re-attach to refresh the exact CAS `state_rev` before submitting.
                match client
                    .request(ClientRequest::AttachSession {
                        session_id: session_id.clone(),
                        cursor: AttachCursor::default(),
                    })
                    .await?
                {
                    ServerResponse::Attached { summary, .. } => {
                        while rx.try_recv().is_ok() {}
                        state_rev = summary.state_rev;
                        baseline_ledger_seq = summary.last_ledger_seq;
                    }
                    ServerResponse::Error { code, message } => {
                        return Err(TransportError::ServerError { code, message });
                    }
                    other => {
                        return Err(TransportError::UnexpectedResponse(format!(
                            "re-attach after model switch: {other:?}"
                        )));
                    }
                }
            }
            ServerResponse::Error { code, message } => {
                return Err(TransportError::ServerError { code, message });
            }
            other => return Err(TransportError::UnexpectedResponse(format!("model switch: {other:?}"))),
        }
    }

    emit_event(
        &mut out_seq,
        &session_id,
        opts.json_mode,
        "run_started",
        Some(state_rev),
        None,
        None,
        serde_json::json!({
            "project_id": project_id,
            "project_path": project_display,
            "loopback": client.is_loopback(),
            "rich_submit": use_rich_submit,
            "has_output_schema": parsed_schema.is_some(),
            "stdin_piped": piped_stdin.is_some(),
        }),
    );

    let submit_req = if use_rich_submit {
        ClientRequest::SubmitPromptRich {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            expected_state_rev: state_rev,
            prompt: effective_prompt.clone(),
            attachments: parsed_attachments,
            output_schema: parsed_schema,
        }
    } else {
        ClientRequest::SubmitPrompt {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            expected_state_rev: state_rev,
            prompt: effective_prompt.clone(),
        }
    };

    let submit = client.request(submit_req).await?;
    match submit {
        ServerResponse::CommandApplied { new_state_rev, .. } => {
            state_rev = new_state_rev;
        }
        ServerResponse::Error { code, message } => {
            return Err(TransportError::ServerError { code, message });
        }
        other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
    }

    let idle_budget = if client.is_loopback() {
        Duration::from_millis(40)
    } else {
        Duration::from_millis(opts.idle_timeout_ms.max(25))
    };

    let mut saw_prompt_commit = false;
    let mut saw_terminal_event = false;
    let mut awaiting_approval = false;
    let mut final_usage = serde_json::Value::Null;
    let mut saw_assistant_delta = false;
    let mut last_delta_ended_with_newline = false;

    loop {
        match tokio::time::timeout(idle_budget, rx.recv()).await {
            Ok(Ok(item)) => match item {
                ClientStreamItem::Semantic(ev)
                    if matches!(ev.payload, SemanticEventPayload::StreamLagged { .. })
                        && (ev.session_id == session_id || ev.session_id.0.is_empty()) =>
                {
                    if let SemanticEventPayload::StreamLagged { skipped } = ev.payload {
                        emit_event(
                            &mut out_seq,
                            &session_id,
                            opts.json_mode,
                            "stream_lagged",
                            Some(state_rev),
                            None,
                            None,
                            serde_json::json!({ "skipped": skipped }),
                        );
                        if let Ok(ServerResponse::Attached {
                            summary: fresh,
                            missed_events,
                        }) = client
                            .request(ClientRequest::AttachSession {
                                session_id: session_id.clone(),
                                cursor: AttachCursor {
                                    last_ledger_seq: baseline_ledger_seq,
                                    last_stream_seq: 0,
                                },
                            })
                            .await
                        {
                            state_rev = fresh.state_rev;
                            for missed in missed_events {
                                if missed.ledger_seq <= baseline_ledger_seq {
                                    continue;
                                }
                                baseline_ledger_seq = baseline_ledger_seq.max(missed.ledger_seq);
                                match missed.payload {
                                    SemanticEventPayload::TurnCompleted { summary, .. } => {
                                        emit_event(
                                            &mut out_seq,
                                            &session_id,
                                            opts.json_mode,
                                            "turn_completed",
                                            Some(missed.state_rev),
                                            Some(missed.ledger_seq),
                                            None,
                                            serde_json::json!({ "summary": summary }),
                                        );
                                        emit_event(
                                            &mut out_seq,
                                            &session_id,
                                            opts.json_mode,
                                            "stream_settled",
                                            Some(missed.state_rev),
                                            None,
                                            None,
                                            serde_json::json!({ "status": "ok" }),
                                        );
                                        return Ok(());
                                    }
                                    SemanticEventPayload::TurnFailed {
                                        code,
                                        message,
                                        partial_summary,
                                    } => {
                                        let (settled_data, err) = turn_failed_settlement(
                                            &code,
                                            &message,
                                            partial_summary.as_deref(),
                                        );
                                        emit_event(
                                            &mut out_seq,
                                            &session_id,
                                            opts.json_mode,
                                            "stream_settled",
                                            Some(missed.state_rev),
                                            None,
                                            None,
                                            settled_data,
                                        );
                                        return Err(err);
                                    }
                                    SemanticEventPayload::TurnCancelled { reason, .. } => {
                                        emit_event(
                                            &mut out_seq,
                                            &session_id,
                                            opts.json_mode,
                                            "stream_settled",
                                            Some(missed.state_rev),
                                            None,
                                            None,
                                            serde_json::json!({
                                                "status": "cancelled",
                                                "reason": reason
                                            }),
                                        );
                                        return Err(TransportError::ServerError {
                                            code: "ERR_TURN_CANCELLED".into(),
                                            message: format!("turn cancelled: {reason}"),
                                        });
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                ClientStreamItem::Semantic(ev)
                    if ev.session_id == session_id && ev.ledger_seq > baseline_ledger_seq =>
                {
                    state_rev = ev.state_rev;
                    match &ev.payload {
                        SemanticEventPayload::SessionCreated { title } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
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
                                opts.json_mode,
                                "user_prompt_committed",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({ "prompt": prompt }),
                            );
                        }
                        SemanticEventPayload::ReasoningSegment { superstep, segment_id, text, duration_ms } => {
                            emit_event(&mut out_seq, &session_id, opts.json_mode, "reasoning_segment", Some(ev.state_rev), Some(ev.ledger_seq), None,
                                serde_json::json!({ "superstep": superstep, "segment_id": segment_id, "text": text, "duration_ms": duration_ms }));
                        }
                        SemanticEventPayload::AssistantSegment { superstep, segment_id, text, is_final } => {
                            emit_event(&mut out_seq, &session_id, opts.json_mode, "assistant_segment", Some(ev.state_rev), Some(ev.ledger_seq), None,
                                serde_json::json!({ "superstep": superstep, "segment_id": segment_id, "text": text, "is_final": is_final }));
                        }
                        SemanticEventPayload::ApprovalPending { request } => {
                            awaiting_approval = true;
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "approval_pending",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::to_value(request).unwrap_or_default(),
                            );
                            if !opts.wait_approval {
                                // Clean up headless approval immediately before exiting so no
                                // orphan `interrupted_awaiting_approval` session ambushes Desktop.
                                let deny_res = tokio::time::timeout(
                                    Duration::from_millis(250),
                                    client.request(ClientRequest::ResolveApproval {
                                        command_id: CommandId::new(),
                                        session_id: session_id.clone(),
                                        approval_id: request.approval_id.clone(),
                                        expected_state_rev: request.expected_state_rev,
                                        decision: nexus_types::ApprovalDecision::Deny,
                                    }),
                                )
                                .await;
                                if deny_res.is_ok() {
                                    let _ = tokio::time::timeout(
                                        Duration::from_millis(250),
                                        client.request(ClientRequest::CancelTurn {
                                            command_id: CommandId::new(),
                                            session_id: session_id.clone(),
                                            reason: Some("headless_approval_denied".to_string()),
                                        }),
                                    )
                                    .await;
                                }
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
                                opts.json_mode,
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
                        SemanticEventPayload::TurnCompleted { summary, usage } => {
                            saw_terminal_event = true;
                            final_usage = usage.as_ref().map(|u| serde_json::json!({
                                "input_tokens": u.input_tokens,
                                "output_tokens": u.output_tokens,
                                "cached_tokens": if u.cached_tokens == 0 { u.cache_read_tokens } else { u.cached_tokens },
                                "cache_write_tokens": if u.cache_write_tokens == 0 { u.cache_creation_tokens } else { u.cache_write_tokens },
                                "estimated_cost_usd": u.estimated_cost_usd,
                                "model_id": u.model_id,
                                "ttft_ms": u.ttft_ms,
                                "llm_duration_ms": u.llm_duration_ms,
                                "tool_duration_ms": u.tool_duration_ms,
                                "tool_calls_count": u.tool_calls_count,
                                "supersteps": u.supersteps,
                            })).unwrap_or(serde_json::Value::Null);
                            let mut completed_data = serde_json::json!({ "summary": summary });
                            if let (Some(source), Some(target)) =
                                (final_usage.as_object(), completed_data.as_object_mut())
                            {
                                target.extend(source.clone());
                            }
                            if !opts.json_mode && saw_assistant_delta {
                                completed_data["summary"] = serde_json::Value::String(String::new());
                            }
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "turn_completed",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                completed_data,
                            );
                            if !opts.json_mode && saw_assistant_delta && !last_delta_ended_with_newline {
                                println!();
                            }
                            let mut settled_data = serde_json::json!({ "status": "ok" });
                            if let (Some(source), Some(target)) =
                                (final_usage.as_object(), settled_data.as_object_mut())
                            {
                                target.extend(source.clone());
                            }
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "stream_settled",
                                Some(ev.state_rev),
                                None,
                                None,
                                settled_data,
                            );
                            debug_assert!(saw_terminal_event);
                            return Ok(());
                        }
                        SemanticEventPayload::TurnFailed {
                            code,
                            message,
                            partial_summary,
                        } => {
                            let (settled_data, failure) = turn_failed_settlement(
                                code,
                                message,
                                partial_summary.as_deref(),
                            );
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "turn_failed",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({
                                    "code": code,
                                    "message": message,
                                    "partial_summary": partial_summary,
                                }),
                            );
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "stream_settled",
                                Some(ev.state_rev),
                                None,
                                None,
                                settled_data,
                            );
                            return Err(failure);
                        }
                        SemanticEventPayload::UserQuestionPending { request } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "user_question_pending",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::to_value(request).unwrap_or_default(),
                            );
                            let (settled_data, err) = user_question_headless_error(request);
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "stream_settled",
                                Some(ev.state_rev),
                                None,
                                None,
                                settled_data,
                            );
                            return Err(err);
                        }
                        SemanticEventPayload::TurnCancelled {
                            reason,
                            partial_summary,
                        } => {
                            saw_terminal_event = true;
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "turn_cancelled",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({
                                    "reason": reason,
                                    "partial_summary": partial_summary,
                                }),
                            );
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "stream_settled",
                                Some(ev.state_rev),
                                None,
                                None,
                                serde_json::json!({
                                    "status": "cancelled",
                                    "reason": reason,
                                }),
                            );
                            debug_assert!(saw_terminal_event);
                            return Err(TransportError::ServerError {
                                code: "ERR_TURN_CANCELLED".to_string(),
                                message: format!("turn cancelled: {reason}"),
                            });
                        }
                        SemanticEventPayload::PhaseCheckpoint {
                            phase,
                            summary,
                            completed_steps,
                            next_focus,
                        } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "phase_checkpoint",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({
                                    "phase": phase,
                                    "summary": summary,
                                    "completed_steps": completed_steps,
                                    "next_focus": next_focus,
                                }),
                            );
                        }
                        SemanticEventPayload::CourseCorrection {
                            reason,
                            action,
                            guidance,
                        } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "course_correction",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({
                                    "reason": reason,
                                    "action": action,
                                    "guidance": guidance,
                                }),
                            );
                        }
                        SemanticEventPayload::SessionRenamed { title } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "session_renamed",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({ "title": title }),
                            );
                        }
                        SemanticEventPayload::UserQuestionExpired {
                            question_id,
                            reason,
                        } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "user_question_expired",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({
                                    "question_id": question_id,
                                    "reason": reason,
                                }),
                            );
                        }
                        SemanticEventPayload::StreamLagged { skipped } => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "stream_lagged",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::json!({ "skipped": skipped }),
                            );
                        }
                        other => {
                            emit_event(
                                &mut out_seq,
                                &session_id,
                                opts.json_mode,
                                "semantic_v3",
                                Some(ev.state_rev),
                                Some(ev.ledger_seq),
                                None,
                                serde_json::to_value(other).unwrap_or(serde_json::Value::Null),
                            );
                        }
                    }
                }
                ClientStreamItem::TokenDelta(tok)
                    if tok.session_id.as_ref().is_none_or(|sid| sid == &session_id) =>
                {
                    if opts.json_mode {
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
                            TokenLane::Reasoning => {
                                eprint!("{}", tok.delta);
                                let _ = io::stderr().flush();
                            }
                            TokenLane::Assistant => {
                                saw_assistant_delta = true;
                                last_delta_ended_with_newline = tok.delta.ends_with('\n');
                                print!("{}", tok.delta);
                                let _ = io::stdout().flush();
                            }
                        }
                    }
                }
                ClientStreamItem::PtyOutput(pty)
                    if pty.session_id.as_ref().is_none_or(|sid| sid == &session_id) =>
                {
                    let text = String::from_utf8_lossy(&pty.data).into_owned();
                    emit_event(
                        &mut out_seq,
                        &session_id,
                        opts.json_mode,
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
                    opts.json_mode,
                    "stream_lag_recovered",
                    Some(state_rev),
                    None,
                    None,
                    serde_json::json!({ "skipped": skipped }),
                );
                // Re-attach to catch up any missed terminal ledger event so lag never hangs 120s.
                if let Ok(ServerResponse::Attached {
                    summary: fresh,
                    missed_events,
                }) = client
                    .request(ClientRequest::AttachSession {
                        session_id: session_id.clone(),
                        cursor: AttachCursor {
                            last_ledger_seq: baseline_ledger_seq,
                            last_stream_seq: 0,
                        },
                    })
                    .await
                {
                    state_rev = fresh.state_rev;
                    for ev in missed_events {
                        if ev.ledger_seq <= baseline_ledger_seq {
                            continue;
                        }
                        baseline_ledger_seq = baseline_ledger_seq.max(ev.ledger_seq);
                        match ev.payload {
                            SemanticEventPayload::TurnCompleted { summary, .. } => {
                                emit_event(
                                    &mut out_seq,
                                    &session_id,
                                    opts.json_mode,
                                    "turn_completed",
                                    Some(ev.state_rev),
                                    Some(ev.ledger_seq),
                                    None,
                                    serde_json::json!({ "summary": summary }),
                                );
                                emit_event(
                                    &mut out_seq,
                                    &session_id,
                                    opts.json_mode,
                                    "stream_settled",
                                    Some(ev.state_rev),
                                    None,
                                    None,
                                    serde_json::json!({ "status": "ok" }),
                                );
                                return Ok(());
                            }
                            SemanticEventPayload::TurnFailed {
                                code,
                                message,
                                partial_summary,
                            } => {
                                let (settled_data, err) = turn_failed_settlement(
                                    &code,
                                    &message,
                                    partial_summary.as_deref(),
                                );
                                emit_event(
                                    &mut out_seq,
                                    &session_id,
                                    opts.json_mode,
                                    "stream_settled",
                                    Some(ev.state_rev),
                                    None,
                                    None,
                                    settled_data,
                                );
                                return Err(err);
                            }
                            SemanticEventPayload::TurnCancelled { reason, .. } => {
                                emit_event(
                                    &mut out_seq,
                                    &session_id,
                                    opts.json_mode,
                                    "stream_settled",
                                    Some(ev.state_rev),
                                    None,
                                    None,
                                    serde_json::json!({ "status": "cancelled", "reason": reason }),
                                );
                                return Err(TransportError::ServerError {
                                    code: "ERR_TURN_CANCELLED".into(),
                                    message: format!("turn cancelled: {reason}"),
                                });
                            }
                            SemanticEventPayload::UserQuestionPending { request } => {
                                let (settled_data, err) = user_question_headless_error(&request);
                                emit_event(
                                    &mut out_seq,
                                    &session_id,
                                    opts.json_mode,
                                    "stream_settled",
                                    Some(ev.state_rev),
                                    None,
                                    None,
                                    settled_data,
                                );
                                return Err(err);
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                return Err(TransportError::Disconnected(
                    "event stream closed unexpectedly".into(),
                ));
            }
            Err(_) => {
                if awaiting_approval && opts.wait_approval {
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
            opts.json_mode,
            "user_prompt_committed",
            Some(state_rev),
            None,
            None,
            serde_json::json!({ "prompt": effective_prompt }),
        );
    }

    if awaiting_approval && !opts.wait_approval {
        return Err(TransportError::ServerError {
            code: "ERR_HEADLESS_APPROVAL_REQUIRED".into(),
            message: "approval_pending requires an interactive approval surface".into(),
        });
    }

    if let Some(err) =
        idle_timeout_error(client.is_loopback(), saw_terminal_event, awaiting_approval)
    {
        emit_event(
            &mut out_seq,
            &session_id,
            opts.json_mode,
            "stream_settled",
            Some(state_rev),
            None,
            None,
            serde_json::json!({ "status": idle_timeout_status() }),
        );
        return Err(err);
    }

    emit_event(
        &mut out_seq,
        &session_id,
        opts.json_mode,
        "stream_settled",
        Some(state_rev),
        None,
        None,
        {
            let mut data = serde_json::json!({
                "status": if awaiting_approval { "awaiting_approval" } else { "ok" },
            });
            if let (Some(source), Some(target)) = (final_usage.as_object(), data.as_object_mut()) {
                target.extend(source.clone());
            }
            data
        },
    );

    if !opts.json_mode {
        println!();
    }
    Ok(())
}

/// Returns the transport error used when a live daemon stops producing events before a terminal
/// turn event. Loopback intentionally keeps its historical short settle window: the in-memory
/// daemon can finish a turn without emitting `TurnCompleted`.
fn idle_timeout_error(
    client_is_loopback: bool,
    saw_terminal_event: bool,
    awaiting_approval: bool,
) -> Option<TransportError> {
    if client_is_loopback || saw_terminal_event || awaiting_approval {
        return None;
    }
    Some(TransportError::ServerError {
        code: "ERR_TURN_IDLE_TIMEOUT".to_string(),
        message: "nexusd produced no terminal turn event before the idle timeout".to_string(),
    })
}

fn idle_timeout_status() -> &'static str {
    "timed_out"
}

fn user_question_headless_error(
    request: &nexus_types::UserQuestionRequest,
) -> (serde_json::Value, TransportError) {
    let msg = format!(
        "headless run cannot answer interactive user question `{}`",
        request.question_id
    );
    (
        serde_json::json!({
            "status": "awaiting_user_question",
            "error_code": "ERR_HEADLESS_QUESTION_REQUIRED",
            "question_id": request.question_id,
            "message": msg,
        }),
        TransportError::ServerError {
            code: "ERR_HEADLESS_QUESTION_REQUIRED".to_string(),
            message: msg,
        },
    )
}

fn turn_failed_settlement(
    code: &str,
    message: &str,
    _partial_summary: Option<&str>,
) -> (serde_json::Value, TransportError) {
    (
        serde_json::json!({
            "status": "failed",
            "error_code": code,
            "message": message,
        }),
        TransportError::ServerError {
            code: code.to_string(),
            message: message.to_string(),
        },
    )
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
                eprintln!(
                    "[nexus] session={} started (rev={:?})",
                    session_id, state_rev
                );
            }
            "user_prompt_committed" => {
                eprintln!("[nexus] prompt committed (ledger_seq={:?})", ledger_seq);
            }
            "user_question_pending" => {
                let qid = data
                    .get("question_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("question");
                eprintln!("[nexus] interactive user question required ({qid}); failing fast in headless mode");
            }
            "approval_pending" => {
                let title = data
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("L1 Gate");
                let summary = data.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                println!("[nexus] L1 Approval Pending: {title} — {summary}");
            }
            "approval_resolved" => {
                let by = data
                    .get("resolved_by")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Nexus.app");
                let dec = data
                    .get("decision")
                    .and_then(|v| v.as_str())
                    .unwrap_or("approve_once");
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
            "turn_cancelled" => {
                let reason = data
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("interrupted");
                println!("[nexus] turn cancelled ({reason})");
            }
            "turn_failed" => {
                let code = data
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ERR_TURN_FAILED");
                let message = data
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("provider turn failed");
                println!("[nexus] turn failed ({code}): {message}");
                if let Some(partial) = data
                    .get("partial_summary")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    println!("[nexus] partial response: {partial}");
                }
            }
            "phase_checkpoint" => {
                let phase = data
                    .get("phase")
                    .and_then(|v| v.as_str())
                    .unwrap_or("checkpoint");
                let summary = data.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                let next = data
                    .get("next_focus")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| format!(" -> next: {s}"))
                    .unwrap_or_default();
                eprintln!("[nexus] phase [{phase}]: {summary}{next}");
            }
            "course_correction" => {
                let action = data
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("reorient");
                let reason = data.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                let guidance = data.get("guidance").and_then(|v| v.as_str()).unwrap_or("");
                eprintln!("[nexus] course correction ({action}): {reason} — {guidance}");
            }
            "session_renamed" => {
                let title = data.get("title").and_then(|v| v.as_str()).unwrap_or("");
                if !title.is_empty() {
                    eprintln!("[nexus] session renamed: {title}");
                }
            }
            "user_question_expired" => {
                let qid = data
                    .get("question_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("question");
                let reason = data.get("reason").and_then(|v| v.as_str()).unwrap_or("expired");
                eprintln!("[nexus] user question expired ({qid}): {reason}");
            }
            "stream_lagged" => {
                let skipped = data.get("skipped").and_then(|v| v.as_u64()).unwrap_or(0);
                eprintln!("[nexus] stream lagged (skipped={skipped}); resyncing");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{idle_timeout_error, turn_failed_settlement};
    use crate::transport::TransportError;

    #[test]
    fn live_idle_timeout_is_a_nonzero_transport_error() {
        let err = idle_timeout_error(false, false, false).expect("live timeout must fail");
        assert!(matches!(
            err,
            TransportError::ServerError { code, .. } if code == "ERR_TURN_IDLE_TIMEOUT"
        ));
    }

    #[test]
    fn idle_timeout_is_not_an_error_for_terminal_or_approval_states() {
        assert!(idle_timeout_error(false, true, false).is_none());
        assert!(idle_timeout_error(false, false, true).is_none());
        assert!(idle_timeout_error(true, false, false).is_none());
    }

    #[test]
    fn idle_timeout_settlement_is_not_false_green() {
        assert_eq!(super::idle_timeout_status(), "timed_out");
        assert_ne!(super::idle_timeout_status(), "ok");
    }

    #[test]
    fn turn_failed_settlement_is_failed_and_nonzero_error() {
        let (settled, error) = turn_failed_settlement(
            "ERR_PROVIDER_STREAM",
            "connection reset",
            Some("partial answer"),
        );
        assert_eq!(settled["status"], "failed");
        assert_eq!(settled["error_code"], "ERR_PROVIDER_STREAM");
        assert!(matches!(
            error,
            TransportError::ServerError { code, message }
                if code == "ERR_PROVIDER_STREAM" && message == "connection reset"
        ));
    }

    #[test]
    fn user_question_pending_fails_fast_in_headless_mode() {
        let req = nexus_types::UserQuestionRequest {
            question_id: nexus_types::QuestionId("q_1".into()),
            session_id: nexus_types::SessionId("ses_1".into()),
            title: "Clarify target".into(),
            questions: Vec::new(),
            created_at_ms: 1,
        };
        let (settled, err) = super::user_question_headless_error(&req);
        assert_eq!(settled["error_code"], "ERR_HEADLESS_QUESTION_REQUIRED");
        assert!(matches!(
            err,
            TransportError::ServerError { code, .. } if code == "ERR_HEADLESS_QUESTION_REQUIRED"
        ));
    }
}

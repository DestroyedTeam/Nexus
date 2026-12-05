//! V3 session hygiene & async SubAgent lifecycle RPCs:
//! - `SearchSessions` (cross-session SQLite FTS5), `RenameSession`, `ExportSession` (Markdown/JSON),
//! - `ListSubAgents`, `MessageSubAgent` (live inbox drained between SubAgent steps),
//!   `KillSubAgent` (cooperative cancellation of tracked runs).

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use crate::kernel::bounded_preview;
use crate::kernel::v3_control::SubAgentRunEntry;
use nexus_graph::CancellationToken;
use nexus_protocol::{ClientRequest, SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_pty_shim::{PtySpawnOutcome, PtySpawnSpec, ShimRpcRequest, ShimRpcResponse, PtyShimClient};
use nexus_session::SessionManager;
use nexus_types::{
    CallerOrigin, CommandId, SessionId, SessionSearchHit, SessionSummary, SubAgentRequest, SubAgentRunId,
    SubAgentRunSummary,
};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

const MAX_FINISHED_SUBAGENT_RUNS: usize = 128;
const DEFAULT_SEARCH_LIMIT: usize = 10;
const MAX_SEARCH_LIMIT: usize = 100;

fn err(code: &str, message: impl Into<String>) -> ServerResponse {
    ServerResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

/// Renders a session transcript from its semantic ledger as Markdown.
pub(crate) fn render_markdown_export(summary: &SessionSummary, events: &[SemanticEvent]) -> String {
    let mut out = format!(
        "# {}\n\n- Session: `{}`\n- Project: `{}`\n- Ledger events: {}\n",
        summary.title,
        summary.session_id,
        summary.project_id,
        events.len()
    );
    for ev in events {
        match &ev.payload {
            SemanticEventPayload::UserPromptCommitted { prompt } => {
                out.push_str(&format!("\n## User · #{}\n\n{}\n", ev.ledger_seq, prompt.trim()));
            }
            SemanticEventPayload::TurnCompleted { summary, .. } => {
                out.push_str(&format!(
                    "\n## Assistant · #{}\n\n{}\n",
                    ev.ledger_seq,
                    summary.trim()
                ));
            }
            SemanticEventPayload::TurnCancelled {
                reason,
                partial_summary,
            } => {
                out.push_str(&format!(
                    "\n> ⏹ Turn cancelled ({reason}){}\n",
                    partial_summary
                        .as_deref()
                        .map(|p| format!(": {}", bounded_preview(p, 400)))
                        .unwrap_or_default()
                ));
            }
            SemanticEventPayload::TurnSteered { guidance, .. } => {
                out.push_str(&format!("\n> ↪ Steered: {}\n", guidance.trim()));
            }
            SemanticEventPayload::ToolCallObserved { trace }
                if !matches!(
                    trace.status,
                    nexus_types::ToolCallStatus::Running | nexus_types::ToolCallStatus::Pending
                ) =>
            {
                out.push_str(&format!(
                    "\n> 🔧 `{}` — {} ({:?})\n",
                    trace.tool_name, trace.summary, trace.status
                ));
            }
            SemanticEventPayload::PlanProposed { plan } => {
                out.push_str(&format!("\n### Plan: {}\n\n{}\n", plan.title, plan.markdown.trim()));
            }
            SemanticEventPayload::SessionCompacted {
                epoch,
                summary_preview,
                ..
            } => {
                out.push_str(&format!(
                    "\n> 🗜 Compacted (epoch {epoch}): {}\n",
                    summary_preview.trim()
                ));
            }
            SemanticEventPayload::TurnRewound {
                target_ledger_seq,
                restored_files,
                ..
            } => {
                out.push_str(&format!(
                    "\n> ⏪ Rewound to #{target_ledger_seq} (restored: {})\n",
                    restored_files.join(", ")
                ));
            }
            _ => {}
        }
    }
    out
}

impl NexusEcosystemHub {
    // ---------------------------------------------------------------------------------------
    // Tracked SubAgent registry (used by `run_subagent`)
    // ---------------------------------------------------------------------------------------

    /// Registers a SubAgent run and returns its cancellation token.
    pub(crate) fn register_subagent_run(&self, req: &SubAgentRequest) -> CancellationToken {
        let token = CancellationToken::new();
        let mut guard = self.kernel.v3.subagent_runs.lock();
        guard.insert(
            req.run_id.clone(),
            SubAgentRunEntry {
                summary: SubAgentRunSummary {
                    run_id: req.run_id.clone(),
                    parent_session_id: req.parent_session_id.clone(),
                    role: req.role,
                    objective: bounded_preview(&req.context_slice.objective, 400),
                    status: "running".into(),
                    write_paths: req.write_paths.clone(),
                    started_at_ms: now_epoch_ms(),
                    finished_at_ms: None,
                    summary: None,
                },
                token: token.clone(),
                inbox: Vec::new(),
            },
        );
        // Bound memory: prune the oldest finished runs.
        let mut finished: Vec<(i64, SubAgentRunId)> = guard
            .values()
            .filter(|e| e.summary.finished_at_ms.is_some())
            .map(|e| (e.summary.finished_at_ms.unwrap_or(0), e.summary.run_id.clone()))
            .collect();
        if finished.len() > MAX_FINISHED_SUBAGENT_RUNS {
            finished.sort();
            for (_, id) in finished
                .iter()
                .take(finished.len() - MAX_FINISHED_SUBAGENT_RUNS)
            {
                guard.remove(id);
            }
        }
        token
    }

    pub(crate) fn finish_subagent_run(&self, run_id: &SubAgentRunId, status: &str, summary: Option<String>) {
        if let Some(e) = self.kernel.v3.subagent_runs.lock().get_mut(run_id)
            && e.summary.finished_at_ms.is_none()
        {
            e.summary.status = status.to_string();
            e.summary.finished_at_ms = Some(now_epoch_ms());
            e.summary.summary = summary.map(|s| bounded_preview(&s, 600));
        }
    }

    /// Follow-up instructions delivered by `MessageSubAgent` since the last step.
    pub(crate) fn drain_subagent_inbox(&self, run_id: &SubAgentRunId) -> Vec<String> {
        self.kernel
            .v3
            .subagent_runs
            .lock()
            .get_mut(run_id)
            .map(|e| std::mem::take(&mut e.inbox))
            .unwrap_or_default()
    }

    // ---------------------------------------------------------------------------------------
    // RPC handlers
    // ---------------------------------------------------------------------------------------

    pub(crate) async fn handle_v3_session_request(
        &self,
        sessions: &SessionManager,
        caller_origin: CallerOrigin,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        let resp = match req {
            ClientRequest::SpawnSessionPty { session_id } => {
                if !matches!(caller_origin, CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness) {
                    return Some(err("ERR_AGENT_PRIVILEGE_DENIED", "session PTY requires a verified human surface"));
                }
                let Ok(actor) = sessions.get_actor(session_id) else { return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}"))); };
                let summary = match actor.summary().await { Ok(s) => s, Err(e) => return Some(e.to_server_error_response()) };
                let Some(socket) = self.pty_shim_socket.as_ref() else { return Some(err("ERR_PTY_UNAVAILABLE", "pty-shim socket unavailable")); };
                let numeric_id = match self.allocate_session_pty_id() {
                    Ok(id) => id,
                    Err(e) => return Some(err("ERR_PTY_ID_STORAGE", e)),
                };
                let shim_id = format!("pty_{numeric_id}");
                let cwd = self.memory.as_ref().map(|m| crate::ecosystem::resolve_session_workspace_root(&summary, m)).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
                let shell = std::env::var("SHELL").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "/bin/sh".into());
                let client = PtyShimClient::new(socket);
                let result = client.call(&ShimRpcRequest::Spawn { spec: Box::new(PtySpawnSpec {
                    pty_id: Some(shim_id.clone()), program: shell, args: vec!["-i".into()], cwd: Some(cwd), env: BTreeMap::from([("TERM".into(), "xterm-256color".into())]),
                    rows: 24, cols: 100, yield_time_ms: 100, buffer_capacity: None, seatbelt: None, resource_guard: Some(nexus_types::ResourceGuardConfig { max_tree_rss_bytes: 4 * 1024 * 1024 * 1024, sample_interval_ms: 500, max_open_fds: 512, max_child_procs: 64, reap_detached_sessions: true }),
                }) }).await;
                match result {
                    Ok(ShimRpcResponse::Spawned { outcome: PtySpawnOutcome::Running { initial_output, omitted_bytes, .. } }) => {
                        self.session_ptys.lock().insert((session_id.clone(), numeric_id), shim_id.clone());
                        if let Ok(actor) = sessions.get_actor(session_id) {
                            if !initial_output.is_empty() {
                                let _ = actor.emit_pty_bytes(numeric_id as u32, initial_output.clone()).await;
                            }
                            let output_actor = actor.clone();
                            let output_client = client.clone();
                            let output_pty_id = shim_id;
                            let mut sent = omitted_bytes.saturating_add(initial_output.len() as u64);
                            tokio::spawn(async move {
                                loop {
                                    tokio::time::sleep(Duration::from_millis(40)).await;
                                    let snapshot = match output_client.call(&ShimRpcRequest::Poll { pty_id: output_pty_id.clone() }).await {
                                        Ok(ShimRpcResponse::Status { snapshot }) => snapshot,
                                        _ => break,
                                    };
                                    if snapshot.total_bytes_pushed > sent {
                                        let from = sent.saturating_sub(snapshot.omitted_bytes) as usize;
                                        if from < snapshot.output.len() {
                                            let _ = output_actor.emit_pty_bytes(numeric_id as u32, snapshot.output[from..].to_vec()).await;
                                        }
                                        sent = snapshot.total_bytes_pushed;
                                    }
                                    if snapshot.exited { break; }
                                }
                            });
                        }
                        ServerResponse::SessionPtySpawned { session_id: session_id.clone(), pty_id: numeric_id }
                    }
                    Ok(ShimRpcResponse::Spawned { outcome: PtySpawnOutcome::ExitedInline { output, .. } }) => {
                        if let Ok(actor) = sessions.get_actor(session_id)
                            && !output.is_empty()
                        {
                            let _ = actor.emit_pty_bytes(numeric_id as u32, output).await;
                        }
                        err("ERR_PTY_EXITED", "interactive shell exited during startup")
                    }
                    Ok(ShimRpcResponse::Error { message }) => err("ERR_PTY_SPAWN", message),
                    Ok(other) => err("ERR_PTY_SPAWN", format!("unexpected pty-shim response: {other:?}")),
                    Err(e) => err("ERR_PTY_SPAWN", e.to_string()),
                }
            }
            ClientRequest::WriteSessionPtyStdin { session_id, pty_id, data } => {
                if !matches!(caller_origin, CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness) { return Some(err("ERR_AGENT_PRIVILEGE_DENIED", "session PTY requires a verified human surface")); }
                let Some(shim_id) = self.session_ptys.lock().get(&(session_id.clone(), *pty_id)).cloned() else { return Some(err("ERR_PTY_NOT_FOUND", "session PTY not found")); };
                let Some(socket) = self.pty_shim_socket.as_ref() else { return Some(err("ERR_PTY_UNAVAILABLE", "pty-shim socket unavailable")); };
                let result = PtyShimClient::new(socket).call(&ShimRpcRequest::WriteStdin { pty_id: shim_id, data: data.as_bytes().to_vec() }).await;
                match result { Ok(ShimRpcResponse::Ack) => ServerResponse::CommandApplied { command_id: CommandId::new(), new_state_rev: 0 }, Ok(ShimRpcResponse::Error { message }) => err("ERR_PTY_WRITE", message), Ok(other) => err("ERR_PTY_WRITE", format!("unexpected pty-shim response: {other:?}")), Err(e) => err("ERR_PTY_WRITE", e.to_string()) }
            }
            ClientRequest::CloseSessionPty { session_id, pty_id } => {
                if !matches!(caller_origin, CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness) { return Some(err("ERR_AGENT_PRIVILEGE_DENIED", "session PTY requires a verified human surface")); }
                let Some(shim_id) = self.session_ptys.lock().get(&(session_id.clone(), *pty_id)).cloned() else { return Some(err("ERR_PTY_NOT_FOUND", "session PTY not found")); };
                let Some(socket) = self.pty_shim_socket.as_ref() else { return Some(err("ERR_PTY_UNAVAILABLE", "pty-shim socket unavailable")); };
                let result = PtyShimClient::new(socket).call(&ShimRpcRequest::Kill { pty_id: shim_id }).await;
                match result { Ok(ShimRpcResponse::Ack) => { self.session_ptys.lock().remove(&(session_id.clone(), *pty_id)); ServerResponse::CommandApplied { command_id: CommandId::new(), new_state_rev: 0 } }, Ok(ShimRpcResponse::Error { message }) => err("ERR_PTY_CLOSE", message), Ok(other) => err("ERR_PTY_CLOSE", format!("unexpected pty-shim response: {other:?}")), Err(e) => err("ERR_PTY_CLOSE", e.to_string()) }
            }
            ClientRequest::SearchSessions { query, limit } => {
                let Some(storage) = self.storage.as_ref() else {
                    return Some(err("ERR_STORAGE_UNAVAILABLE", "session search requires SQLite"));
                };
                let limit = if *limit == 0 {
                    DEFAULT_SEARCH_LIMIT
                } else {
                    (*limit).min(MAX_SEARCH_LIMIT)
                };
                match storage.search_all_sessions_fts(query, limit * 4) {
                    Ok(raw) => {
                        let mut seen: HashSet<SessionId> = HashSet::new();
                        let mut hits = Vec::new();
                        for (sid, seq, content, score) in raw {
                            if !seen.insert(sid.clone()) {
                                continue;
                            }
                            let title = storage
                                .get_session(&sid)
                                .ok()
                                .flatten()
                                .map(|s| s.summary.title)
                                .unwrap_or_default();
                            hits.push(SessionSearchHit {
                                session_id: sid,
                                title,
                                ledger_seq: seq,
                                snippet: bounded_preview(content.trim(), 240),
                                score: score as f32,
                            });
                            if hits.len() >= limit {
                                break;
                            }
                        }
                        ServerResponse::SessionSearchResults { hits }
                    }
                    Err(e) => err("ERR_STORAGE", e.to_string()),
                }
            }
            ClientRequest::RenameSession {
                command_id,
                session_id,
                title,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                };
                let t = title.trim();
                if t.is_empty() {
                    return Some(err("ERR_INVALID_TITLE", "title must not be empty"));
                }
                match actor.rename(bounded_preview(t, 200)).await {
                    Ok(summary) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: summary.state_rev,
                    },
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::ExportSession { session_id, format } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                };
                let Some(storage) = self.storage.as_ref() else {
                    return Some(err("ERR_STORAGE_UNAVAILABLE", "export requires SQLite storage"));
                };
                let summary = match actor.summary().await {
                    Ok(s) => s,
                    Err(e) => return Some(e.to_server_error_response()),
                };
                let events = match storage.load_events_after(session_id, 0) {
                    Ok(ev) => ev,
                    Err(e) => return Some(err("ERR_STORAGE", e.to_string())),
                };
                let fmt = format.trim().to_ascii_lowercase();
                let content = match fmt.as_str() {
                    "markdown" | "md" => render_markdown_export(&summary, &events),
                    "json" => serde_json::to_string_pretty(&json!({
                        "summary": summary,
                        "events": events,
                    }))
                    .unwrap_or_default(),
                    other => {
                        return Some(err(
                            "ERR_UNSUPPORTED_EXPORT_FORMAT",
                            format!("unsupported export format `{other}` (use markdown or json)"),
                        ));
                    }
                };
                ServerResponse::SessionExported {
                    session_id: session_id.clone(),
                    format: fmt,
                    content,
                }
            }
            ClientRequest::ListSubAgents { parent_session_id } => {
                let mut runs: Vec<SubAgentRunSummary> = self
                    .kernel
                    .v3
                    .subagent_runs
                    .lock()
                    .values()
                    .filter(|e| {
                        parent_session_id
                            .as_ref()
                            .is_none_or(|p| &e.summary.parent_session_id == p)
                    })
                    .map(|e| e.summary.clone())
                    .collect();
                runs.sort_by(|a, b| {
                    a.started_at_ms
                        .cmp(&b.started_at_ms)
                        .then(a.run_id.as_str().cmp(b.run_id.as_str()))
                });
                ServerResponse::SubAgentList { runs }
            }
            ClientRequest::MessageSubAgent {
                command_id,
                run_id,
                message,
            } => {
                if message.trim().is_empty() {
                    return Some(err("ERR_INVALID_MESSAGE", "message must not be empty"));
                }
                let parent = {
                    let mut guard = self.kernel.v3.subagent_runs.lock();
                    match guard.get_mut(run_id) {
                        Some(e) if e.summary.finished_at_ms.is_none() => {
                            e.inbox.push(message.trim().to_string());
                            Some(e.summary.parent_session_id.clone())
                        }
                        Some(_) => {
                            return Some(err(
                                "ERR_SUBAGENT_NOT_RUNNING",
                                format!("SubAgent {run_id} already finished"),
                            ));
                        }
                        None => None,
                    }
                };
                let Some(parent) = parent else {
                    return Some(err("ERR_SUBAGENT_NOT_FOUND", format!("SubAgent not found: {run_id}")));
                };
                let rev = match sessions.get_actor(&parent) {
                    Ok(a) => a.summary().await.map(|s| s.state_rev).unwrap_or(0),
                    Err(_) => 0,
                };
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            ClientRequest::KillSubAgent { command_id, run_id } => {
                let found = {
                    let guard = self.kernel.v3.subagent_runs.lock();
                    guard
                        .get(run_id)
                        .map(|e| (e.token.clone(), e.summary.parent_session_id.clone(), e.summary.finished_at_ms.is_none()))
                };
                let Some((token, parent, running)) = found else {
                    return Some(err("ERR_SUBAGENT_NOT_FOUND", format!("SubAgent not found: {run_id}")));
                };
                if running {
                    token.cancel();
                    self.finish_subagent_run(run_id, "cancelled", Some("killed by user".into()));
                }
                let rev = match sessions.get_actor(&parent) {
                    Ok(a) => a.summary().await.map(|s| s.state_rev).unwrap_or(0),
                    Err(_) => 0,
                };
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            _ => return None,
        };
        Some(resp)
    }
}

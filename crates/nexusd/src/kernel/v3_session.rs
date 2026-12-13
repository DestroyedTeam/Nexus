//! V3 session hygiene & async SubAgent lifecycle RPCs:
//! - `SearchSessions` (cross-session SQLite FTS5), `RenameSession`, `ExportSession` (Markdown/JSON),
//! - `ListSubAgents`, `MessageSubAgent` (live inbox drained between SubAgent steps),
//!   `KillSubAgent` (cooperative cancellation of tracked runs).

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use crate::kernel::bounded_preview;
use crate::kernel::v3_control::SubAgentRunEntry;
use nexus_graph::CancellationToken;
use nexus_protocol::{
    ClientRequest, SemanticEvent, SemanticEventPayload, ServerResponse, infer_preview_language,
    is_l2_sensitive_preview_path,
};
use nexus_pty_shim::{PtySpawnOutcome, PtySpawnSpec, ShimRpcRequest, ShimRpcResponse, PtyShimClient};
use nexus_session::SessionManager;
use nexus_tools::{GitWorktreePrEngine, resolve_confined_path};
use nexus_types::{
    CallerOrigin, CommandId, ExternalMcpTransport, GitBranchInfo, GitChangedFile,
    GitWorkspaceStatus, GitWorktreeEntry, SessionId, SessionSearchHit, SessionSummary,
    SubAgentRequest, SubAgentRunId, SubAgentRunSummary, ToolIconRuntimeMeta, ToolIconSource,
};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, UNIX_EPOCH};

const MAX_FINISHED_SUBAGENT_RUNS: usize = 128;
const DEFAULT_SEARCH_LIMIT: usize = 10;
const MAX_SEARCH_LIMIT: usize = 100;

fn err(code: &str, message: impl Into<String>) -> ServerResponse {
    ServerResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

fn resolve_git_bin() -> PathBuf {
    if Path::new("/usr/bin/git").exists() {
        PathBuf::from("/usr/bin/git")
    } else {
        PathBuf::from("git")
    }
}

fn run_git_args(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new(resolve_git_bin())
        .current_dir(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("failed to spawn git {args:?}: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "git {args:?} exited with {:?}: {}",
            out.status.code(),
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn git_status_label(ch: char) -> &'static str {
    match ch {
        'A' => "added",
        'M' => "modified",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'U' => "conflicted",
        'T' => "typechange",
        '?' => "untracked",
        _ => "modified",
    }
}

fn parse_ahead_behind(track: &str) -> (u32, u32) {
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let inner = track.trim().trim_start_matches('[').trim_end_matches(']');
    for part in inner.split(',') {
        let p = part.trim();
        if let Some(n) = p.strip_prefix("ahead ") {
            ahead = n.trim().parse::<u32>().unwrap_or(0);
        } else if let Some(n) = p.strip_prefix("behind ") {
            behind = n.trim().parse::<u32>().unwrap_or(0);
        }
    }
    (ahead, behind)
}

fn collect_git_workspace_status(workspace_root: &Path) -> GitWorkspaceStatus {
    let requested = workspace_root.display().to_string();
    if !workspace_root.is_dir() {
        return GitWorkspaceStatus {
            workspace_root: requested,
            is_git_repo: false,
            branch: None,
            head_short: None,
            is_dirty: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            branches: Vec::new(),
            worktrees: Vec::new(),
            changed_files: Vec::new(),
        };
    }

    let Ok(toplevel_raw) = run_git_args(workspace_root, &["rev-parse", "--show-toplevel"]) else {
        return GitWorkspaceStatus {
            workspace_root: requested,
            is_git_repo: false,
            branch: None,
            head_short: None,
            is_dirty: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            branches: Vec::new(),
            worktrees: Vec::new(),
            changed_files: Vec::new(),
        };
    };
    let repo_root = PathBuf::from(toplevel_raw.trim());
    let head_short = run_git_args(&repo_root, &["rev-parse", "--short", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let branch = run_git_args(&repo_root, &["symbolic-ref", "--short", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut staged_count = 0usize;
    let mut unstaged_count = 0usize;
    let mut untracked_count = 0usize;
    let mut changed_files = Vec::new();
    let mut changed_paths = HashSet::new();
    if let Ok(porcelain) = run_git_args(&repo_root, &["status", "--porcelain=v1", "-uall"]) {
        for line in porcelain.lines() {
            if line.len() < 4 {
                continue;
            }
            let bytes = line.as_bytes();
            let x = bytes[0] as char;
            let y = bytes[1] as char;
            let path = line[3..].trim_matches('"').to_string();
            if x == '?' && y == '?' {
                untracked_count += 1;
                if changed_paths.insert(path.clone()) {
                    changed_files.push(GitChangedFile {
                        path,
                        status: "untracked".into(),
                        staged: false,
                    });
                }
            } else {
                if x != ' ' && x != '!' {
                    staged_count += 1;
                    if changed_paths.insert(path.clone()) {
                        changed_files.push(GitChangedFile {
                            path: path.clone(),
                            status: git_status_label(x).into(),
                            staged: true,
                        });
                    }
                }
                if y != ' ' && y != '!' {
                    unstaged_count += 1;
                    if changed_paths.insert(path.clone()) {
                        changed_files.push(GitChangedFile {
                            path,
                            status: git_status_label(y).into(),
                            staged: false,
                        });
                    }
                }
            }
        }
    }

    let mut branches = Vec::new();
    if let Ok(raw_branches) = run_git_args(
        &repo_root,
        &[
            "for-each-ref",
            "--format=%(HEAD)\t%(refname:short)\t%(upstream:short)\t%(upstream:track)",
            "refs/heads",
        ],
    ) {
        for line in raw_branches.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let mut parts = line.splitn(4, '\t');
            let head_mark = parts.next().unwrap_or("").trim();
            let name = parts.next().unwrap_or("").trim().to_string();
            if name.is_empty() {
                continue;
            }
            let upstream = parts
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let track = parts.next().unwrap_or("");
            let (ahead, behind) = parse_ahead_behind(track);
            branches.push(GitBranchInfo {
                name,
                is_current: head_mark == "*",
                upstream,
                ahead,
                behind,
            });
        }
    }

    let engine = GitWorktreePrEngine::new();
    let worktrees = engine
        .list_worktrees(&repo_root)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(idx, wt)| GitWorktreeEntry {
            path: wt.path.to_string_lossy().into_owned(),
            branch: wt.branch,
            head: wt.head_oid,
            is_main: idx == 0,
            is_detached: wt.is_detached,
        })
        .collect();

    let is_dirty = staged_count > 0 || unstaged_count > 0 || untracked_count > 0;
    GitWorkspaceStatus {
        workspace_root: repo_root.to_string_lossy().into_owned(),
        is_git_repo: true,
        branch,
        head_short,
        is_dirty,
        staged_count,
        unstaged_count,
        untracked_count,
        branches,
        worktrees,
        changed_files,
    }
}

#[allow(clippy::result_large_err)]
fn validate_git_ref_name(name: &str, label: &str) -> Result<String, ServerResponse> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(err("ERR_INVALID_GIT_REF", format!("{label} must not be empty")));
    }
    if trimmed.starts_with('-') || trimmed.contains('\0') || trimmed.contains("..") {
        return Err(err(
            "ERR_INVALID_GIT_REF",
            format!("invalid {label}: `{trimmed}`"),
        ));
    }
    Ok(trimmed.to_string())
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
            SemanticEventPayload::TurnFailed {
                code,
                message,
                partial_summary,
            } => {
                out.push_str(&format!(
                    "\n> ✗ Turn failed ({code}): {message}{}\n",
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
    /// If already pre-reserved by `reserve_subagent_tree_slot`, preserves its tree lineage.
    pub(crate) fn register_subagent_run(&self, req: &SubAgentRequest) -> CancellationToken {
        let mut guard = self.kernel.v3.subagent_runs.lock();
        if let Some(existing) = guard.get(&req.run_id) {
            return existing.token.clone();
        }
        let token = self
            .kernel
            .v3
            .active_turns
            .lock()
            .get(&req.parent_session_id)
            .map(|t| t.token.child_token())
            .unwrap_or_default();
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
                parent_run_id: None,
                depth: 1,
                token_usage_in: 0,
                token_usage_out: 0,
                output_log: None,
                children: Vec::new(),
                token: token.clone(),
                inbox: Vec::new(),
            },
        );
        {
            let mut totals = self.kernel.v3.subagent_session_totals.lock();
            let count = totals.entry(req.parent_session_id.clone()).or_insert(0);
            *count = (*count).saturating_add(1);
        }
        // Bound memory: prune the oldest finished runs that do not still anchor active children.
        let mut finished: Vec<(i64, SubAgentRunId)> = guard
            .values()
            .filter(|e| {
                e.summary.finished_at_ms.is_some()
                    && !e
                        .children
                        .iter()
                        .any(|cid| guard.get(cid).is_some_and(|c| c.summary.finished_at_ms.is_none()))
            })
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

    pub(crate) fn add_subagent_run_tokens(
        &self,
        run_id: &SubAgentRunId,
        input_tokens: u64,
        output_tokens: u64,
    ) {
        if let Some(e) = self.kernel.v3.subagent_runs.lock().get_mut(run_id) {
            e.token_usage_in = e.token_usage_in.saturating_add(input_tokens);
            e.token_usage_out = e.token_usage_out.saturating_add(output_tokens);
        }
    }

    pub(crate) fn subagent_run_tokens(&self, run_id: &SubAgentRunId) -> (u64, u64) {
        self.kernel
            .v3
            .subagent_runs
            .lock()
            .get(run_id)
            .map(|e| (e.token_usage_in, e.token_usage_out))
            .unwrap_or((0, 0))
    }

    pub(crate) fn finish_subagent_run(&self, run_id: &SubAgentRunId, status: &str, summary: Option<String>) {
        let (acc_in, acc_out) = self.subagent_run_tokens(run_id);
        self.finish_subagent_run_with_metrics(run_id, status, summary, acc_in, acc_out, None);
    }

    pub(crate) fn finish_subagent_run_with_metrics(
        &self,
        run_id: &SubAgentRunId,
        status: &str,
        summary: Option<String>,
        token_usage_in: u64,
        token_usage_out: u64,
        output_log: Option<String>,
    ) {
        const MAX_SUBAGENT_OUTPUT_LOG_CHARS: usize = 32 * 1024;
        if let Some(e) = self.kernel.v3.subagent_runs.lock().get_mut(run_id)
            && e.summary.finished_at_ms.is_none()
        {
            e.summary.status = status.to_string();
            e.summary.finished_at_ms = Some(now_epoch_ms());
            e.summary.summary = summary.map(|s| bounded_preview(&s, 600));
            e.token_usage_in = e.token_usage_in.max(token_usage_in);
            e.token_usage_out = e.token_usage_out.max(token_usage_out);
            e.output_log = output_log.map(|s| bounded_preview(&s, MAX_SUBAGENT_OUTPUT_LOG_CHARS));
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
                let cwd = self.memory.as_ref().map(|m| crate::ecosystem::resolve_session_workspace_root(&summary, m)).unwrap_or_else(crate::ecosystem::safe_default_workspace_root);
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
                            let mut pending_tail: Vec<u8> = Vec::new();
                            if !initial_output.is_empty() {
                                pending_tail.extend_from_slice(&initial_output);
                                let emit = split_complete_terminal_bytes(&mut pending_tail, false);
                                if !emit.is_empty() {
                                    let _ = actor.emit_pty_bytes(numeric_id as u32, emit).await;
                                }
                            }
                            let output_actor = actor.clone();
                            let output_client = client.clone();
                            let output_pty_id = shim_id;
                            let mut sent = omitted_bytes.saturating_add(initial_output.len() as u64);
                            tokio::spawn(async move {
                                let mut idle_polls: u8 = 0;
                                loop {
                                    let sleep_ms = if idle_polls == 0 { 10 } else { 40 };
                                    tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
                                    let snapshot = match output_client.call(&ShimRpcRequest::Poll { pty_id: output_pty_id.clone() }).await {
                                        Ok(ShimRpcResponse::Status { snapshot }) => snapshot,
                                        _ => break,
                                    };
                                    let delta = extract_pty_delta_without_marker(&snapshot, sent);
                                    if !delta.is_empty() {
                                        idle_polls = 0;
                                        pending_tail.extend_from_slice(delta);
                                        let emit = split_complete_terminal_bytes(&mut pending_tail, snapshot.exited);
                                        if !emit.is_empty() {
                                            let _ = output_actor.emit_pty_bytes(numeric_id as u32, emit).await;
                                        }
                                        sent = snapshot.total_bytes_pushed;
                                    } else {
                                        idle_polls = idle_polls.saturating_add(1);
                                        if !pending_tail.is_empty() && (snapshot.exited || idle_polls >= 2) {
                                            let emit = split_complete_terminal_bytes(&mut pending_tail, true);
                                            if !emit.is_empty() {
                                                let _ = output_actor.emit_pty_bytes(numeric_id as u32, emit).await;
                                            }
                                        }
                                    }
                                    if snapshot.exited {
                                        let _ = output_actor.close_pty(numeric_id as u32).await;
                                        break;
                                    }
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
            ClientRequest::ResizeSessionPty { session_id, pty_id, rows, cols } => {
                if !matches!(caller_origin, CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness) {
                    return Some(err("ERR_AGENT_PRIVILEGE_DENIED", "session PTY requires a verified human surface"));
                }
                if *rows == 0 || *cols == 0 {
                    return Some(err("ERR_PTY_INVALID_SIZE", "rows and cols must be at least 1"));
                }
                let Some(shim_id) = self.session_ptys.lock().get(&(session_id.clone(), *pty_id)).cloned() else {
                    return Some(err("ERR_PTY_NOT_FOUND", "session PTY not found"));
                };
                let Some(socket) = self.pty_shim_socket.as_ref() else {
                    return Some(err("ERR_PTY_UNAVAILABLE", "pty-shim socket unavailable"));
                };
                let result = PtyShimClient::new(socket)
                    .call(&ShimRpcRequest::Resize { pty_id: shim_id, rows: *rows, cols: *cols })
                    .await;
                match result {
                    Ok(ShimRpcResponse::Ack) => {
                        if let Ok(actor) = sessions.get_actor(session_id) {
                            let _ = actor.resize_pty(*pty_id as u32, *rows, *cols).await;
                        }
                        ServerResponse::CommandApplied { command_id: CommandId::new(), new_state_rev: 0 }
                    }
                    Ok(ShimRpcResponse::Error { message }) => err("ERR_PTY_RESIZE", message),
                    Ok(other) => err("ERR_PTY_RESIZE", format!("unexpected pty-shim response: {other:?}")),
                    Err(e) => err("ERR_PTY_RESIZE", e.to_string()),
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
                match result {
                    Ok(ShimRpcResponse::Ack) => {
                        self.session_ptys.lock().remove(&(session_id.clone(), *pty_id));
                        if let Ok(actor) = sessions.get_actor(session_id) {
                            let _ = actor.close_pty(*pty_id as u32).await;
                        }
                        ServerResponse::CommandApplied { command_id: CommandId::new(), new_state_rev: 0 }
                    }
                    Ok(ShimRpcResponse::Error { message }) => err("ERR_PTY_CLOSE", message),
                    Ok(other) => err("ERR_PTY_CLOSE", format!("unexpected pty-shim response: {other:?}")),
                    Err(e) => err("ERR_PTY_CLOSE", e.to_string()),
                }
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
                let clean_title = bounded_preview(t, 200);
                match actor.rename(clean_title.clone()).await {
                    Ok(summary) => {
                        let rev = actor
                            .commit_event(
                                SemanticEventPayload::SessionRenamed { title: clean_title },
                                None,
                            )
                            .await
                            .map(|ev| ev.state_rev)
                            .unwrap_or(summary.state_rev);
                        ServerResponse::CommandApplied {
                            command_id: command_id.clone(),
                            new_state_rev: rev,
                        }
                    }
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::SetSessionBranch {
                command_id,
                session_id,
                branch,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                let br = branch.trim();
                if br.is_empty() {
                    return Some(err("ERR_INVALID_BRANCH", "branch must not be empty"));
                }
                if br.starts_with('-') || br.contains("..") || br.contains('\0') {
                    return Some(err(
                        "ERR_INVALID_BRANCH",
                        format!("invalid git branch name: {br}"),
                    ));
                }
                match actor.set_branch(Some(br.to_string())).await {
                    Ok(summary) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: summary.state_rev,
                    },
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::MarkSessionHeadless {
                session_id,
                headless,
            } => {
                self.set_session_headless(session_id, *headless);
                let rev = match sessions.get_actor(session_id) {
                    Ok(actor) => actor.summary().await.map(|s| s.state_rev).unwrap_or(0),
                    Err(_) => 0,
                };
                ServerResponse::CommandApplied {
                    command_id: CommandId::new(),
                    new_state_rev: rev,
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
            ClientRequest::GitStatus { workspace_root } => {
                let root = workspace_root.clone();
                match tokio::task::spawn_blocking(move || collect_git_workspace_status(&root)).await
                {
                    Ok(status) => ServerResponse::GitStatusResult { status },
                    Err(e) => err("ERR_GIT_STATUS", format!("git status join error: {e}")),
                }
            }
            ClientRequest::GitCheckoutBranch {
                command_id,
                workspace_root,
                branch,
                create,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "git checkout requires a verified human surface",
                    ));
                }
                let branch = match validate_git_ref_name(branch, "branch") {
                    Ok(b) => b,
                    Err(resp) => return Some(resp),
                };
                let root = workspace_root.clone();
                let create = *create;
                match tokio::task::spawn_blocking(move || {
                    if create {
                        run_git_args(&root, &["checkout", "-b", &branch])
                    } else {
                        run_git_args(&root, &["checkout", &branch])
                    }
                })
                .await
                {
                    Ok(Ok(_)) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: 1,
                    },
                    Ok(Err(e)) => err("ERR_GIT_CHECKOUT", e),
                    Err(e) => err("ERR_GIT_CHECKOUT", format!("git checkout join error: {e}")),
                }
            }
            ClientRequest::GitCreateWorktree {
                command_id,
                workspace_root,
                worktree_path,
                branch,
                base_ref,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "git worktree creation requires a verified human surface",
                    ));
                }
                let branch = match validate_git_ref_name(branch, "branch") {
                    Ok(b) => b,
                    Err(resp) => return Some(resp),
                };
                let base_ref = match base_ref {
                    Some(raw) if !raw.trim().is_empty() => {
                        match validate_git_ref_name(raw, "base_ref") {
                            Ok(b) => Some(b),
                            Err(resp) => return Some(resp),
                        }
                    }
                    _ => None,
                };
                let wt_raw = worktree_path.to_string_lossy();
                if wt_raw.trim().is_empty()
                    || wt_raw.trim_start().starts_with('-')
                    || wt_raw.contains('\0')
                {
                    return Some(err(
                        "ERR_INVALID_GIT_WORKTREE",
                        format!("invalid worktree_path: `{wt_raw}`"),
                    ));
                }
                let root = workspace_root.clone();
                let wt = worktree_path.clone();
                match tokio::task::spawn_blocking(move || {
                    GitWorktreePrEngine::new().create_worktree(
                        &root,
                        &wt,
                        &branch,
                        base_ref.as_deref(),
                    )
                })
                .await
                {
                    Ok(Ok(_)) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: 1,
                    },
                    Ok(Err(e)) => err("ERR_GIT_WORKTREE", e.to_string()),
                    Err(e) => err("ERR_GIT_WORKTREE", format!("git worktree join error: {e}")),
                }
            }
            ClientRequest::GitRemoveWorktree {
                command_id,
                workspace_root,
                worktree_path,
                force,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "git worktree removal requires a verified human surface",
                    ));
                }
                let wt_raw = worktree_path.to_string_lossy();
                if wt_raw.trim().is_empty()
                    || wt_raw.trim_start().starts_with('-')
                    || wt_raw.contains('\0')
                {
                    return Some(err(
                        "ERR_INVALID_GIT_WORKTREE",
                        format!("invalid worktree_path: `{wt_raw}`"),
                    ));
                }
                let root = workspace_root.clone();
                let wt = worktree_path.clone();
                let force = *force;
                match tokio::task::spawn_blocking(move || {
                    GitWorktreePrEngine::new().remove_worktree(&root, &wt, force)
                })
                .await
                {
                    Ok(Ok(())) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: 1,
                    },
                    Ok(Err(e)) => err("ERR_GIT_WORKTREE", e.to_string()),
                    Err(e) => err("ERR_GIT_WORKTREE", format!("git worktree join error: {e}")),
                }
            }
            ClientRequest::GitStageAndCommit {
                command_id,
                workspace_root,
                paths,
                message,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "git commit requires a verified human surface",
                    ));
                }
                let msg = message.trim().to_string();
                if msg.is_empty() {
                    return Some(err(
                        "ERR_INVALID_COMMIT_MESSAGE",
                        "commit message must not be empty",
                    ));
                }
                let root = workspace_root.clone();
                let paths = paths.clone();
                match tokio::task::spawn_blocking(move || -> Result<String, String> {
                    if paths.is_empty() {
                        run_git_args(&root, &["add", "-A"])?;
                    } else {
                        let mut args: Vec<&str> = Vec::with_capacity(paths.len() + 2);
                        args.push("add");
                        args.push("--");
                        for p in &paths {
                            args.push(p.as_str());
                        }
                        run_git_args(&root, &args)?;
                    }
                    GitWorktreePrEngine::new()
                        .commit_staged(&root, &msg, false)
                        .map_err(|e| e.to_string())
                })
                .await
                {
                    Ok(Ok(_commit_oid)) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: 1,
                    },
                    Ok(Err(e)) => err("ERR_GIT_COMMIT", e),
                    Err(e) => err("ERR_GIT_COMMIT", format!("git commit join error: {e}")),
                }
            }
            ClientRequest::GitMergeWorktree {
                repo_path,
                source_branch,
                target_branch,
                delete_source_worktree,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "git merge worktree requires a verified human surface",
                    ));
                }
                let src = match validate_git_ref_name(source_branch, "source_branch") {
                    Ok(b) => b,
                    Err(resp) => return Some(resp),
                };
                let dst = match validate_git_ref_name(target_branch, "target_branch") {
                    Ok(b) => b,
                    Err(resp) => return Some(resp),
                };
                let root = match crate::kernel::rpc::expand_tilde_path(repo_path) {
                    Ok(p) => p,
                    Err(msg) => return Some(err("ERR_INVALID_REPO_PATH", msg)),
                };
                let delete_wt = *delete_source_worktree;
                match tokio::task::spawn_blocking(move || {
                    git_merge_worktree_blocking(&root, &src, &dst, delete_wt)
                })
                .await
                {
                    Ok(resp) => resp,
                    Err(e) => err("ERR_GIT_MERGE", format!("git merge join error: {e}")),
                }
            }
            ClientRequest::GitPruneMergedBranches {
                repo_path,
                base_branch,
                dry_run,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "git prune merged branches requires a verified human surface",
                    ));
                }
                let base_opt = match base_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(raw) => match validate_git_ref_name(raw, "base_branch") {
                        Ok(b) => Some(b),
                        Err(resp) => return Some(resp),
                    },
                    None => None,
                };
                let root = match crate::kernel::rpc::expand_tilde_path(repo_path) {
                    Ok(p) => p,
                    Err(msg) => return Some(err("ERR_INVALID_REPO_PATH", msg)),
                };
                let dry = *dry_run;
                match tokio::task::spawn_blocking(move || {
                    git_prune_merged_branches_blocking(&root, base_opt.as_deref(), dry)
                })
                .await
                {
                    Ok(resp) => resp,
                    Err(e) => err("ERR_GIT_PRUNE", format!("git prune join error: {e}")),
                }
            }
            ClientRequest::GitPushBranch {
                repo_path,
                branch,
                set_upstream,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "git push requires a verified human surface",
                    ));
                }
                let branch_opt = match branch.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(raw) => match validate_git_ref_name(raw, "branch") {
                        Ok(b) => Some(b),
                        Err(resp) => return Some(resp),
                    },
                    None => None,
                };
                let root = match crate::kernel::rpc::expand_tilde_path(repo_path) {
                    Ok(p) => p,
                    Err(msg) => return Some(err("ERR_INVALID_REPO_PATH", msg)),
                };
                let set_up = *set_upstream;
                match tokio::time::timeout(
                    Duration::from_secs(30),
                    tokio::task::spawn_blocking(move || {
                        git_push_branch_blocking(&root, branch_opt.as_deref(), set_up)
                    }),
                )
                .await
                {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => err("ERR_GIT_PUSH", format!("git push join error: {e}")),
                    Err(_) => err("ERR_GIT_PUSH_TIMEOUT", "git push timed out after 30s"),
                }
            }
            ClientRequest::ReadWorkspaceFilePreview {
                workspace_root,
                rel_path,
                max_bytes,
            } => {
                let root = workspace_root.clone();
                let rel = rel_path.clone();
                let max_bytes = *max_bytes;
                match tokio::task::spawn_blocking(move || {
                    read_workspace_file_preview_safe(&root, &rel, max_bytes)
                })
                .await
                {
                    Ok(resp) => resp,
                    Err(e) => err(
                        "ERR_PREVIEW_READ",
                        format!("workspace file preview join error: {e}"),
                    ),
                }
            }
            ClientRequest::ResolveToolIcon {
                tool_name,
                arguments_preview,
                output_preview,
                workspace_root,
            } => {
                let fallback_name = tool_name.trim().to_string();
                let meta = match tokio::time::timeout(
                    Duration::from_secs(4),
                    self.resolve_tool_icon_auto(
                        tool_name,
                        arguments_preview.as_deref(),
                        output_preview.as_deref(),
                        workspace_root.as_deref(),
                    ),
                )
                .await
                {
                    Ok(meta) => meta,
                    Err(_) => ToolIconRuntimeMeta {
                        tool_name: fallback_name,
                        source: ToolIconSource::BuiltinSemantic,
                        icon_url: None,
                        semantic_icon: "wrench".into(),
                        target_label: None,
                        accent_color: Some("#94a3b8".into()),
                    },
                };
                ServerResponse::ResolvedToolIcon { meta }
            }
            _ => return None,
        };
        Some(resp)
    }

    fn icon_cache_dir(&self) -> PathBuf {
        self.vault
            .vault_path()
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("icon_cache")
    }

    fn data_dir(&self) -> PathBuf {
        self.vault
            .vault_path()
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    }

    /// Automatically resolves runtime tool icon metadata from RWI target app, Skill metadata,
    /// MCP service manifest/origin, or built-in Nexus kernel semantics (zero manual config).
    pub(crate) async fn resolve_tool_icon_auto(
        &self,
        tool_name: &str,
        arguments_preview: Option<&str>,
        output_preview: Option<&str>,
        workspace_root: Option<&Path>,
    ) -> ToolIconRuntimeMeta {
        let trimmed = tool_name.trim();
        let lower = trimmed.to_ascii_lowercase();

        // 1. RWI Computer Use -> dynamic target macOS App / browser icon ONLY when bound to a real app/window
        if is_rwi_tool_name(&lower) {
            let is_meta_or_discovery = is_rwi_meta_or_discovery_call(&lower, arguments_preview);
            let target_app = if is_meta_or_discovery {
                None
            } else {
                extract_rwi_target_app(arguments_preview, output_preview)
            };
            let target_domain = if is_meta_or_discovery {
                None
            } else {
                extract_url_host(arguments_preview)
                    .or_else(|| extract_url_host(output_preview))
            };
            if target_app.is_none() && target_domain.is_none() {
                return ToolIconRuntimeMeta {
                    tool_name: trimmed.to_string(),
                    source: ToolIconSource::RwiDynamicApp,
                    icon_url: None,
                    semantic_icon: "monitor".into(),
                    target_label: Some("macOS Desktop".into()),
                    accent_color: Some("#38bdf8".into()),
                };
            }
            let display_label = target_app
                .clone()
                .or_else(|| target_domain.clone())
                .unwrap_or_else(|| "macOS Desktop".into());
            let cache_dir = self.icon_cache_dir();
            let (icon_url, semantic_icon, accent) = resolve_rwi_app_visual_with_cache(
                target_app.as_deref(),
                target_domain.as_deref(),
                &cache_dir,
            )
            .await;
            return ToolIconRuntimeMeta {
                tool_name: trimmed.to_string(),
                source: ToolIconSource::RwiDynamicApp,
                icon_url,
                semantic_icon,
                target_label: Some(display_label),
                accent_color: Some(accent),
            };
        }

        // 2. Skill metadata -> `icon.svg` / `icon.png` or `SKILL.md` frontmatter `icon:`
        if let Some(skill_id) = extract_skill_id(trimmed, arguments_preview) {
            let (icon_url, semantic_icon) =
                resolve_skill_dir_icon(&skill_id, workspace_root);
            return ToolIconRuntimeMeta {
                tool_name: trimmed.to_string(),
                source: ToolIconSource::SkillMetadata,
                icon_url,
                semantic_icon,
                target_label: Some(skill_id),
                accent_color: Some("#a78bfa".into()),
            };
        }

        // 3. MCP server tools (`mcp__<server>__<tool>`, `mcp_<server>_<tool>`, or `<server>__<tool>`)
        if let Some(server_id) = extract_mcp_server_id(trimmed) {
            let data_dir = self.data_dir();
            let external_cfg = self.external_mcp.config(&server_id);
            let mut icon_url: Option<String> = resolve_mcp_manifest_or_config_icon(
                &server_id,
                Some(&data_dir),
                workspace_root,
                external_cfg.as_ref(),
            );
            if icon_url.is_none()
                && let Some(cfg) = external_cfg.as_ref()
                && let ExternalMcpTransport::StreamableHttp { ref url, .. } = cfg.transport
            {
                icon_url = derive_http_origin_favicon(url);
            }
            let (semantic_icon, accent) = builtin_mcp_visual(&server_id);
            return ToolIconRuntimeMeta {
                tool_name: trimmed.to_string(),
                source: ToolIconSource::McpService,
                icon_url,
                semantic_icon: semantic_icon.into(),
                target_label: Some(server_id),
                accent_color: Some(accent.into()),
            };
        }

        // 4. Built-in Nexus kernel tool semantics
        let bare = lower.rsplit("__").next().unwrap_or(&lower);
        let (semantic_icon, accent) = match bare {
            "fs_read" | "fs_write" | "fs_edit_cas" => ("file-code", "#60a5fa"),
            "grep" | "glob" => ("search", "#34d399"),
            "pty_exec" | "pty_poll" | "pty_write" | "pty_kill" | "pty_list" => ("terminal", "#f59e0b"),
            "web_search" | "web_fetch" => ("globe", "#38bdf8"),
            "rag_query" | "rag_index" => ("database", "#c084fc"),
            "code_intel" => ("braces", "#2dd4bf"),
            "dispatch_subagent" => ("git-branch", "#f472b6"),
            "ask_user_question" => ("help-circle", "#fbbf24"),
            _ => ("wrench", "#94a3b8"),
        };
        ToolIconRuntimeMeta {
            tool_name: trimmed.to_string(),
            source: ToolIconSource::BuiltinSemantic,
            icon_url: None,
            semantic_icon: semantic_icon.into(),
            target_label: None,
            accent_color: Some(accent.into()),
        }
    }
}

fn git_branch_exists(repo_root: &Path, branch: &str) -> bool {
    let ref_name = format!("refs/heads/{branch}");
    run_git_args(repo_root, &["rev-parse", "--verify", &ref_name]).is_ok()
}

fn ensure_git_identity_args(repo_root: &Path) -> Vec<&'static str> {
    let has_name = run_git_args(repo_root, &["config", "--get", "user.name"])
        .ok()
        .is_some_and(|s| !s.trim().is_empty());
    let has_email = run_git_args(repo_root, &["config", "--get", "user.email"])
        .ok()
        .is_some_and(|s| !s.trim().is_empty());
    let mut args = Vec::new();
    if !has_name {
        args.extend(["-c", "user.name=Nexus Harness"]);
    }
    if !has_email {
        args.extend(["-c", "user.email=nexus@local"]);
    }
    args
}

pub(crate) fn git_merge_worktree_blocking(
    repo_path: &Path,
    source_branch: &str,
    target_branch: &str,
    delete_source_worktree: bool,
) -> ServerResponse {
    if !repo_path.is_dir() {
        return err(
            "ERR_INVALID_REPO_PATH",
            format!("repository directory does not exist: {}", repo_path.display()),
        );
    }
    if source_branch == target_branch {
        return err(
            "ERR_GIT_MERGE_SAME_BRANCH",
            format!("source_branch and target_branch must differ (`{source_branch}`)"),
        );
    }
    let repo_root = match run_git_args(repo_path, &["rev-parse", "--show-toplevel"]) {
        Ok(top) => PathBuf::from(top.trim()),
        Err(e) => return err("ERR_NOT_A_GIT_REPO", e),
    };
    if !git_branch_exists(&repo_root, source_branch) {
        return err(
            "ERR_GIT_BRANCH_NOT_FOUND",
            format!("source branch `{source_branch}` does not exist"),
        );
    }
    if !git_branch_exists(&repo_root, target_branch) {
        return err(
            "ERR_GIT_BRANCH_NOT_FOUND",
            format!("target branch `{target_branch}` does not exist"),
        );
    }

    let engine = GitWorktreePrEngine::new();
    let worktrees = engine.list_worktrees(&repo_root).unwrap_or_default();
    let merge_cwd = worktrees
        .iter()
        .find(|wt| wt.branch.as_deref() == Some(target_branch))
        .map(|wt| wt.path.clone())
        .unwrap_or_else(|| repo_root.clone());

    let current_in_merge_cwd = run_git_args(&merge_cwd, &["symbolic-ref", "--short", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string());
    if current_in_merge_cwd.as_deref() != Some(target_branch)
        && let Err(e) = run_git_args(&merge_cwd, &["checkout", target_branch])
    {
        return err("ERR_GIT_CHECKOUT", e);
    }

    let merge_msg = format!("Merge branch '{source_branch}' into {target_branch}");
    let mut merge_args = ensure_git_identity_args(&merge_cwd);
    merge_args.extend(["merge", "--no-ff", "-m", &merge_msg, source_branch]);
    match run_git_args(&merge_cwd, &merge_args) {
        Ok(out) => {
            let mut notes = vec![format!(
                "Merged `{source_branch}` into `{target_branch}` ({})",
                out.lines().next().unwrap_or("ok").trim()
            )];
            if delete_source_worktree {
                let latest_wts = engine.list_worktrees(&repo_root).unwrap_or_default();
                let main_wt_canon = latest_wts
                    .first()
                    .and_then(|w| std::fs::canonicalize(&w.path).ok())
                    .or_else(|| std::fs::canonicalize(&repo_root).ok());
                for wt in latest_wts.iter().skip(1) {
                    if wt.branch.as_deref() == Some(source_branch) {
                        let wt_canon = std::fs::canonicalize(&wt.path).ok();
                        if wt_canon != main_wt_canon
                            && engine
                                .remove_worktree(&repo_root, &wt.path, false)
                                .or_else(|_| engine.remove_worktree(&repo_root, &wt.path, true))
                                .is_ok()
                        {
                            notes.push(format!("removed worktree {}", wt.path.display()));
                        }
                    }
                }
                if source_branch != "main"
                    && source_branch != "master"
                    && run_git_args(&merge_cwd, &["branch", "-d", source_branch]).is_ok()
                {
                    notes.push(format!("deleted branch `{source_branch}`"));
                }
            }
            let status = collect_git_workspace_status(&repo_root);
            ServerResponse::GitMergeWorktreeResult {
                merged: true,
                source_branch: source_branch.to_string(),
                target_branch: target_branch.to_string(),
                conflicts: Vec::new(),
                summary: notes.join("; "),
                status,
            }
        }
        Err(merge_err) => {
            let conflicts: Vec<String> =
                run_git_args(&merge_cwd, &["diff", "--name-only", "--diff-filter=U"])
                    .unwrap_or_default()
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            let _ = run_git_args(&merge_cwd, &["merge", "--abort"]);
            let status = collect_git_workspace_status(&repo_root);
            let summary = if conflicts.is_empty() {
                format!("Merge aborted: {merge_err}")
            } else {
                format!(
                    "Merge aborted cleanly due to {} conflicting file(s): {}",
                    conflicts.len(),
                    conflicts.join(", ")
                )
            };
            ServerResponse::GitMergeWorktreeResult {
                merged: false,
                source_branch: source_branch.to_string(),
                target_branch: target_branch.to_string(),
                conflicts,
                summary,
                status,
            }
        }
    }
}

pub(crate) fn git_prune_merged_branches_blocking(
    repo_path: &Path,
    base_branch_opt: Option<&str>,
    dry_run: bool,
) -> ServerResponse {
    if !repo_path.is_dir() {
        return err(
            "ERR_INVALID_REPO_PATH",
            format!("repository directory does not exist: {}", repo_path.display()),
        );
    }
    let repo_root = match run_git_args(repo_path, &["rev-parse", "--show-toplevel"]) {
        Ok(top) => PathBuf::from(top.trim()),
        Err(e) => return err("ERR_NOT_A_GIT_REPO", e),
    };
    let head_branch = run_git_args(&repo_root, &["symbolic-ref", "--short", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let base_branch = match base_branch_opt {
        Some(b) => {
            if !git_branch_exists(&repo_root, b) {
                return err(
                    "ERR_GIT_BRANCH_NOT_FOUND",
                    format!("base branch `{b}` does not exist"),
                );
            }
            b.to_string()
        }
        None => {
            if git_branch_exists(&repo_root, "main") {
                "main".to_string()
            } else if git_branch_exists(&repo_root, "master") {
                "master".to_string()
            } else if let Some(h) = head_branch.clone() {
                h
            } else {
                return err("ERR_GIT_NO_BASE_BRANCH", "unable to determine base branch");
            }
        }
    };

    let mut protected: HashSet<String> = HashSet::from([
        "main".to_string(),
        "master".to_string(),
        base_branch.clone(),
    ]);
    if let Some(ref h) = head_branch {
        protected.insert(h.clone());
    }

    let merged_raw = run_git_args(
        &repo_root,
        &["branch", "--merged", &base_branch, "--format=%(refname:short)"],
    )
    .unwrap_or_default();
    let merged_branches: Vec<String> = merged_raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !protected.contains(*s))
        .map(str::to_string)
        .collect();

    let active_raw = run_git_args(
        &repo_root,
        &[
            "branch",
            "--no-merged",
            &base_branch,
            "--format=%(refname:short)",
        ],
    )
    .unwrap_or_default();
    let active_branches: Vec<String> = active_raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let mut pruned_branches = Vec::new();
    let mut pruned_worktrees = Vec::new();
    if !dry_run && !merged_branches.is_empty() {
        let merged_set: HashSet<&str> = merged_branches.iter().map(String::as_str).collect();
        let engine = GitWorktreePrEngine::new();
        let worktrees = engine.list_worktrees(&repo_root).unwrap_or_default();
        let main_wt_canon = worktrees
            .first()
            .and_then(|w| std::fs::canonicalize(&w.path).ok())
            .or_else(|| std::fs::canonicalize(&repo_root).ok());
        for wt in worktrees.iter().skip(1) {
            if let Some(ref br) = wt.branch
                && merged_set.contains(br.as_str())
            {
                let wt_canon = std::fs::canonicalize(&wt.path).ok();
                if wt_canon != main_wt_canon
                    && engine
                        .remove_worktree(&repo_root, &wt.path, false)
                        .or_else(|_| engine.remove_worktree(&repo_root, &wt.path, true))
                        .is_ok()
                {
                    pruned_worktrees.push(wt.path.to_string_lossy().into_owned());
                }
            }
        }
        for br in &merged_branches {
            if run_git_args(&repo_root, &["branch", "-d", br]).is_ok() {
                pruned_branches.push(br.clone());
            }
        }
        let _ = run_git_args(&repo_root, &["worktree", "prune"]);
    }

    let status = collect_git_workspace_status(&repo_root);
    ServerResponse::GitPruneMergedResult {
        base_branch,
        active_branches,
        merged_branches,
        pruned_branches,
        pruned_worktrees,
        dry_run,
        status,
    }
}

pub(crate) fn git_push_branch_blocking(
    repo_path: &Path,
    branch_opt: Option<&str>,
    set_upstream: bool,
) -> ServerResponse {
    if !repo_path.is_dir() {
        return err(
            "ERR_INVALID_REPO_PATH",
            format!("repository directory does not exist: {}", repo_path.display()),
        );
    }
    let repo_root = match run_git_args(repo_path, &["rev-parse", "--show-toplevel"]) {
        Ok(top) => PathBuf::from(top.trim()),
        Err(e) => return err("ERR_NOT_A_GIT_REPO", e),
    };
    let branch = match branch_opt {
        Some(b) => b.to_string(),
        None => match run_git_args(&repo_root, &["symbolic-ref", "--short", "HEAD"]) {
            Ok(b) if !b.trim().is_empty() => b.trim().to_string(),
            _ => return err("ERR_GIT_DETACHED_HEAD", "cannot push detached HEAD without explicit branch"),
        },
    };
    let res = if set_upstream {
        run_git_args(&repo_root, &["push", "-u", "origin", &branch])
    } else {
        run_git_args(&repo_root, &["push", "origin", &branch])
    };
    let status = collect_git_workspace_status(&repo_root);
    match res {
        Ok(out) => {
            let detail = out.trim();
            ServerResponse::GitActionResult {
                ok: true,
                summary: if detail.is_empty() {
                    format!("Pushed `{branch}` to origin")
                } else {
                    format!("Pushed `{branch}` to origin: {detail}")
                },
                status,
            }
        }
        Err(e) => ServerResponse::GitActionResult {
            ok: false,
            summary: e,
            status,
        },
    }
}

const DEFAULT_WORKSPACE_PREVIEW_MAX_BYTES: usize = 256 * 1024;
const HARD_WORKSPACE_PREVIEW_MAX_BYTES: usize = 512 * 1024;
const MAX_ICON_ASSET_BYTES: usize = 128 * 1024;

/// Strictly confined read-only workspace file preview:
/// blocks `..` traversal, external symlinks, L2 sensitive credential files (`.env`, private keys),
/// binary files, and caps payload size cleanly (default 256 KiB).
pub(crate) fn read_workspace_file_preview_safe(
    workspace_root: &Path,
    rel_path: &str,
    max_bytes: Option<usize>,
) -> ServerResponse {
    use std::path::Component;

    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return err(
            "ERR_INVALID_PREVIEW_PATH",
            "rel_path must be a non-empty workspace-relative path",
        );
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return err(
            "ERR_WORKSPACE_ESCAPE",
            format!("relative path escapes workspace boundary: {trimmed}"),
        );
    }
    if is_l2_sensitive_preview_path(trimmed) {
        return err(
            "ERR_L2_SENSITIVE_FILE_BLOCKED",
            format!("read-only preview blocked for L2 sensitive file: {trimmed}"),
        );
    }
    let confined = match resolve_confined_path(workspace_root, trimmed) {
        Ok(p) => p,
        Err(e) => return err("ERR_WORKSPACE_ESCAPE", e.to_string()),
    };
    let canon_root = std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    if let Ok(stripped) = confined.strip_prefix(&canon_root) {
        let stripped_str = stripped.to_string_lossy().replace('\\', "/");
        if is_l2_sensitive_preview_path(&stripped_str) {
            return err(
                "ERR_L2_SENSITIVE_FILE_BLOCKED",
                format!("resolved target blocked as L2 sensitive file: {stripped_str}"),
            );
        }
    }
    if !confined.exists() {
        return err("ERR_FILE_NOT_FOUND", format!("file not found: {trimmed}"));
    }
    if !confined.is_file() {
        return err(
            "ERR_NOT_A_FILE",
            format!("preview target is not a regular file: {trimmed}"),
        );
    }
    let cap = max_bytes
        .unwrap_or(DEFAULT_WORKSPACE_PREVIEW_MAX_BYTES)
        .clamp(1024, HARD_WORKSPACE_PREVIEW_MAX_BYTES);
    let raw = match std::fs::read(&confined) {
        Ok(b) => b,
        Err(e) => return err("ERR_FILE_READ", format!("failed to read `{trimmed}`: {e}")),
    };
    let probe = raw.len().min(8192);
    if raw[..probe].contains(&0) {
        return err(
            "ERR_BINARY_FILE_PREVIEW",
            format!("binary file preview is not supported: {trimmed}"),
        );
    }
    let full_text = String::from_utf8_lossy(&raw);
    let total_lines = if full_text.is_empty() {
        0
    } else {
        full_text.lines().count()
    };
    let truncated = raw.len() > cap;
    let content = if truncated {
        let mut end = cap.min(full_text.len());
        while end > 0 && !full_text.is_char_boundary(end) {
            end -= 1;
        }
        full_text[..end].to_string()
    } else {
        full_text.into_owned()
    };
    let normalized = confined
        .strip_prefix(&canon_root)
        .unwrap_or(rel)
        .to_string_lossy()
        .replace('\\', "/");
    ServerResponse::WorkspaceFilePreview {
        language: infer_preview_language(&normalized),
        path: normalized,
        content,
        total_lines,
        truncated,
    }
}

fn is_rwi_tool_name(lower: &str) -> bool {
    lower.starts_with("computer.")
        || lower.starts_with("computer_")
        || lower.starts_with("browser.")
        || lower.starts_with("browser_")
        || lower.starts_with("rwi_")
        || lower.contains("nexus-computer-use")
        || lower.contains("real_world_interaction")
}

fn is_rwi_meta_or_discovery_call(tool_name_lower: &str, arguments_preview: Option<&str>) -> bool {
    let bare = tool_name_lower
        .strip_prefix("mcp__nexus-computer-use__")
        .unwrap_or(tool_name_lower);
    if matches!(
        bare,
        "computer_use_status"
            | "computer_use_route"
            | "computer_use_targets"
            | "computer_use_describe"
            | "computer_use_emergency_stop"
            | "computer.targets"
            | "computer_discover"
            | "computer_targets"
            | "computer_resolve"
            | "computer.discover"
            | "computer.live"
            | "computer.operation"
            | "computer.cancel"
            | "computer.result"
            | "computer.resolve"
            | "computer.pointer_feedback"
    ) {
        return true;
    }
    if bare == "computer_use_call"
        && let Some(raw) = arguments_preview
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw)
        && let Some(inner) = val.get("tool_name").and_then(|v| v.as_str())
    {
        let norm = inner.trim().to_ascii_lowercase().replace('_', ".");
        return matches!(
            norm.as_str(),
            "computer.targets"
                | "computer.discover"
                | "computer.live"
                | "computer.operation"
                | "computer.cancel"
                | "computer.result"
                | "computer.resolve"
                | "computer.pointer.feedback"
        );
    }
    false
}

fn extract_structured_rwi_app(val: &serde_json::Value, depth: usize) -> Option<String> {
    if depth > 4 {
        return None;
    }
    let obj = val.as_object()?;
    for key in [
        "app_name",
        "owner_name",
        "app",
        "application",
        "target_app",
        "bundle_name",
        "process_name",
    ] {
        if let Some(s) = obj.get(key).and_then(|v| v.as_str()).map(str::trim)
            && !s.is_empty()
        {
            return Some(normalize_macos_app_name(s));
        }
    }
    if let Some(bundle) = obj.get("bundle_id").and_then(|v| v.as_str()).map(str::trim)
        && !bundle.is_empty()
    {
        return Some(bundle_id_to_app_name(bundle));
    }
    // Check nested structured containers (e.g., computer_use_call { arguments: {...} } or bound window payload),
    // but NEVER scan arbitrary arrays/keys like `notes`, `cursor`, or `terminal`.
    for container_key in ["arguments", "output", "window", "target_window", "bound_window"] {
        if let Some(child) = obj.get(container_key)
            && let Some(found) = extract_structured_rwi_app(child, depth + 1)
        {
            return Some(found);
        }
    }
    None
}

pub(crate) fn extract_rwi_target_app(
    arguments_preview: Option<&str>,
    output_preview: Option<&str>,
) -> Option<String> {
    for raw in [arguments_preview, output_preview].into_iter().flatten() {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw)
            && let Some(app) = extract_structured_rwi_app(&val, 0)
        {
            return Some(app);
        }
    }
    None
}

fn normalize_macos_app_name(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(".app");
    if trimmed.contains('.') && trimmed.starts_with("com.") {
        return bundle_id_to_app_name(trimmed);
    }
    trimmed.to_string()
}

fn bundle_id_to_app_name(bundle_id: &str) -> String {
    match bundle_id.to_ascii_lowercase().as_str() {
        "com.apple.safari" => "Safari".into(),
        "com.google.chrome" => "Google Chrome".into(),
        "company.thebrowser.browser" => "Arc".into(),
        "com.apple.finder" => "Finder".into(),
        "com.apple.dt.xcode" => "Xcode".into(),
        "com.apple.terminal" => "Terminal".into(),
        "com.googlecode.iterm2" => "iTerm2".into(),
        "com.tinyspeck.slackmacgap" => "Slack".into(),
        "com.tencent.xinwechat" => "WeChat".into(),
        "com.microsoft.vscode" => "Visual Studio Code".into(),
        "com.figma.desktop" => "Figma".into(),
        "com.linear" => "Linear".into(),
        "notion.id" => "Notion".into(),
        _ => bundle_id
            .rsplit('.')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(bundle_id)
            .to_string(),
    }
}

fn extract_url_host(raw: Option<&str>) -> Option<String> {
    let text = raw?;
    let idx = text.find("https://").or_else(|| text.find("http://"))?;
    let after = &text[idx..];
    let scheme_end = after.find("://")? + 3;
    let rest = &after[scheme_end..];
    let host_end = rest
        .find(['/', '?', '#', '"', '\'', ' ', ')', '}'])
        .unwrap_or(rest.len());
    let host = rest[..host_end].trim();
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

fn derive_http_origin_favicon(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let scheme_idx = trimmed.find("://")?;
    let scheme = &trimmed[..scheme_idx];
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest = &trimmed[scheme_idx + 3..];
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{authority}/favicon.ico"))
}

fn default_icon_cache_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("NEXUS_DATA_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir).join("icon_cache");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".nexus/icon_cache");
    }
    std::env::temp_dir().join("nexus_icon_cache")
}

#[cfg_attr(not(test), allow(dead_code))]
async fn resolve_rwi_app_visual(
    app_name: Option<&str>,
    domain: Option<&str>,
) -> (Option<String>, String, String) {
    let cache_dir = default_icon_cache_dir();
    resolve_rwi_app_visual_with_cache(app_name, domain, &cache_dir).await
}

async fn resolve_rwi_app_visual_with_cache(
    app_name: Option<&str>,
    domain: Option<&str>,
    cache_dir: &Path,
) -> (Option<String>, String, String) {
    if let Some(app) = app_name {
        if let Some(data_uri) = load_macos_app_bundle_icon_data_uri_with_cache(app, cache_dir).await {
            return (Some(data_uri), "app-window".into(), "#38bdf8".into());
        }
        let (code, bg, fg, semantic) = match app.to_ascii_lowercase().as_str() {
            "safari" => ("SF", "#0284c7", "#ffffff", "globe"),
            "google chrome" => ("CH", "#2563eb", "#ffffff", "globe"),
            "arc" => ("AR", "#4f46e5", "#ffffff", "globe"),
            "finder" => ("FN", "#0ea5e9", "#ffffff", "folder"),
            "xcode" => ("XC", "#1d4ed8", "#ffffff", "hammer"),
            "terminal" | "iterm2" => ("TM", "#18181b", "#4ade80", "terminal"),
            "slack" => ("SL", "#7c3aed", "#ffffff", "message-square"),
            "wechat" => ("WX", "#16a34a", "#ffffff", "message-circle"),
            "figma" => ("FG", "#ec4899", "#ffffff", "pen-tool"),
            "linear" => ("LN", "#4338ca", "#ffffff", "layers"),
            "notion" => ("NT", "#27272a", "#fafafa", "file-text"),
            "cursor" | "visual studio code" => ("VS", "#0284c7", "#ffffff", "code-2"),
            _ => ("AP", "#0f766e", "#ffffff", "app-window"),
        };
        return (
            Some(build_svg_badge_data_uri(code, bg, fg)),
            semantic.into(),
            bg.into(),
        );
    }
    if let Some(host) = domain {
        let code: String = host
            .trim_start_matches("www.")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase();
        let badge = if code.is_empty() { "WB" } else { code.as_str() };
        return (
            Some(build_svg_badge_data_uri(badge, "#0284c7", "#ffffff")),
            "globe".into(),
            "#38bdf8".into(),
        );
    }
    (None, "monitor".into(), "#38bdf8".into())
}

#[cfg(target_os = "macos")]
static MACOS_APP_ICON_MEM_CACHE: OnceLock<parking_lot::Mutex<HashMap<String, Option<String>>>> =
    OnceLock::new();

#[allow(dead_code)]
async fn load_macos_app_bundle_icon_data_uri(app_name: &str) -> Option<String> {
    let cache_dir = default_icon_cache_dir();
    load_macos_app_bundle_icon_data_uri_with_cache(app_name, &cache_dir).await
}

async fn load_macos_app_bundle_icon_data_uri_with_cache(
    app_name: &str,
    cache_dir: &Path,
) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let clean = app_name.trim().trim_end_matches(".app");
        if clean.is_empty() || clean.contains('/') || clean.contains('\\') || clean.contains("..") {
            return None;
        }
        let cache = MACOS_APP_ICON_MEM_CACHE.get_or_init(|| parking_lot::Mutex::new(HashMap::new()));
        let mem_key = format!("{}::{}", cache_dir.display(), clean.to_ascii_lowercase());
        if let Some(cached) = cache.lock().get(&mem_key) {
            return cached.clone();
        }
        let resolved = extract_macos_app_bundle_icon_uncached(clean, cache_dir).await;
        cache.lock().insert(mem_key, resolved.clone());
        resolved
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app_name, cache_dir);
        None
    }
}

#[cfg(target_os = "macos")]
async fn extract_macos_app_bundle_icon_uncached(clean_app: &str, cache_dir: &Path) -> Option<String> {
    let mut bundles = vec![
        PathBuf::from("/Applications").join(format!("{clean_app}.app")),
        PathBuf::from("/System/Applications").join(format!("{clean_app}.app")),
        PathBuf::from("/System/Applications/Utilities").join(format!("{clean_app}.app")),
        PathBuf::from("/System/Library/CoreServices").join(format!("{clean_app}.app")),
    ];
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        bundles.push(PathBuf::from(home).join("Applications").join(format!("{clean_app}.app")));
    }

    for bundle in bundles {
        if !bundle.is_dir() {
            continue;
        }
        if let Some(icns_path) = locate_macos_bundle_icns(&bundle, clean_app).await
            && let Some(uri) = rasterize_icns_to_cached_png_data_uri(clean_app, &icns_path, cache_dir).await
        {
            return Some(uri);
        }
        let res_dir = bundle.join("Contents/Resources");
        if res_dir.is_dir() {
            for icon_file in ["AppIcon.png", "icon.png", "icon.svg", "AppIcon.svg"] {
                let p = res_dir.join(icon_file);
                if let Some(uri) = read_icon_file_as_data_uri(&p) {
                    return Some(uri);
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
async fn locate_macos_bundle_icns(bundle_dir: &Path, clean_app: &str) -> Option<PathBuf> {
    let res_dir = bundle_dir.join("Contents/Resources");
    if !res_dir.is_dir() {
        return None;
    }
    let plist_path = bundle_dir.join("Contents/Info.plist");
    if plist_path.is_file() {
        for key in ["CFBundleIconFile", "CFBundleIconName"] {
            if let Some(icon_name) = read_plist_string_key(&plist_path, key).await {
                let icon_name = icon_name.trim();
                if !icon_name.is_empty()
                    && !icon_name.contains('/')
                    && !icon_name.contains('\\')
                    && !icon_name.contains("..")
                {
                    let direct = res_dir.join(icon_name);
                    if direct.is_file()
                        && direct
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("icns"))
                    {
                        return Some(direct);
                    }
                    let with_ext = res_dir.join(format!("{icon_name}.icns"));
                    if with_ext.is_file() {
                        return Some(with_ext);
                    }
                }
            }
        }
    }
    // Scan `Contents/Resources/*.icns` deterministically.
    let mut icns_files: Vec<PathBuf> = std::fs::read_dir(&res_dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("icns"))
        })
        .collect();
    if icns_files.is_empty() {
        return None;
    }
    let app_low = clean_app.to_ascii_lowercase();
    icns_files.sort_by(|a, b| {
        let rank = |p: &Path| -> u8 {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if stem == app_low {
                0
            } else if stem.starts_with("appicon") {
                1
            } else {
                2
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    icns_files.into_iter().next()
}

#[cfg(target_os = "macos")]
async fn read_plist_string_key(plist_path: &Path, key: &str) -> Option<String> {
    if let Ok(raw) = std::fs::read_to_string(plist_path) {
        let needle = format!("<key>{key}</key>");
        if let Some(idx) = raw.find(&needle) {
            let after = &raw[idx + needle.len()..];
            if let Some(s_start) = after.find("<string>")
                && let Some(s_end) = after[s_start + 8..].find("</string>")
            {
                let val = after[s_start + 8..s_start + 8 + s_end].trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    let mut cmd = tokio::process::Command::new("/usr/bin/plutil");
    cmd.args(["-extract", key, "raw", "-o", "-"])
        .arg(plist_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let child = cmd.spawn().ok()?;
    let out = tokio::time::timeout(Duration::from_secs(4), child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if val.is_empty() { None } else { Some(val) }
}

#[cfg(target_os = "macos")]
async fn rasterize_icns_to_cached_png_data_uri(
    clean_app: &str,
    icns_path: &Path,
    cache_dir: &Path,
) -> Option<String> {
    let meta = std::fs::metadata(icns_path).ok()?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key_input = format!("{}|{}|{}", icns_path.display(), meta.len(), mtime_secs);
    let hash = crate::kernel::sha256_hex(key_input.as_bytes());
    let safe_app: String = clean_app
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    let cache_png = cache_dir.join(format!("{safe_app}_{}.png", &hash[..16]));
    if cache_png.is_file()
        && let Some(uri) = read_icon_file_as_data_uri(&cache_png)
    {
        return Some(uri);
    }
    std::fs::create_dir_all(cache_dir).ok()?;
    let tmp_png = cache_dir.join(format!(".{safe_app}_{}.tmp.png", ulid::Ulid::new()));
    let mut cmd = tokio::process::Command::new("/usr/bin/sips");
    cmd.args(["-s", "format", "png", "-z", "64", "64"])
        .arg(icns_path)
        .arg("--out")
        .arg(&tmp_png)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let status = match cmd.spawn() {
        Ok(mut child) => match tokio::time::timeout(Duration::from_secs(4), child.wait()).await {
            Ok(Ok(st)) => st,
            _ => {
                let _ = std::fs::remove_file(&tmp_png);
                return None;
            }
        },
        Err(_) => {
            let _ = std::fs::remove_file(&tmp_png);
            return None;
        }
    };
    if !status.success() {
        let _ = std::fs::remove_file(&tmp_png);
        return None;
    }
    if std::fs::rename(&tmp_png, &cache_png).is_ok() {
        read_icon_file_as_data_uri(&cache_png)
    } else {
        let fallback = read_icon_file_as_data_uri(&tmp_png);
        let _ = std::fs::remove_file(&tmp_png);
        fallback
    }
}

fn extract_skill_id(tool_name: &str, arguments_preview: Option<&str>) -> Option<String> {
    let lower = tool_name.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("skill:") {
        let id = rest.trim();
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    if let Some(rest) = lower.strip_prefix("skill__") {
        let id = rest.split("__").next().unwrap_or("").trim();
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    if lower == "invoke_skill"
        && let Some(raw) = arguments_preview
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw)
        && let Some(id) = val
            .get("skill_id")
            .or_else(|| val.get("skill"))
            .or_else(|| val.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
        && !id.is_empty()
    {
        return Some(id.to_string());
    }
    None
}

fn resolve_skill_dir_icon(
    skill_id: &str,
    workspace_root: Option<&Path>,
) -> (Option<String>, String) {
    if skill_id.contains("..") || skill_id.contains('/') || skill_id.contains('\\') {
        return (None, "sparkles".into());
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(root) = workspace_root {
        dirs.push(root.join(".agents/skills").join(skill_id));
        dirs.push(root.join(".claude/skills").join(skill_id));
        dirs.push(root.join("skills").join(skill_id));
    }
    if let Ok(home) = std::env::var("HOME") {
        let home_dir = PathBuf::from(home);
        dirs.push(home_dir.join(".agents/skills").join(skill_id));
        dirs.push(home_dir.join(".claude/skills").join(skill_id));
    }
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for name in ["icon.svg", "icon.png", "logo.svg", "logo.png"] {
            if let Some(uri) = read_icon_file_as_data_uri(&dir.join(name)) {
                return (Some(uri), "sparkles".into());
            }
        }
        if let Ok(md) = std::fs::read_to_string(dir.join("SKILL.md"))
            && let Some(icon_val) = parse_skill_frontmatter_icon(&md)
        {
            if icon_val.starts_with("https://") || icon_val.starts_with("data:image/") {
                return (Some(icon_val), "sparkles".into());
            }
            if !icon_val.contains("..")
                && let Some(uri) = read_icon_file_as_data_uri(&dir.join(&icon_val))
            {
                return (Some(uri), "sparkles".into());
            }
            return (None, icon_val);
        }
    }
    (None, "sparkles".into())
}

fn parse_skill_frontmatter_icon(markdown: &str) -> Option<String> {
    let mut lines = markdown.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(rest) = trimmed
            .strip_prefix("icon_url:")
            .or_else(|| trimmed.strip_prefix("icon:"))
        {
            let cleaned = rest.trim().trim_matches('"').trim_matches('\'').trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn extract_mcp_server_id(tool_name: &str) -> Option<String> {
    if let Some(rest) = tool_name.strip_prefix("mcp__") {
        let server = rest.split("__").next()?.trim();
        if !server.is_empty() {
            return Some(server.to_string());
        }
    }
    if let Some(rest) = tool_name.strip_prefix("mcp_")
        && let Some((server, tool)) = rest.split_once('_')
    {
        let server = server.trim();
        let tool = tool.trim();
        if !server.is_empty() && !tool.is_empty() {
            return Some(server.to_string());
        }
    }
    if let Some((prefix, _)) = tool_name.split_once("__") {
        let server = prefix.trim();
        if !server.is_empty() {
            return Some(server.to_string());
        }
    }
    None
}

fn extract_icon_value_from_json(val: &serde_json::Value, base_dir: Option<&Path>) -> Option<String> {
    if let Some(url) = val.get("icon_url").and_then(|v| v.as_str()).map(str::trim)
        && let Some(resolved) = normalize_manifest_icon_ref(url, base_dir)
    {
        return Some(resolved);
    }
    if let Some(icon) = val.get("icon").and_then(|v| v.as_str()).map(str::trim)
        && let Some(resolved) = normalize_manifest_icon_ref(icon, base_dir)
    {
        return Some(resolved);
    }
    if let Some(icons) = val.get("icons") {
        if let Some(arr) = icons.as_array() {
            for item in arr {
                if let Some(s) = item.as_str()
                    && let Some(resolved) = normalize_manifest_icon_ref(s, base_dir)
                {
                    return Some(resolved);
                }
                if let Some(obj) = item.as_object() {
                    for k in ["src", "url", "href", "icon_url", "path"] {
                        if let Some(s) = obj.get(k).and_then(|v| v.as_str())
                            && let Some(resolved) = normalize_manifest_icon_ref(s, base_dir)
                        {
                            return Some(resolved);
                        }
                    }
                }
            }
        } else if let Some(obj) = icons.as_object() {
            for k in ["default", "dark", "light", "src", "url"] {
                if let Some(s) = obj.get(k).and_then(|v| v.as_str())
                    && let Some(resolved) = normalize_manifest_icon_ref(s, base_dir)
                {
                    return Some(resolved);
                }
            }
        }
    }
    None
}

fn normalize_manifest_icon_ref(raw: &str, base_dir: Option<&Path>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("data:image/")
    {
        return Some(trimmed.to_string());
    }
    if trimmed.contains("..") {
        return None;
    }
    let dir = base_dir?;
    read_icon_file_as_data_uri(&dir.join(trimmed))
}

fn resolve_mcp_manifest_or_config_icon(
    server_id: &str,
    data_dir: Option<&Path>,
    workspace_root: Option<&Path>,
    external_cfg: Option<&nexus_types::ExternalMcpServerConfig>,
) -> Option<String> {
    if server_id.contains("..") || server_id.contains('/') || server_id.contains('\\') {
        return None;
    }
    // 1. Check persisted `external_mcp_servers.json` for explicit `icon_url` / `icons` metadata.
    if let Some(ddir) = data_dir {
        let cfg_path = ddir.join("external_mcp_servers.json");
        if let Ok(raw) = std::fs::read_to_string(&cfg_path)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(arr) = val.as_array()
        {
            for entry in arr {
                if entry
                    .get("server_id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|id| id == server_id)
                    && let Some(icon) = extract_icon_value_from_json(entry, Some(ddir))
                {
                    return Some(icon);
                }
            }
        }
    }
    // 2. Check workspace `.mcp.json` (`{ "mcpServers": { "<server_id>": { "icon_url" / "icons" } } }`).
    if let Some(root) = workspace_root {
        let mcp_json = root.join(".mcp.json");
        if let Ok(raw) = std::fs::read_to_string(&mcp_json)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(server_obj) = val
                .get("mcpServers")
                .or_else(|| val.get("servers"))
                .and_then(|m| m.get(server_id))
            && let Some(icon) = extract_icon_value_from_json(server_obj, Some(root))
        {
            return Some(icon);
        }
    }
    // 3. Check local manifest directories (workspace, data dir, and stdio server directory).
    let mut candidate_dirs: Vec<PathBuf> = Vec::new();
    if let Some(root) = workspace_root {
        candidate_dirs.push(root.join(".mcp").join(server_id));
        candidate_dirs.push(root.join(".nexus/mcp").join(server_id));
    }
    if let Some(ddir) = data_dir {
        candidate_dirs.push(ddir.join("mcp").join(server_id));
    }
    if let Some(cfg) = external_cfg
        && let ExternalMcpTransport::Stdio { command, args, .. } = &cfg.transport
    {
        for raw_path in std::iter::once(command).chain(args.iter()) {
            let p = Path::new(raw_path);
            if p.is_absolute()
                && let Some(parent) = p.parent()
                && parent.is_dir()
            {
                candidate_dirs.push(parent.to_path_buf());
            }
        }
    }
    for dir in candidate_dirs {
        if !dir.is_dir() {
            continue;
        }
        for manifest_name in ["manifest.json", "mcp.json", "package.json"] {
            let mf = dir.join(manifest_name);
            if let Ok(raw) = std::fs::read_to_string(&mf)
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(icon) = extract_icon_value_from_json(&val, Some(&dir))
            {
                return Some(icon);
            }
        }
        for icon_name in ["icon.svg", "icon.png", "logo.svg", "logo.png"] {
            if let Some(uri) = read_icon_file_as_data_uri(&dir.join(icon_name)) {
                return Some(uri);
            }
        }
    }
    None
}

fn builtin_mcp_visual(server_id: &str) -> (&'static str, &'static str) {
    match server_id.to_ascii_lowercase().as_str() {
        "nexus-rag" => ("database", "#c084fc"),
        "nexus-web" => ("globe", "#38bdf8"),
        "nexus-fs" => ("file-code", "#60a5fa"),
        "nexus-pty" => ("terminal", "#f59e0b"),
        "nexus-memory" => ("brain", "#a78bfa"),
        "nexus-config" => ("sliders-horizontal", "#94a3b8"),
        "nexus-computer-use" => ("monitor", "#38bdf8"),
        s if s.contains("github") => ("git-branch", "#34d399"),
        s if s.contains("postgres") || s.contains("sqlite") || s.contains("sql") => {
            ("database", "#60a5fa")
        }
        _ => ("plug", "#2dd4bf"),
    }
}

fn read_icon_file_as_data_uri(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() as usize > MAX_ICON_ASSET_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        _ => return None,
    };
    Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

fn build_svg_badge_data_uri(code: &str, bg: &str, fg: &str) -> String {
    let safe_code: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();
    let label = if safe_code.is_empty() { "NX" } else { safe_code.as_str() };
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\" viewBox=\"0 0 32 32\"><rect width=\"32\" height=\"32\" rx=\"8\" fill=\"{bg}\"/><text x=\"16\" y=\"21\" text-anchor=\"middle\" font-family=\"-apple-system,BlinkMacSystemFont,sans-serif\" font-size=\"12\" font-weight=\"700\" fill=\"{fg}\">{label}</text></svg>"
    );
    format!("data:image/svg+xml;base64,{}", encode_base64(svg.as_bytes()))
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Extracts only newly produced bytes since `sent` from a `HeadTailBuffer` snapshot without
/// ever slicing into or leaking the middle truncation banner string.
pub(crate) fn extract_pty_delta_without_marker(
    snapshot: &nexus_pty_shim::PtyStatusSnapshot,
    sent: u64,
) -> &[u8] {
    if snapshot.total_bytes_pushed <= sent {
        return &[];
    }
    let delta = (snapshot.total_bytes_pushed - sent) as usize;
    if snapshot.omitted_bytes == 0 {
        let take = delta.min(snapshot.output.len());
        return &snapshot.output[snapshot.output.len() - take..];
    }
    let marker = format!(
        "\r\n[... {} bytes omitted by Nexus 1MiB HeadTailBuffer ...]\r\n",
        snapshot.omitted_bytes
    );
    let tail = if let Some(pos) = find_subslice(&snapshot.output, marker.as_bytes()) {
        &snapshot.output[pos + marker.len()..]
    } else {
        snapshot.output.as_slice()
    };
    let take = delta.min(tail.len());
    &tail[tail.len() - take..]
}

/// Splits off the longest prefix of `buf` that ends on a safe UTF-8 and CSI ANSI boundary,
/// leaving any trailing incomplete multibyte codepoint or CSI escape in `buf` for the next chunk.
pub(crate) fn split_complete_terminal_bytes(buf: &mut Vec<u8>, flush_all: bool) -> Vec<u8> {
    if flush_all || buf.is_empty() {
        return std::mem::take(buf);
    }
    let mut split_at = buf.len();

    // 1. Check trailing incomplete UTF-8 sequence (at most last 3 bytes).
    let utf8_scan = split_at.min(4);
    for back in 1..=utf8_scan {
        let idx = split_at - back;
        let b = buf[idx];
        if b < 0x80 {
            break;
        }
        if b >= 0xC0 {
            let expected = if b < 0xE0 {
                2
            } else if b < 0xF0 {
                3
            } else {
                4
            };
            if back < expected {
                split_at = idx;
            }
            break;
        }
    }

    // 2. Check trailing incomplete ESC / CSI sequence within the last 64 bytes.
    let esc_floor = split_at.saturating_sub(64);
    if let Some(rel) = buf[esc_floor..split_at].iter().rposition(|&b| b == 0x1B) {
        let esc_pos = esc_floor + rel;
        let tail = &buf[esc_pos..split_at];
        let incomplete_esc = match tail {
            [0x1B] => true,
            [0x1B, b'[', rest @ ..] => !rest.iter().any(|&b| (0x40..=0x7E).contains(&b)),
            _ => false,
        };
        if incomplete_esc {
            split_at = esc_pos;
        }
    }

    if split_at == 0 {
        return Vec::new();
    }
    let remainder = buf.split_off(split_at);
    std::mem::replace(buf, remainder)
}

#[cfg(test)]
mod preview_and_icon_tests {
    use super::*;

    #[test]
    fn git_status_deduplicates_paths_with_staged_and_unstaged_changes() {
        let tmp = tempfile::TempDir::new().unwrap();
        let git = resolve_git_bin();
        let run = |args: &[&str]| {
            let status = Command::new(&git)
                .current_dir(tmp.path())
                .args(args)
                .output()
                .unwrap();
            assert!(status.status.success(), "git {args:?}: {:?}", status.stderr);
        };
        run(&["init", "-q"]);
        std::fs::write(tmp.path().join("tracked.txt"), "base\n").unwrap();
        run(&["add", "tracked.txt"]);
        run(&[
            "-c",
            "user.email=nexus@example.invalid",
            "-c",
            "user.name=Nexus",
            "commit",
            "-qm",
            "base",
        ]);
        std::fs::write(tmp.path().join("tracked.txt"), "staged\n").unwrap();
        run(&["add", "tracked.txt"]);
        std::fs::write(tmp.path().join("tracked.txt"), "staged and unstaged\n").unwrap();

        let status = collect_git_workspace_status(tmp.path());
        assert_eq!(status.staged_count, 1);
        assert_eq!(status.unstaged_count, 1);
        assert_eq!(status.changed_files.len(), 1);
        assert_eq!(status.changed_files[0].path, "tracked.txt");
    }

    #[test]
    fn workspace_file_preview_reads_infers_language_truncates_and_blocks_escape_and_secrets() {
        let tmp = std::env::temp_dir().join(format!("nexus_v3_preview_{}", ulid::Ulid::new()));
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/app.tsx"), "export const x = 1;\nexport const y = 2;\n").unwrap();
        std::fs::write(tmp.join(".env"), "API_KEY=secret\n").unwrap();
        std::fs::write(tmp.join("server.key"), "PRIVATE KEY").unwrap();
        let big = "a".repeat(2048);
        std::fs::write(tmp.join("src/big.rs"), &big).unwrap();

        match read_workspace_file_preview_safe(&tmp, "src/app.tsx", None) {
            ServerResponse::WorkspaceFilePreview {
                path,
                language,
                content,
                total_lines,
                truncated,
            } => {
                assert_eq!(path, "src/app.tsx");
                assert_eq!(language, "typescript");
                assert_eq!(total_lines, 2);
                assert!(!truncated);
                assert!(content.contains("export const x = 1;"));
            }
            other => panic!("unexpected response: {other:?}"),
        }

        match read_workspace_file_preview_safe(&tmp, "src/big.rs", Some(1024)) {
            ServerResponse::WorkspaceFilePreview {
                language,
                content,
                truncated,
                ..
            } => {
                assert_eq!(language, "rust");
                assert!(truncated);
                assert_eq!(content.len(), 1024);
            }
            other => panic!("unexpected truncated response: {other:?}"),
        }

        assert!(matches!(
            read_workspace_file_preview_safe(&tmp, "../outside.txt", None),
            ServerResponse::Error { ref code, .. } if code == "ERR_WORKSPACE_ESCAPE"
        ));
        assert!(matches!(
            read_workspace_file_preview_safe(&tmp, ".env", None),
            ServerResponse::Error { ref code, .. } if code == "ERR_L2_SENSITIVE_FILE_BLOCKED"
        ));
        assert!(matches!(
            read_workspace_file_preview_safe(&tmp, "server.key", None),
            ServerResponse::Error { ref code, .. } if code == "ERR_L2_SENSITIVE_FILE_BLOCKED"
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn auto_icon_helpers_resolve_rwi_app_and_skill_dir_svg() {
        let app = extract_rwi_target_app(Some("{\"app_name\":\"Safari\"}"), None);
        assert_eq!(app.as_deref(), Some("Safari"));
        // Meta/discovery RWI outputs containing JSON keys like `"notes":[]`, `"cursor":"..."`,
        // `"terminal":true`, or `"search"` MUST NEVER falsely resolve Apple Notes / Cursor / Terminal / Arc!
        assert_eq!(
            extract_rwi_target_app(
                Some("{}"),
                Some("{\"notes\":[],\"cursor\":\"abc/8\",\"operation\":{\"terminal\":true},\"query\":\"search\"}")
            ),
            None
        );
        assert!(is_rwi_meta_or_discovery_call(
            "mcp__nexus-computer-use__computer_use_status",
            Some("{}")
        ));
        assert!(is_rwi_meta_or_discovery_call(
            "mcp__nexus-computer-use__computer_use_call",
            Some("{\"tool_name\":\"computer.discover\",\"arguments\":{\"target\":\"mac-host\"}}")
        ));
        assert!(!is_rwi_meta_or_discovery_call(
            "mcp__nexus-computer-use__computer_use_call",
            Some("{\"tool_name\":\"computer.observe\",\"arguments\":{\"app_name\":\"Safari\"}}")
        ));
        let (uri, semantic, _) = resolve_rwi_app_visual(app.as_deref(), None).await;
        assert!(uri.as_deref().is_some_and(|u| u.starts_with("data:image/")));
        assert!(!semantic.is_empty());

        let tmp = std::env::temp_dir().join(format!("nexus_skill_icon_{}", ulid::Ulid::new()));
        let skill_dir = tmp.join(".agents/skills/demo-skill");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("icon.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        let (skill_uri, _) = resolve_skill_dir_icon("demo-skill", Some(&tmp));
        assert!(
            skill_uri
                .as_deref()
                .is_some_and(|u| u.starts_with("data:image/svg+xml;base64,"))
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn macos_real_app_bundle_icns_extracts_png_data_uri_and_caches_in_icon_cache() {
        let cache_dir =
            std::env::temp_dir().join(format!("nexus_icns_cache_test_{}", ulid::Ulid::new()));
        let uri = match load_macos_app_bundle_icon_data_uri_with_cache("Safari", &cache_dir).await {
            Some(u) => Some(u),
            None => load_macos_app_bundle_icon_data_uri_with_cache("Finder", &cache_dir).await,
        }
        .expect("macOS host must extract real PNG icon from Safari or Finder .icns via sips");
        assert!(
            uri.starts_with("data:image/png;base64,"),
            "expected real rasterized PNG data URI, got prefix: {}",
            &uri[..uri.len().min(48)]
        );
        // Verify cached PNG file was written inside `icon_cache/`
        let png_count = std::fs::read_dir(&cache_dir)
            .expect("cache dir must be created")
            .filter_map(Result::ok)
            .filter(|e| {
                e.path()
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext == "png")
            })
            .count();
        assert!(png_count >= 1, "expected >=1 cached PNG inside icon_cache");

        // Second lookup must return the exact same cached URI from memory cache
        let second = match load_macos_app_bundle_icon_data_uri_with_cache("Safari", &cache_dir).await {
            Some(u) => Some(u),
            None => load_macos_app_bundle_icon_data_uri_with_cache("Finder", &cache_dir).await,
        };
        assert_eq!(second.as_deref(), Some(uri.as_str()));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn extract_mcp_server_id_supports_double_and_single_underscore_and_manifest_icons() {
        assert_eq!(
            extract_mcp_server_id("mcp__codegraph__explore").as_deref(),
            Some("codegraph")
        );
        assert_eq!(
            extract_mcp_server_id("mcp_codegraph_explore").as_deref(),
            Some("codegraph")
        );
        assert_eq!(
            extract_mcp_server_id("mcp_t3-code_preview_snapshot").as_deref(),
            Some("t3-code")
        );
        assert_eq!(extract_mcp_server_id("fs_read"), None);

        // Verify local MCP manifest `icons` / `icon_url` resolution priority
        let tmp = std::env::temp_dir().join(format!("nexus_mcp_manifest_{}", ulid::Ulid::new()));
        let mcp_dir = tmp.join(".mcp/codegraph");
        std::fs::create_dir_all(&mcp_dir).unwrap();
        std::fs::write(
            mcp_dir.join("manifest.json"),
            r#"{"name":"codegraph","icons":[{"src":"https://cdn.example.com/codegraph.png"}]}"#,
        )
        .unwrap();
        let icon = resolve_mcp_manifest_or_config_icon("codegraph", None, Some(&tmp), None);
        assert_eq!(
            icon.as_deref(),
            Some("https://cdn.example.com/codegraph.png")
        );

        // Verify full MCP classification for single-underscore `mcp_codegraph_explore`
        let server_id = extract_mcp_server_id("mcp_codegraph_explore")
            .expect("single-underscore MCP tool must resolve server_id");
        let (semantic_icon, accent) = builtin_mcp_visual(&server_id);
        let meta = ToolIconRuntimeMeta {
            tool_name: "mcp_codegraph_explore".into(),
            source: ToolIconSource::McpService,
            icon_url: resolve_mcp_manifest_or_config_icon(&server_id, None, Some(&tmp), None),
            semantic_icon: semantic_icon.into(),
            target_label: Some(server_id),
            accent_color: Some(accent.into()),
        };
        assert_eq!(meta.source, ToolIconSource::McpService);
        assert_eq!(meta.target_label.as_deref(), Some("codegraph"));
        assert_eq!(
            meta.icon_url.as_deref(),
            Some("https://cdn.example.com/codegraph.png")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pty_delta_extractor_never_leaks_head_tail_marker_and_preserves_utf8_csi_boundaries() {
        let marker = "\r\n[... 128 bytes omitted by Nexus 1MiB HeadTailBuffer ...]\r\n";
        let mut raw = Vec::new();
        raw.extend_from_slice(b"HEAD_CONTENT");
        raw.extend_from_slice(marker.as_bytes());
        raw.extend_from_slice(b"TAIL_OLD_NEWBYTES");
        let snap = nexus_pty_shim::PtyStatusSnapshot {
            pty_id: "pty_1".into(),
            child_pid: 1,
            tty_dev: None,
            exited: false,
            exit_code: None,
            output: raw,
            total_bytes_pushed: 1000,
            omitted_bytes: 128,
        };
        let delta = extract_pty_delta_without_marker(&snap, 992);
        assert_eq!(delta, b"NEWBYTES");
        let burst = extract_pty_delta_without_marker(&snap, 100);
        assert_eq!(burst, b"TAIL_OLD_NEWBYTES");
        assert!(!String::from_utf8_lossy(burst).contains("HeadTailBuffer"));

        // UTF-8 multibyte + incomplete CSI sequence stay buffered until completed
        let mut buf = Vec::new();
        buf.extend_from_slice("hello 你".as_bytes());
        let partial_char = "好".as_bytes();
        buf.extend_from_slice(&partial_char[..2]);
        let out1 = split_complete_terminal_bytes(&mut buf, false);
        assert_eq!(std::str::from_utf8(&out1).unwrap(), "hello 你");
        assert_eq!(buf, &partial_char[..2]);
        buf.extend_from_slice(&partial_char[2..]);
        buf.extend_from_slice(b"\x1b[32");
        let out2 = split_complete_terminal_bytes(&mut buf, false);
        assert_eq!(std::str::from_utf8(&out2).unwrap(), "好");
        assert_eq!(buf, b"\x1b[32");
        buf.extend_from_slice(b"mOK");
        let out3 = split_complete_terminal_bytes(&mut buf, false);
        assert_eq!(out3, b"\x1b[32mOK");
        assert!(buf.is_empty());
    }
}

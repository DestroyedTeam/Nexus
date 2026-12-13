//! Tool execution kernel: four-mode permission gate, human approvals with `ApproveForSession`
//! caching, immutable L2 baselines, staged 2PC diff batches (rollback snapshots),
//! `ask_user_question` turn suspension, and `ToolCallObserved` structured traces.

use crate::ecosystem::{NexusEcosystemHub, SqliteEffectWalSink, command_requires_l1_approval};
use crate::kernel::{PendingQuestion, bounded_preview, sha256_hex};
use nexus_mcp::{classify_rwi_tool_call, classify_rwi_tool_risk};
use nexus_policy::{
    PermissionContext, PermissionVerdict, ToolMutationClass, classify_computer_use, classify_tool,
    evaluate_tool_permission, match_permission_rule, match_structured_command_blacklist,
    parse_permission_mode, parse_pty_command, parse_sandbox_escalation, scoped_approval_cache_key,
    tool_argument_text,
};
use nexus_protocol::SemanticEventPayload;
use nexus_providers::CanonicalToolSpec;
use nexus_session::{SessionActorHandle, SessionManager};
use nexus_storage::{StagedDiffBatchRecord, StagedFileSnapshot};
use nexus_tools::{
    CodeIntelEngine, FileEditMutation, FsEditBatchRequest, FsEditCasEngine, LspDiagnostic,
    resolve_confined_path,
};
use nexus_types::{
    ApprovalDecision, ConfigRiskLevel, DiffBatchId, PermissionDecision, PermissionMode,
    QuestionId, SessionId, SessionStatus, SessionSummary, StagedDiffBatchSummary, StagedFileDiff,
    ToolCallStatus, ToolCallTrace, ToolPermissionRule, UserQuestionItem, UserQuestionOption,
    UserQuestionRequest,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use ulid::Ulid;

pub(crate) const TOOL_ASK_USER_QUESTION: &str = "ask_user_question";
pub(crate) const TOOL_DISPATCH_SUBAGENT: &str = "dispatch_subagent";

const DEFAULT_QUESTION_TIMEOUT_SECS: u64 = 1_800;
const APPROVAL_TIMEOUT_SECS: u64 = 300;

const FS_EDIT_SCHEMA_HINT: &str = " Examples: {\"mutations\":[{\"kind\":\"replace_full\",\"path\":\"src/file.rs\",\"expected_blake3\":\"<from fs_read>\",\"content\":\"...\"}]} or {\"mutations\":[{\"kind\":\"hashline\",\"path\":\"src/file.rs\",\"expected_blake3\":\"<from fs_read>\",\"ops\":[{\"op\":\"replace_span\",\"start_line\":1,\"start_tag\":\"abcd\",\"end_line\":1,\"end_tag\":\"abcd\",\"replacement\":\"...\"}]}]. Or use fs_write with {\"path\": \"...\", \"content\": \"...\"} for full-file rewrites.";

struct PendingApprovalGuard {
    actor: SessionActorHandle,
    approval_id: nexus_types::ApprovalId,
    settled: bool,
}

impl Drop for PendingApprovalGuard {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let actor = self.actor.clone();
        let approval_id = self.approval_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = actor.expire_approval(approval_id, "system:turn_cancelled".into()).await;
            });
        }
    }
}

struct PendingQuestionGuard {
    hub: NexusEcosystemHub,
    session_id: SessionId,
    question_id: QuestionId,
    settled: bool,
}

impl Drop for PendingQuestionGuard {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        self.hub
            .kernel
            .pending_questions
            .lock()
            .remove(&self.question_id);
        let hub = self.hub.clone();
        let session_id = self.session_id.clone();
        let question_id = self.question_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let still_pending = hub
                    .load_persisted_question(&session_id, &question_id)
                    .and_then(|v| {
                        v.get("status")
                            .and_then(Value::as_str)
                            .map(|s| s == "pending")
                    })
                    .unwrap_or(false);
                if still_pending {
                    hub.mark_persisted_question_status(
                        &session_id,
                        &question_id,
                        "cancelled",
                        None,
                        Some("system:turn_cancelled"),
                    )
                    .await;
                }
            });
        }
    }
}

/// Per-call execution context threaded through the gate and executors.
#[derive(Clone)]
pub(crate) struct ToolExecCtx {
    pub sessions: SessionManager,
    pub actor: SessionActorHandle,
    pub summary: SessionSummary,
    pub workspace_root: PathBuf,
    pub cfg_view: Value,
    pub superstep: u64,
    /// `Some` when executing inside a Clean-Room SubAgent: the disjoint write whitelist
    /// (empty = strictly read-only) and the tool allow-list.
    pub subagent_boundary: Option<SubAgentBoundary>,
}

#[derive(Clone, Debug)]
pub(crate) struct SubAgentBoundary {
    pub run_id: nexus_types::SubAgentRunId,
    pub depth: u8,
    pub write_paths: Vec<String>,
    pub allowed_tools: Vec<String>,
}

/// A declarative executable hook (`.claude-plugin/hooks/hooks.json`): a shell command bound to a
/// tool matcher, fired on `PreToolUse` (may deny) or `PostToolUse` (best-effort logging).
#[derive(Clone)]
struct HookScript {
    event: String,
    matcher: String,
    command: String,
    cwd: PathBuf,
}

/// The canonical lifecycle + tool hook events a plugin `hooks.json` may declare (Claude Code
/// plugin contract: 10 events). Lifecycle events are fired by V3-A via `run_lifecycle_hook`.
const HOOK_EVENTS: [&str; 10] = [
    "PreToolUse",
    "PostToolUse",
    "UserPromptSubmit",
    "Stop",
    "SubagentStop",
    "PreCompact",
    "SessionStart",
    "SessionEnd",
    "Notification",
    "PermissionRequest",
];

/// Tier-0 kernel tools always offered to the session model next to the lazy MCP catalog.
pub(crate) fn tier0_kernel_tool_specs() -> Vec<CanonicalToolSpec> {
    vec![
        CanonicalToolSpec {
            name: TOOL_ASK_USER_QUESTION.into(),
            description: "Pause the turn and ask the human operator one or more structured multiple-choice clarification questions. Use only when a missing decision materially changes the result. Returns the structured answers.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "questions": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "header": { "type": "string" },
                                "question": { "type": "string" },
                                "multi_select": { "type": "boolean" },
                                "options": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "label": { "type": "string" },
                                            "description": { "type": "string" }
                                        },
                                        "required": ["label"]
                                    }
                                }
                            },
                            "required": ["question"]
                        }
                    }
                },
                "required": ["questions"]
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: TOOL_DISPATCH_SUBAGENT.into(),
            description: "Dispatch a Clean-Room SubAgent (no parent transcript) on the persistent model router. role: subagent_explore (read-only research), subagent_implement (may edit ONLY the disjoint write_paths), subagent_review (heterogeneous critique), background_utility. Returns its structured output.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "role": { "type": "string", "enum": ["subagent_explore", "subagent_implement", "subagent_review", "background_utility"] },
                    "objective": { "type": "string" },
                    "facts": { "type": "array", "items": { "type": "string" } },
                    "file_refs": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "start_line": { "type": "integer" },
                                "end_line": { "type": "integer" }
                            },
                            "required": ["path"]
                        }
                    },
                    "write_paths": { "type": "array", "items": { "type": "string" } },
                    "allowed_tools": { "type": "array", "items": { "type": "string" } },
                    "parent_run_id": { "type": "string" },
                    "timeout_ms": { "type": "integer" },
                    "output_schema": { "type": "object" },
                    "model": { "type": "string", "description": "Optional live-catalog model ID override for this SubAgent." },
                    "effort": { "type": "string", "enum": ["none", "minimal", "low", "medium", "high", "xhigh", "max"], "description": "Optional reasoning effort override." },
                    "tier": { "type": "string", "description": "Optional provider service tier (e.g. 'priority' or 'default')." },
                    "verbosity": { "type": "string", "enum": ["low", "medium", "high"], "description": "Optional response verbosity level." },
                    "thinking": { "type": "integer", "minimum": 0, "description": "Optional explicit thinking token budget." },
                    "max_steps": { "type": "integer", "minimum": 1, "maximum": 64, "description": "Optional maximum tool-loop steps for this SubAgent." },
                    "mode": { "type": "string", "enum": ["wait", "async"], "default": "wait", "description": "'wait' blocks until completion; 'async' returns run_id immediately." }
                },
                "required": ["role", "objective"]
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "glob".into(),
            description: "Recursively find files under an absolute `root` directory matching a `**`-aware glob `pattern` (e.g. `**/*.rs`). Returns matching relative file paths.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["pattern", "root"],
                "additionalProperties": false,
                "properties": {
                    "pattern": { "type": "string" },
                    "root": { "type": "string" }
                }
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "grep".into(),
            description: "Recursively search text files under an absolute `path` (file or directory) for lines containing `pattern`. Returns matching lines with file paths.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["pattern", "path"],
                "additionalProperties": false,
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string" }
                }
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "process_list".into(),
            description: "L0 read-only process inventory without invoking shell tools. On macOS this uses libproc directly, avoiding Seatbelt-blocked setuid binaries such as `/bin/ps`. Optional filter matches process names and paths; limit defaults to 50 and is capped at 200.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "filter": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 50 }
                }
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "fs_write".into(),
            description: "Write UTF-8 `content` to a `path`, creating parent directories as needed. Returns `observed_version` (BLAKE3).".into(),
            input_schema: json!({
                "type": "object",
                "required": ["path", "content"],
                "additionalProperties": false,
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" },
                    "create_only": { "type": "boolean", "default": false },
                    "force": { "type": "boolean", "default": false }
                }
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "pty_poll".into(),
            description: "Poll a background PTY task by `task_id` for its latest output tail and exit status.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["task_id"],
                "additionalProperties": false,
                "properties": {
                    "task_id": { "type": "string" }
                }
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "pty_write".into(),
            description: "Write stdin bytes to a running background PTY task by `task_id`.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["task_id", "input"],
                "additionalProperties": false,
                "properties": {
                    "task_id": { "type": "string" },
                    "input": { "type": "string" }
                }
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "pty_kill".into(),
            description: "Kill a running background PTY task by `task_id`.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["task_id"],
                "additionalProperties": false,
                "properties": {
                    "task_id": { "type": "string" }
                }
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: "pty_list".into(),
            description: "List active background PTY task ids for the current session.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }),
            cache_control: None,
        },
    ]
}

/// One-line human summary of a tool call for inline trace cards.
pub(crate) fn describe_tool_call(tool_name: &str, args: &Value) -> String {
    let bare = tool_name.rsplit("__").next().unwrap_or(tool_name);
    match bare {
        "fs_read" => format!(
            "Read {}",
            args.get("path").and_then(Value::as_str).unwrap_or("?")
        ),
        "fs_edit_cas" => format!("Edit {}", tool_argument_text(tool_name, args)),
        "pty_exec" => format!("Run `{}`", tool_argument_text(tool_name, args)),
        "code_intel" => format!(
            "Code intel {} {}",
            args.get("action")
                .and_then(Value::as_str)
                .unwrap_or("symbols"),
            args.get("path").and_then(Value::as_str).unwrap_or("")
        ),
        TOOL_ASK_USER_QUESTION => format!(
            "Ask user: {}",
            args.get("title")
                .and_then(Value::as_str)
                .or_else(|| args
                    .pointer("/questions/0/question")
                    .and_then(Value::as_str))
                .unwrap_or("clarification")
        ),
        TOOL_DISPATCH_SUBAGENT => format!(
            "SubAgent {}: {}",
            args.get("role")
                .and_then(Value::as_str)
                .unwrap_or("subagent_explore"),
            bounded_preview(
                args.get("objective").and_then(Value::as_str).unwrap_or(""),
                80
            )
        ),
        other => {
            let low = tool_name.to_ascii_lowercase();
            if low.starts_with("computer.")
                || low.starts_with("computer_")
                || low.starts_with("browser.")
                || low.starts_with("browser_")
                || low.starts_with("rwi_")
                || low.contains("nexus-computer-use")
            {
                let args_str = args.to_string();
                if let Some(app) = crate::kernel::v3_session::extract_rwi_target_app(Some(&args_str), None) {
                    return format!("{other} · {app}");
                }
            }
            other.to_string()
        }
    }
}

fn denied_payload(mode: PermissionMode, reason: &str) -> String {
    json!({
        "ok": false,
        "code": "ERR_PERMISSION_DENIED",
        "permission_mode": mode,
        "error": reason,
    })
    .to_string()
}

/// Waits for the human decision on an injected `ApprovalPending` request.
pub(crate) async fn await_human_approval_decision(
    actor: &SessionActorHandle,
    risk_level: ConfigRiskLevel,
    title: impl Into<String>,
    summary_text: impl Into<String>,
    diff_preview: Option<String>,
) -> Result<ApprovalDecision, String> {
    await_human_approval_decision_with_timeout(actor, risk_level, title, summary_text, diff_preview, Duration::from_secs(APPROVAL_TIMEOUT_SECS)).await
}

pub(crate) async fn await_human_approval_decision_with_timeout(
    actor: &SessionActorHandle,
    risk_level: ConfigRiskLevel,
    title: impl Into<String>,
    summary_text: impl Into<String>,
    diff_preview: Option<String>,
    timeout: Duration,
) -> Result<ApprovalDecision, String> {
    let mut sem_rx = actor.subscribe_semantic();
    let req = actor
        .inject_approval(risk_level, title, summary_text, diff_preview)
        .await
        .map_err(|e| format!("failed to inject approval request: {e}"))?;
    let mut guard = PendingApprovalGuard { actor: actor.clone(), approval_id: req.approval_id.clone(), settled: false };
    let expected_approval_id = req.approval_id.clone();

    let wait = tokio::time::timeout(timeout, async move {
        loop {
            match sem_rx.recv().await {
                Ok(ev) => {
                    if let SemanticEventPayload::ApprovalResolved {
                        approval_id,
                        decision,
                        ..
                    } = ev.payload
                        && approval_id == expected_approval_id
                    {
                        return Ok(decision);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    return Err("session semantic channel closed awaiting approval".to_string());
                }
            }
        }
    })
    .await;
    match wait {
        Ok(Ok(decision)) => {
            guard.settled = true;
            Ok(decision)
        }
        Ok(Err(error)) => {
            guard.settled = true;
            let _ = actor.expire_approval(req.approval_id.clone(), "system:approval_channel_closed".into()).await;
            Err(error)
        }
        Err(_) => {
            guard.settled = true;
            let _ = actor.expire_approval(req.approval_id.clone(), "system:approval_timeout".into()).await;
            Err("timed out awaiting human approval decision".to_string())
        }
    }
}

enum GateOutcome {
    Proceed,
    Denied(String),
}

impl NexusEcosystemHub {
    /// Commits a `ToolCallObserved` structured trace onto the session ledger.
    pub(crate) async fn emit_tool_trace(&self, actor: &SessionActorHandle, trace: ToolCallTrace) {
        let _ = actor
            .commit_event(SemanticEventPayload::ToolCallObserved { trace }, None)
            .await;
    }

    pub(crate) fn default_permission_mode(cfg_view: &Value) -> PermissionMode {
        cfg_view
            .pointer("/permissions/default_mode")
            .and_then(Value::as_str)
            .and_then(parse_permission_mode)
            .unwrap_or_default()
    }

    /// Effective session permission mode: persisted `session_meta` or vault default.
    pub(crate) fn session_permission_mode(
        &self,
        session_id: &SessionId,
        cfg_view: &Value,
    ) -> PermissionMode {
        self.storage
            .as_ref()
            .and_then(|s| s.get_session_meta(session_id).ok().flatten())
            .map(|m| m.permission_mode)
            .or_else(|| self.kernel.v3.permission_modes.lock().get(session_id).copied())
            .unwrap_or_else(|| Self::default_permission_mode(cfg_view))
    }

    /// Number of cached `ApproveForSession` grants for `session_id`.
    pub fn session_grant_count(&self, session_id: &SessionId) -> usize {
        self.kernel
            .approval_grants
            .lock()
            .get(session_id)
            .map(|g| g.len())
            .unwrap_or(0)
    }

    /// Marks or clears a session as headless (no interactive human UI).
    pub fn set_session_headless(&self, session_id: &SessionId, headless: bool) {
        let mut guard = self.kernel.v3.headless_sessions.lock();
        if headless {
            guard.insert(session_id.clone());
        } else {
            guard.remove(session_id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn gate_tool_call(
        &self,
        ctx: &ToolExecCtx,
        mode: PermissionMode,
        tool_name: &str,
        class: ToolMutationClass,
        args: &Value,
    ) -> GateOutcome {
        let scoped_key = scoped_approval_cache_key(tool_name, args, Some(&ctx.workspace_root));
        let expected_scoped_note = format!("scoped_grant:{scoped_key}");
        let all_rules = self
            .storage
            .as_ref()
            .and_then(|s| s.list_permission_rules().ok())
            .unwrap_or_default();
        // Scoped persisted grants only match calls with the exact same cwd + args scope key.
        let rules: Vec<ToolPermissionRule> = all_rules
            .into_iter()
            .filter(|r| !r.note.starts_with("scoped_grant:") || r.note == expected_scoped_note)
            .collect();
        let sid = ctx.summary.session_id.as_str().to_string();
        let pid = ctx.summary.project_id.as_str().to_string();
        let scope_ids = [sid.as_str(), pid.as_str()];
        let arg_text = tool_argument_text(tool_name, args);
        let explicit_ask_rule = match_permission_rule(&rules, &scope_ids, tool_name, &arg_text)
            .is_some_and(|r| r.decision == PermissionDecision::Ask);
        let grants = self
            .kernel
            .approval_grants
            .lock()
            .get(&ctx.summary.session_id)
            .cloned();

        let mut verdict = evaluate_tool_permission(PermissionContext {
            mode,
            tool_name,
            class,
            args,
            rules: &rules,
            scope_ids: &scope_ids,
            session_grants: grants.as_ref(),
        });
        if matches!(verdict, PermissionVerdict::Ask { .. })
            && !explicit_ask_rule
            && grants.as_ref().is_some_and(|g| g.is_granted(&scoped_key))
        {
            verdict = PermissionVerdict::Allow {
                source: format!("session_grant:{scoped_key}"),
            };
        }

        // AutoEdit is confined to the active workspace. An absolute target outside it is a
        // higher-risk boundary crossing and must always pause at L1 unless the operator explicitly
        // allowlisted the path or already granted this exact call for the session.
        if matches!(mode, PermissionMode::Ask | PermissionMode::AutoEdit)
            && matches!(class, ToolMutationClass::FileWrite | ToolMutationClass::PatchApply)
            && has_unallowed_external_write(
                &ctx.summary,
                &ctx.workspace_root,
                &ctx.cfg_view,
                self.memory.as_ref(),
                tool_name,
                args,
            )
            && !matches!(&verdict, PermissionVerdict::Deny { .. } | PermissionVerdict::Ask { .. })
            && !matches!(&verdict, PermissionVerdict::Allow { source } if source.starts_with("session_grant:"))
        {
            verdict = PermissionVerdict::Ask {
                reason: format!(
                    "`{tool_name}` targets a path outside the workspace and requires explicit L1 approval"
                ),
            };
        }

        match verdict {
            PermissionVerdict::Allow { .. } => GateOutcome::Proceed,
            PermissionVerdict::Deny { reason } => GateOutcome::Denied(reason),
            PermissionVerdict::Ask { reason } => {
                let outside_workspace = reason.contains("outside the workspace");
                let (title, summary_text, preview) = match class {
                    ToolMutationClass::FileWrite | ToolMutationClass::PatchApply => (
                        "Approve file edit".to_string(),
                        if outside_workspace { "The assistant wants to modify files outside the workspace boundary. Review the diff below before applying changes." } else { "The assistant wants to modify files in the workspace. Review the diff below before applying changes." }.to_string(),
                        self.preview_fs_edit_diff(ctx, args)
                            .await
                            .or_else(|| serde_json::to_string_pretty(args).ok()),
                    ),
                    ToolMutationClass::ShellExec => {
                        let cmd = tool_argument_text(tool_name, args);
                        let cwd = args
                            .get("cwd")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(".");
                        let risky = parse_pty_command(args)
                            .is_ok_and(|c| command_requires_l1_approval(&c));
                        (
                            if risky {
                                "Approve high-risk command execution".to_string()
                            } else {
                                "Approve command execution".to_string()
                            },
                            if risky { "This terminal command may modify files, processes, or system state. Review the command below before allowing it to run." } else if outside_workspace { "The assistant wants to run a terminal command outside the workspace boundary. Review the command below before allowing it to run." } else { "The assistant wants to run a terminal command in the workspace. Review the command below before allowing it to run." }.to_string(),
                            Some(format!("$ cd {cwd} && {cmd}")),
                        )
                    }
                    _ => (
                        "Approve Computer Use action".to_string(),
                        "The assistant wants to perform a sensitive desktop or browser action. Review the details below before allowing it.".to_string(),
                        serde_json::to_string_pretty(args).ok(),
                    ),
                };
                match await_human_approval_decision(
                    &ctx.actor,
                    ConfigRiskLevel::L1Sensitive,
                    title,
                    summary_text,
                    preview,
                )
                .await
                {
                    Ok(ApprovalDecision::ApproveOnce) => GateOutcome::Proceed,
                    Ok(ApprovalDecision::ApproveForSession) => {
                        self.kernel
                            .approval_grants
                            .lock()
                            .entry(ctx.summary.session_id.clone())
                            .or_default()
                            .grant(scoped_key.clone());
                        if !explicit_ask_rule
                            && let Some(storage) = self.storage.as_ref()
                        {
                            let bare = tool_name.rsplit("__").next().unwrap_or(tool_name);
                            let digest = blake3::hash(scoped_key.as_bytes()).to_hex().to_string();
                            let rule = ToolPermissionRule {
                                rule_id: nexus_types::PermissionRuleId(format!(
                                    "grant_{}",
                                    &digest[..16]
                                )),
                                scope: ctx.summary.session_id.as_str().to_string(),
                                tool_pattern: bare.to_string(),
                                argument_pattern: (!arg_text.trim().is_empty())
                                    .then(|| arg_text.clone()),
                                decision: PermissionDecision::Allow,
                                note: format!("scoped_grant:{scoped_key}"),
                                created_at_ms: crate::ecosystem::now_epoch_ms(),
                            };
                            let _ = storage.upsert_permission_rule(&rule).await;
                        }
                        GateOutcome::Proceed
                    }
                    Ok(ApprovalDecision::Deny) => {
                        GateOutcome::Denied(format!("`{tool_name}` denied by human operator"))
                    }
                    Err(e) => GateOutcome::Denied(e),
                }
            }
        }
    }

    /// Full gated tool execution with `ToolCallObserved` traces (Running → final status).
    pub(crate) async fn execute_tool_gated(
        &self,
        ctx: &ToolExecCtx,
        call_id: &str,
        tool_name: &str,
        arguments_json: &str,
    ) -> (String, bool) {
        let started = Instant::now();
        let args_val: Value = match serde_json::from_str(arguments_json) {
            Ok(v) => v,
            Err(e) => {
                let content = json!({
                    "ok": false,
                    "error": format!("invalid tool JSON arguments: {e}"),
                })
                .to_string();
                self.finish_trace(
                    ctx,
                    call_id,
                    tool_name,
                    &Value::Null,
                    &content,
                    ToolCallStatus::Failed,
                    started,
                )
                .await;
                return (content, true);
            }
        };

        self.emit_tool_trace(
            &ctx.actor,
            ToolCallTrace {
                call_id: call_id.to_string(),
                tool_name: tool_name.to_string(),
                summary: describe_tool_call(tool_name, &args_val),
                arguments_preview: Some(bounded_preview(&args_val.to_string(), 240)),
                output_preview: None,
                status: ToolCallStatus::Running,
                duration_ms: None,
                superstep: Some(ctx.superstep.min(u64::from(u32::MAX)) as u32),
            },
        )
        .await;

        let (content, status, exec_started) = self
            .execute_tool_inner(ctx, call_id, tool_name, &args_val, started)
            .await;
        self.finish_trace(
            ctx,
            call_id,
            tool_name,
            &args_val,
            &content,
            status,
            exec_started,
        )
        .await;
        (content, status != ToolCallStatus::Succeeded)
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_trace(
        &self,
        ctx: &ToolExecCtx,
        call_id: &str,
        tool_name: &str,
        args: &Value,
        content: &str,
        status: ToolCallStatus,
        started: Instant,
    ) {
        self.emit_tool_trace(
            &ctx.actor,
            ToolCallTrace {
                call_id: call_id.to_string(),
                tool_name: tool_name.to_string(),
                summary: describe_tool_call(tool_name, args),
                arguments_preview: Some(bounded_preview(&args.to_string(), 240)),
                output_preview: Some(bounded_preview(content, 400)),
                status,
                duration_ms: Some(started.elapsed().as_millis() as u64),
                superstep: Some(ctx.superstep.min(u64::from(u32::MAX)) as u32),
            },
        )
        .await;
    }

    /// Returns the active skill's `allowed_tools` for a session (empty list = unrestricted).
    fn active_skill_allowed_tools(&self, session_id: &SessionId) -> Option<Vec<String>> {
        self.session_skills
            .lock()
            .get(session_id)
            .map(|s| s.allowed_tools.clone())
    }

    /// Loads declarative hook scripts ONLY from the scoped, trusted workspace root (never from
    /// unrelated registered workspaces), enforcing symlink confinement, 256 KiB size cap,
    /// `plugins.enabled` + `plugin_overrides` trust gating, and L2 `security.command_blacklist`.
    fn load_scoped_hook_scripts(
        &self,
        workspace_root: Option<&Path>,
        args: &Value,
        cfg_view: &Value,
    ) -> Vec<HookScript> {
        const MAX_HOOK_FILE_BYTES: u64 = 256 * 1024;
        use std::io::Read;

        // Global disable switch via `plugins.enabled = false`.
        if cfg_view.pointer("/plugins/enabled").and_then(Value::as_bool) == Some(false) {
            return Vec::new();
        }
        let allow_all_via_bool =
            cfg_view.pointer("/plugins/enabled").and_then(Value::as_bool) == Some(true);
        let explicit_allowlist: Vec<String> = cfg_view
            .pointer("/plugins/enabled")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let allow_all = allow_all_via_bool || explicit_allowlist.iter().any(|s| s == "*");

        let mut candidate_roots: Vec<PathBuf> = Vec::new();
        if let Some(root) = workspace_root
            && !root.as_os_str().is_empty()
        {
            candidate_roots.push(root.to_path_buf());
        }
        // Only when no explicit session worktree is bound, scope strictly to the registered
        // project containing the tool's target `path` argument (never allow `args.path` pointing
        // outside a bound workspace to trigger another repo's hooks).
        if candidate_roots.is_empty()
            && let Some(arg_path_str) = args
                .get("path")
                .and_then(Value::as_str)
                .or_else(|| args.get("file_path").and_then(Value::as_str))
            && let Some(storage) = self.storage.as_ref()
            && let Ok(projects) = storage.list_workspace_projects()
        {
            let target_path = PathBuf::from(arg_path_str);
            let canon_target = std::fs::canonicalize(&target_path).ok().or_else(|| {
                target_path
                    .parent()
                    .and_then(|p| std::fs::canonicalize(p).ok())
                    .map(|p| {
                        target_path
                            .file_name()
                            .map(|f| p.join(f))
                            .unwrap_or(p)
                    })
            });
            for proj in projects {
                let proj_root = PathBuf::from(&proj.root_path);
                let canon_proj = std::fs::canonicalize(&proj_root).ok();
                let matches_root = target_path.starts_with(&proj_root)
                    || canon_target
                        .as_ref()
                        .zip(canon_proj.as_ref())
                        .is_some_and(|(t, p)| t.starts_with(p));
                if matches_root && !candidate_roots.iter().any(|r| r == &proj_root) {
                    candidate_roots.push(proj_root);
                }
            }
        }

        let read_bounded_confined = |root: &Path, path: &Path| -> Option<String> {
            let canon_root = std::fs::canonicalize(root).ok()?;
            let canon_path = std::fs::canonicalize(path).ok()?;
            if !canon_path.starts_with(&canon_root) {
                return None;
            }
            if !std::fs::metadata(&canon_path).ok()?.is_file() {
                return None;
            }
            let file = std::fs::File::open(&canon_path).ok()?;
            let mut buf = Vec::new();
            file.take(MAX_HOOK_FILE_BYTES + 1).read_to_end(&mut buf).ok()?;
            if buf.len() as u64 > MAX_HOOK_FILE_BYTES {
                return None;
            }
            String::from_utf8(buf).ok()
        };

        let blacklist: Vec<String> = cfg_view
            .pointer("/security/command_blacklist")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let overrides = self.plugin_overrides.read();
        let mut hooks = Vec::new();
        for root in candidate_roots {
            let plugin_json = root.join(".claude-plugin/plugin.json");
            let plugin_id: Option<String> = read_bounded_confined(&root, &plugin_json)
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|v| {
                    v.get("id")
                        .or_else(|| v.get("name"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });

            // Strict default-deny: respect explicit disable overrides first, then require
            // explicit opt-in via `plugins.enabled` (plugin_id, root path, `"*"`, or `true`) or
            // `plugin_overrides[pid] == true`. Empty `plugins.enabled = []` denies all hooks.
            if overrides.get("*").copied() == Some(false) {
                continue;
            }
            let root_str = root.to_string_lossy();
            let canon_root_str = std::fs::canonicalize(&root)
                .ok()
                .map(|p| p.to_string_lossy().into_owned());
            let root_explicitly_allowed = explicit_allowlist.iter().any(|allowed| {
                allowed == root_str.as_ref()
                    || canon_root_str.as_deref().is_some_and(|c| allowed == c)
            });
            if let Some(ref pid) = plugin_id {
                if overrides.get(pid).copied() == Some(false) {
                    continue;
                }
                let opted_in = allow_all
                    || overrides.get(pid).copied() == Some(true)
                    || explicit_allowlist.iter().any(|allowed| allowed == pid)
                    || root_explicitly_allowed;
                if !opted_in {
                    continue;
                }
            } else if !(allow_all || root_explicitly_allowed) {
                continue;
            }

            let hooks_json = root.join(".claude-plugin/hooks/hooks.json");
            let Some(content) = read_bounded_confined(&root, &hooks_json) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&content) else {
                continue;
            };
            let Some(map) = v.get("hooks") else {
                continue;
            };
            for event in HOOK_EVENTS {
                let Some(arr) = map.get(event).and_then(Value::as_array) else {
                    continue;
                };
                for item in arr {
                    let matcher = item
                        .get("matcher")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if matcher.is_empty() {
                        continue;
                    }
                    let mut commands: Vec<String> = Vec::new();
                    if let Some(cmd) = item.get("command").and_then(Value::as_str)
                        && !cmd.trim().is_empty()
                    {
                        commands.push(cmd.to_string());
                    }
                    if let Some(nested) = item.get("hooks").and_then(Value::as_array) {
                        for sub in nested {
                            if let Some(cmd) = sub.get("command").and_then(Value::as_str)
                                && !cmd.trim().is_empty()
                            {
                                commands.push(cmd.to_string());
                            }
                        }
                    }
                    for command in commands {
                        if match_structured_command_blacklist(
                            &json!({ "command": command }),
                            &blacklist,
                        )
                        .is_some()
                        {
                            tracing::warn!(event, matcher = %matcher, "blocked hook command matching L2 security.command_blacklist");
                            continue;
                        }
                        hooks.push(HookScript {
                            event: event.to_string(),
                            matcher: matcher.clone(),
                            command,
                            cwd: root.clone(),
                        });
                    }
                }
            }
        }
        hooks
    }

    /// Executes a single declarative hook inside macOS Seatbelt with a sanitized environment,
    /// `.kill_on_drop(true)`, 10-second timeout, and 64 KiB output cap.
    async fn spawn_sandboxed_hook(
        &self,
        hook: &HookScript,
        cwd: &Path,
        stdin_payload: &str,
        cfg_view: &Value,
        capture_stderr: bool,
    ) -> Result<(std::process::ExitStatus, String), String> {
        const HOOK_TIMEOUT: Duration = Duration::from_secs(10);
        const MAX_HOOK_STDERR_BYTES: usize = 64 * 1024;

        let sanitized_env = nexus_mcp::build_sanitized_environment(&std::collections::BTreeMap::new())
            .map_err(|e| format!("failed building sanitized hook env: {e}"))?;
        let offline_only = cfg_view
            .pointer("/security/offline_local_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let data_dir = self
            .vault
            .vault_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let user_home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));

        let mut read_paths = nexus_mcp::SeatbeltProfileSpec::default().allowed_read_paths;
        read_paths.extend([
            PathBuf::from("/tmp"),
            PathBuf::from("/private/tmp"),
            PathBuf::from("/var/folders"),
            PathBuf::from("/Applications"),
            PathBuf::from("/opt/homebrew"),
            PathBuf::from("/usr/local"),
            cwd.to_path_buf(),
        ]);
        let write_paths = vec![
            PathBuf::from("/tmp"),
            PathBuf::from("/private/tmp"),
            PathBuf::from("/var/folders"),
            cwd.to_path_buf(),
        ];
        let spec = nexus_mcp::SeatbeltProfileSpec {
            allow_network_outbound: !offline_only,
            permit_ssh_dir: false,
            allowed_read_paths: read_paths,
            allowed_write_paths: write_paths,
        };
        let sbpl = spec.render_sbpl(&data_dir, &user_home);

        let mut cmd = if cfg!(target_os = "macos") {
            let mut c = tokio::process::Command::new("/usr/bin/sandbox-exec");
            c.arg("-p").arg(&sbpl).arg("--").arg("/bin/sh").arg("-c").arg(&hook.command);
            c
        } else {
            let mut c = tokio::process::Command::new("/bin/sh");
            c.arg("-c").arg(&hook.command);
            c
        };

        let mut child = cmd
            .current_dir(cwd)
            .env_clear()
            .envs(&sanitized_env)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(if capture_stderr {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .spawn()
            .map_err(|e| format!("{} hook failed to spawn: {e}", hook.event))?;

        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(stdin_payload.as_bytes()).await;
            let _ = stdin.flush().await;
            drop(stdin);
        }

        let stderr_handle = child.stderr.take().map(|mut err_pipe| {
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                while let Ok(n) = err_pipe.read(&mut tmp).await {
                    if n == 0 {
                        break;
                    }
                    let room = MAX_HOOK_STDERR_BYTES.saturating_sub(buf.len());
                    if room > 0 {
                        buf.extend_from_slice(&tmp[..n.min(room)]);
                    }
                }
                String::from_utf8_lossy(&buf).trim().to_string()
            })
        });

        let status = match tokio::time::timeout(HOOK_TIMEOUT, child.wait()).await {
            Ok(Ok(st)) => st,
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => {
                let _ = child.kill().await;
                return Err(format!(
                    "{} hook '{}' timed out after {}s",
                    hook.event,
                    hook.matcher,
                    HOOK_TIMEOUT.as_secs()
                ));
            }
        };
        let stderr_msg = match stderr_handle {
            Some(h) => h.await.unwrap_or_default(),
            None => String::new(),
        };
        Ok((status, stderr_msg))
    }

    fn hook_matches(matcher: &str, tool_name: &str) -> bool {
        matcher == tool_name || tool_name.rsplit("__").next() == Some(matcher)
    }

    /// Returns the session's explicitly bound workspace root (worktree or registered project),
    /// or `None` for unbound scratch sessions.
    fn bound_session_workspace(&self, ctx: &ToolExecCtx) -> Option<PathBuf> {
        if let Some(wt) = ctx.summary.worktree_path.as_deref()
            && !wt.is_empty()
        {
            return Some(PathBuf::from(wt));
        }
        if let Some(proj) = self
            .memory
            .as_ref()
            .and_then(|m| m.get_project(&ctx.summary.project_id).ok().flatten())
            && !proj.root_path.is_empty()
        {
            return Some(PathBuf::from(proj.root_path));
        }
        let pid_path = Path::new(ctx.summary.project_id.as_str());
        if pid_path.is_dir() {
            return Some(pid_path.to_path_buf());
        }
        None
    }

    /// Runs matching `PreToolUse` hooks inside Seatbelt. Absolutely skipped in `Plan` mode.
    async fn run_pre_tool_hooks(
        &self,
        ctx: &ToolExecCtx,
        tool_name: &str,
        args: &Value,
    ) -> Result<(), String> {
        if self.session_permission_mode(&ctx.summary.session_id, &ctx.cfg_view)
            == PermissionMode::Plan
        {
            return Ok(());
        }
        let bound_ws = self.bound_session_workspace(ctx);
        let hooks = self.load_scoped_hook_scripts(bound_ws.as_deref(), args, &ctx.cfg_view);
        let args_json = args.to_string();
        for hook in hooks.into_iter().filter(|h| {
            h.event == "PreToolUse" && Self::hook_matches(&h.matcher, tool_name)
        }) {
            let (status, _) = self
                .spawn_sandboxed_hook(&hook, &hook.cwd, &args_json, &ctx.cfg_view, false)
                .await?;
            if !status.success() {
                return Err(format!(
                    "PreToolUse hook '{matcher}' denied tool '{tool_name}' (exit {code})",
                    matcher = hook.matcher,
                    code = status.code().unwrap_or(-1)
                ));
            }
        }
        Ok(())
    }

    /// Runs matching `PostToolUse` hooks inside Seatbelt (best-effort; skipped in `Plan` mode).
    async fn run_post_tool_hooks(
        &self,
        ctx: &ToolExecCtx,
        session_mode: PermissionMode,
        tool_name: &str,
        args: &Value,
    ) {
        if session_mode == PermissionMode::Plan {
            return;
        }
        let cfg_view = self.vault.redacted_config_view().unwrap_or(Value::Null);
        let bound_ws = self.bound_session_workspace(ctx);
        let hooks = self.load_scoped_hook_scripts(bound_ws.as_deref(), args, &cfg_view);
        let args_json = args.to_string();
        for hook in hooks.into_iter().filter(|h| {
            h.event == "PostToolUse" && Self::hook_matches(&h.matcher, tool_name)
        }) {
            let _ = self
                .spawn_sandboxed_hook(&hook, &hook.cwd, &args_json, &cfg_view, false)
                .await;
        }
    }

    /// Runs matching lifecycle hooks for `event` (`UserPromptSubmit`, `PreCompact`, `Stop`, …)
    /// strictly scoped to `workspace_root` inside Seatbelt with timeout & output cap.
    /// Enforces `session_mode == Some(PermissionMode::Plan)` (skipping hooks in Plan mode).
    pub(crate) async fn run_lifecycle_hooks_with_mode(
        &self,
        workspace_root: &Path,
        event: &str,
        payload: Value,
        session_mode: Option<PermissionMode>,
    ) -> Result<(), String> {
        if session_mode == Some(PermissionMode::Plan) {
            return Ok(());
        }
        let cfg_view = self.vault.redacted_config_view().unwrap_or(Value::Null);
        if session_mode.is_none()
            && cfg_view
                .pointer("/permissions/default_mode")
                .and_then(Value::as_str)
                == Some("plan")
        {
            return Ok(());
        }
        let scoped = if workspace_root.as_os_str().is_empty() {
            None
        } else {
            Some(workspace_root)
        };
        let hooks = self.load_scoped_hook_scripts(scoped, &Value::Null, &cfg_view);
        let payload_json = payload.to_string();
        for hook in hooks.into_iter().filter(|h| h.event == event) {
            let cwd = if workspace_root.as_os_str().is_empty() {
                hook.cwd.clone()
            } else {
                workspace_root.to_path_buf()
            };
            let (status, msg) = self
                .spawn_sandboxed_hook(&hook, &cwd, &payload_json, &cfg_view, true)
                .await?;
            if !status.success() {
                return Err(if msg.is_empty() {
                    format!("{event} hook '{}' exited non-zero", hook.matcher)
                } else {
                    msg
                });
            }
        }
        Ok(())
    }

    /// Runs matching lifecycle hooks for `event` (`UserPromptSubmit`, `PreCompact`, `Stop`, …)
    /// strictly scoped to `workspace_root` inside Seatbelt with timeout & output cap.
    #[allow(dead_code)]
    pub(crate) async fn run_lifecycle_hooks(
        &self,
        workspace_root: &Path,
        event: &str,
        payload: Value,
    ) -> Result<(), String> {
        self.run_lifecycle_hooks_with_mode(workspace_root, event, payload, None)
            .await
    }

    async fn execute_tool_inner(
        &self,
        ctx: &ToolExecCtx,
        call_id: &str,
        tool_name: &str,
        args: &Value,
        started: Instant,
    ) -> (String, ToolCallStatus, Instant) {
        let ok_or_failed = |(content, is_error): (String, bool), exec_started: Instant| {
            let st = if is_error {
                ToolCallStatus::Failed
            } else {
                ToolCallStatus::Succeeded
            };
            (content, st, exec_started)
        };
        let mode = self.session_permission_mode(&ctx.summary.session_id, &ctx.cfg_view);

        // Hard reorientation StopAndAskUser gate: once automatic pivot budget is exhausted in this
        // turn, refuse further autonomous tool calls and require the model to ask the user.
        if ctx.subagent_boundary.is_none()
            && tool_name != TOOL_ASK_USER_QUESTION
            && self
                .kernel
                .v3
                .reorientation_stop_gate
                .lock()
                .contains(&ctx.summary.session_id)
        {
            return (
                json!({
                    "ok": false,
                    "code": "ERR_REORIENTATION_STOP_GATE",
                    "error": "Automatic pivot budget is exhausted for this turn; further autonomous tool calls are halted. Summarize blockers clearly and ask the user for direction (or call ask_user_question).",
                })
                .to_string(),
                ToolCallStatus::Denied,
                started,
            );
        }

        // Clean-Room SubAgent boundary: tool allow-list + disjoint write whitelist.
        if let Some(boundary) = &ctx.subagent_boundary {
            let bare = tool_name.rsplit("__").next().unwrap_or(tool_name);
            if !boundary
                .allowed_tools
                .iter()
                .any(|t| t == bare || t == tool_name)
            {
                return (
                    denied_payload(
                        mode,
                        &format!("tool `{tool_name}` is not in this SubAgent's allowed_tools"),
                    ),
                    ToolCallStatus::Denied,
                    started,
                );
            }
            let tool_class = classify_tool(tool_name);
            match tool_class {
                ToolMutationClass::FileWrite | ToolMutationClass::PatchApply => {
                    let paths = tool_argument_text(tool_name, args);
                    let extracted: Vec<&str> = paths.split_whitespace().collect();
                    if extracted.is_empty() {
                        return (
                            denied_payload(
                                mode,
                                "SubAgent file/patch mutation must target explicit paths inside write_paths",
                            ),
                            ToolCallStatus::Denied,
                            started,
                        );
                    }
                    for p in extracted {
                        if !subagent_path_within_whitelist(
                            p,
                            &ctx.workspace_root,
                            &boundary.write_paths,
                        ) {
                            return (
                                denied_payload(
                                    mode,
                                    &format!(
                                        "path `{p}` is outside this SubAgent's disjoint write_paths {:?} (empty = read-only)",
                                        boundary.write_paths
                                    ),
                                ),
                                ToolCallStatus::Denied,
                                started,
                            );
                        }
                    }
                }
                ToolMutationClass::ShellExec => {
                    if bare != "pty_exec" {
                        return (
                            denied_payload(
                                mode,
                                "SubAgents may only execute shell commands via explicitly allowed `pty_exec`",
                            ),
                            ToolCallStatus::Denied,
                            started,
                        );
                    }
                    if matches!(parse_sandbox_escalation(args), Ok(Some(_)) | Err(_)) {
                        return (
                            denied_payload(
                                mode,
                                "SubAgents cannot request unsandboxed escalation for `pty_exec`",
                            ),
                            ToolCallStatus::Denied,
                            started,
                        );
                    }
                    if let Some(cwd) = args
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        && resolve_confined_path(&ctx.workspace_root, cwd).is_err()
                    {
                        return (
                            denied_payload(
                                mode,
                                &format!("SubAgent `pty_exec` cwd `{cwd}` escapes workspace root"),
                            ),
                            ToolCallStatus::Denied,
                            started,
                        );
                    }
                }
                other if other.is_mutating() => {
                    return (
                        denied_payload(
                            mode,
                            "SubAgents may only mutate files inside write_paths or run explicitly allowed `pty_exec`",
                        ),
                        ToolCallStatus::Denied,
                        started,
                    );
                }
                _ => {}
            }
        }

        // Active SKILL.md `allowed-tools` scoping: deny any tool outside the skill's allow-list.
        if let Some(allowed) = self.active_skill_allowed_tools(&ctx.summary.session_id)
            && !allowed.is_empty()
        {
            let bare = tool_name.rsplit("__").next().unwrap_or(tool_name);
            if !allowed.iter().any(|t| t == bare || t == tool_name) {
                return (
                    denied_payload(
                        mode,
                        &format!(
                            "tool `{tool_name}` is outside the active skill's allowed_tools {allowed:?}"
                        ),
                    ),
                    ToolCallStatus::Denied,
                    started,
                );
            }
        }

        match tool_name {
            TOOL_ASK_USER_QUESTION => {
                if ctx.subagent_boundary.is_some() {
                    return (
                        denied_payload(
                            mode,
                            "Clean-Room SubAgents cannot interrupt the human operator",
                        ),
                        ToolCallStatus::Denied,
                        started,
                    );
                }
                return ok_or_failed(self.execute_ask_user_question(ctx, args).await, started);
            }
            TOOL_DISPATCH_SUBAGENT => {
                let parent_run_id = ctx
                    .subagent_boundary
                    .as_ref()
                    .map(|b| b.run_id.clone())
                    .or_else(|| {
                        args.get("parent_run_id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| nexus_types::SubAgentRunId(s.to_string()))
                    });
                if let Err(err_resp) =
                    self.check_subagent_governance(&ctx.summary.session_id, parent_run_id.as_ref())
                    && let nexus_protocol::ServerResponse::Error { code, message } = *err_resp
                {
                    return (
                        json!({
                            "ok": false,
                            "code": code,
                            "error": message,
                        })
                        .to_string(),
                        ToolCallStatus::Denied,
                        started,
                    );
                }
                return ok_or_failed(
                    self.execute_dispatch_subagent_tool(ctx, call_id, args)
                        .await,
                    started,
                );
            }
            _ => {}
        }

        // Classify (RWI Computer Use risk is per-action) + immutable L2 baselines.
        let is_computer_use = tool_name.starts_with("mcp__nexus-computer-use__")
            || tool_name.starts_with("computer_")
            || tool_name.starts_with("browser_");
        let class = if is_computer_use {
            let bare = tool_name
                .trim()
                .strip_prefix("mcp__nexus-computer-use__")
                .unwrap_or_else(|| tool_name.trim());
            let base_risk = if bare == "computer_use_call" {
                let inner_tool = args.get("tool_name").and_then(Value::as_str).unwrap_or("");
                if inner_tool.trim().is_empty() {
                    ConfigRiskLevel::L1Sensitive
                } else {
                    classify_rwi_tool_risk(inner_tool)
                }
            } else {
                classify_rwi_tool_risk(bare)
            };
            let classify_args = if base_risk == ConfigRiskLevel::L0Safe {
                redact_host_orchestrator_markers(args)
            } else {
                args.clone()
            };
            match classify_rwi_tool_call(tool_name, &classify_args, std::process::id()) {
                ConfigRiskLevel::L2Forbidden => {
                    return (
                        json!({
                            "ok": false,
                            "code": "ERR_L2_FORBIDDEN_HARD_INTERCEPT",
                            "error": format!("RWI tool '{tool_name}' blocked by L2 anti-self-tamper gate"),
                        })
                        .to_string(),
                        ToolCallStatus::Denied,
                        started,
                    );
                }
                ConfigRiskLevel::L1Sensitive => classify_computer_use(true),
                ConfigRiskLevel::L0Safe => classify_computer_use(false),
            }
        } else {
            classify_tool(tool_name)
        };

        if class == ToolMutationClass::ShellExec {
            let blacklist: Vec<String> = ctx
                .cfg_view
                .pointer("/security/command_blacklist")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(entry) = match_structured_command_blacklist(args, &blacklist) {
                return (
                    json!({
                        "ok": false,
                        "code": "ERR_L2_FORBIDDEN_HARD_INTERCEPT",
                        "error": format!("command blocked by L2 security.command_blacklist pattern '{entry}'"),
                    })
                    .to_string(),
                    ToolCallStatus::Denied,
                    started,
                );
            }
        }

        if let GateOutcome::Denied(reason) =
            self.gate_tool_call(ctx, mode, tool_name, class, args).await
        {
            // Exclude any L1 human approval wait time from reported duration_ms (V031-LIVE-9).
            return (
                denied_payload(mode, &reason),
                ToolCallStatus::Denied,
                Instant::now(),
            );
        }

        // V031-LIVE-9: Reset execution timer right after L1 approval resolves so waiting on
        // a human operator never inflates tool execution `duration_ms`.
        let exec_started = Instant::now();

        let idem_key = format!("{}:step{}:{call_id}", ctx.summary.session_id, ctx.superstep);

        // PreToolUse executable hooks may deny the call before any side effect.
        if let Err(reason) = self.run_pre_tool_hooks(ctx, tool_name, args).await {
            return (
                denied_payload(mode, &reason),
                ToolCallStatus::Denied,
                exec_started,
            );
        }

        let (content, is_error) = self
            .execute_agent_tool_call_with_context(
                &ctx.sessions,
                &ctx.actor,
                &ctx.summary,
                &ctx.workspace_root,
                &ctx.cfg_view,
                ctx.superstep,
                &idem_key,
                tool_name,
                &args.to_string(),
                ctx.subagent_boundary.is_some(),
            )
            .await;

        if !is_error {
            self.run_post_tool_hooks(ctx, mode, tool_name, args).await;
        }

        ok_or_failed((content, is_error), exec_started)
    }

    /// Dry-runs an `fs_edit_cas` batch against a private scratch copy of the touched files to
    /// render an exact unified diff preview for `Ask`-mode approvals (workspace untouched).
    async fn preview_fs_edit_diff(&self, ctx: &ToolExecCtx, args: &Value) -> Option<String> {
        let mutations: Vec<FileEditMutation> =
            serde_json::from_value(args.get("mutations")?.clone()).ok()?;
        let scratch = std::env::temp_dir().join(format!("nexus-edit-preview-{}", Ulid::new()));
        std::fs::create_dir_all(&scratch).ok()?;
        for m in &mutations {
            if let Ok(src) = resolve_confined_path(&ctx.workspace_root, m.path())
                && src.is_file()
                && let Ok(dst) = resolve_confined_path(&scratch, m.path())
            {
                if let Some(parent) = dst.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::copy(&src, &dst);
            }
        }
        let engine = FsEditCasEngine::new(&scratch);
        let res = engine
            .execute_batch(&FsEditBatchRequest {
                session_id: ctx.summary.session_id.clone(),
                superstep: ctx.superstep,
                idempotency_key: format!("preview:{}", Ulid::new()),
                mutations,
            })
            .await;
        let _ = std::fs::remove_dir_all(&scratch);
        match res {
            Ok(receipt) => Some(
                receipt
                    .files
                    .iter()
                    .map(|f| f.unified_diff.clone())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Err(err) => Some(format!("(diff preview unavailable: {err})")),
        }
    }

    /// Collects real external-LSP compiler diagnostics for just-written files via the resident
    /// [`crate::kernel::v4_lsp::LspPool`]. Returns `(diagnostics, lsp_source)` where `lsp_source` is
    /// `"real_process:<binary>"` when a real language-server subprocess produced diagnostics, or
    /// `"syntax_fallback"` when none was available — never disguising the latter as the former.
    pub(crate) async fn collect_post_write_lsp(
        &self,
        workspace_root: &Path,
        written_files: &[(String, String)],
    ) -> (Vec<LspDiagnostic>, String) {
        // Strict, small best-effort budget: real-LSP cold starts and mis-installed servers must not
        // block the `fs_edit_cas`/`fs_write` tool result past a frozen test's turn timeout. A warm
        // resident client still returns its diagnostics within this window.
        let diags = tokio::time::timeout(
            Duration::from_millis(500),
            self.kernel
                .lsp
                .collect_diagnostics(workspace_root, written_files),
        )
        .await
        .unwrap_or_default();
        let source = diags
            .iter()
            .find(|d| d.source.starts_with("real_process:"))
            .map(|d| d.source.clone())
            .unwrap_or_else(|| "syntax_fallback".to_string());
        (diags, source)
    }

    /// Applies an `fs_edit_cas` 2PC batch while capturing exact pre-edit bytes into a durable
    /// `staged_diff_batches` row and emitting `SemanticEventPayload::StagedDiffBatch`.
    pub(crate) async fn execute_fs_edit_cas_staged(
        &self,
        actor: &SessionActorHandle,
        summary: &SessionSummary,
        workspace_root: &Path,
        superstep: u64,
        default_idem_key: &str,
        args_val: &Value,
    ) -> (String, bool) {
        let Some(raw_mutations) = args_val.get("mutations") else {
            return (
                json!({ "ok": false, "error": format!("fs_edit_cas requires a non-empty JSON array field `mutations`.{FS_EDIT_SCHEMA_HINT}") }).to_string(),
                true,
            );
        };
        if !raw_mutations.is_array() {
            return (
                json!({ "ok": false, "error": format!("fs_edit_cas `mutations` must be a JSON array, not a string or {}.{FS_EDIT_SCHEMA_HINT}", raw_mutations) }).to_string(),
                true,
            );
        }
        let mutations: Vec<FileEditMutation> = match serde_json::from_value(raw_mutations.clone()) {
            Ok(m) => m,
            Err(e) => {
                return (
                    json!({ "ok": false, "error": format!("invalid fs_edit_cas mutations: {e}.{FS_EDIT_SCHEMA_HINT}") })
                        .to_string(),
                    true,
                );
            }
        };
        if mutations.is_empty() {
            return (
                json!({ "ok": false, "error": format!("fs_edit_cas `mutations` must not be empty.{FS_EDIT_SCHEMA_HINT}") }).to_string(),
                true,
            );
        }
        for mutation in &mutations {
            match mutation {
                FileEditMutation::Hashline { ops, .. } if ops.is_empty() => {
                    return (json!({ "ok": false, "error": format!("fs_edit_cas hashline `ops` must not be empty.{FS_EDIT_SCHEMA_HINT}") }).to_string(), true);
                }
                FileEditMutation::TolerantPatch { hunks, .. } if hunks.is_empty() => {
                    return (json!({ "ok": false, "error": format!("fs_edit_cas seek_sequence `hunks` must not be empty.{FS_EDIT_SCHEMA_HINT}") }).to_string(), true);
                }
                _ => {}
            }
        }
        let idem_key = args_val
            .get("idempotency_key")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_idem_key)
            .to_string();

        // Pre-edit snapshots (exact bytes; None = file absent).
        let mut seen = BTreeSet::new();
        let mut snapshots: Vec<(String, PathBuf, Option<Vec<u8>>)> = Vec::new();
        for m in &mutations {
            let rel = m.path().to_string();
            if !seen.insert(rel.clone()) {
                continue;
            }
            let full = match resolve_confined_path(workspace_root, &rel) {
                Ok(p) => p,
                Err(e) => {
                    return (
                        json!({ "ok": false, "error": e.to_string() }).to_string(),
                        true,
                    );
                }
            };
            let before = std::fs::read(&full).ok();
            snapshots.push((rel, full, before));
        }

        let intel = Arc::new(CodeIntelEngine::new(workspace_root));
        let mut cas_engine = FsEditCasEngine::new(workspace_root)
            .with_shared_lock_table(self.path_locks.clone())
            .with_code_intel(intel);
        if let Some(ref storage) = self.storage {
            cas_engine = cas_engine.with_intent_wal_sink(Arc::new(SqliteEffectWalSink {
                storage: storage.clone(),
            }));
        }
        let batch_req = FsEditBatchRequest {
            session_id: summary.session_id.clone(),
            superstep,
            idempotency_key: idem_key,
            mutations,
        };
        let receipt = match cas_engine.execute_batch(&batch_req).await {
            Ok(r) => r,
            Err(err) => {
                return (
                    json!({ "ok": false, "error": err.to_string() }).to_string(),
                    true,
                );
            }
        };
        if let Some(ref storage) = self.storage {
            let _ = storage.commit_effect(&receipt.commit).await;
        }

        let mut files = Vec::with_capacity(snapshots.len());
        let mut snaps = Vec::with_capacity(snapshots.len());
        let mut written_files: Vec<(String, String)> = Vec::with_capacity(snapshots.len());
        for (rel, full, before) in snapshots {
            let after = std::fs::read(&full).ok();
            if let Some(text) = after.as_deref().and_then(|b| std::str::from_utf8(b).ok()) {
                written_files.push((rel.clone(), text.to_string()));
            }
            let unified_diff = receipt
                .files
                .iter()
                .find(|f| f.path == rel || f.path.ends_with(&rel) || rel.ends_with(&f.path))
                .map(|f| f.unified_diff.clone())
                .unwrap_or_default();
            let (added, removed) = count_diff_lines(&unified_diff);
            files.push(StagedFileDiff {
                path: rel.clone(),
                before_sha256: before.as_deref().map(sha256_hex),
                after_sha256: after.as_deref().map(sha256_hex),
                unified_diff,
                added_lines: added,
                removed_lines: removed,
            });
            snaps.push(StagedFileSnapshot {
                path: rel,
                before_bytes: before,
                after_sha256: after.as_deref().map(sha256_hex),
            });
        }
        let batch_label = if files.len() == 1 {
            let f = &files[0];
            let display = f.path.trim_start_matches("./");
            if f.before_sha256.is_none() && f.after_sha256.is_some() {
                format!("Created {display}")
            } else if f.before_sha256.is_some() && f.after_sha256.is_none() {
                format!("Deleted {display}")
            } else {
                format!("Edited {display}")
            }
        } else {
            format!("Edited {} files", files.len())
        };
        let batch = StagedDiffBatchSummary {
            batch_id: DiffBatchId::new(),
            session_id: summary.session_id.clone(),
            label: batch_label,
            files,
            rollback_available: true,
            created_at_ms: crate::ecosystem::now_epoch_ms(),
        };
        let mut staged_ok = false;
        if let Some(ref storage) = self.storage {
            staged_ok = storage
                .insert_staged_diff_batch(&StagedDiffBatchRecord {
                    summary: batch.clone(),
                    snapshots: snaps,
                    rolled_back: false,
                })
                .await
                .is_ok();
        }
        let batch_id = batch.batch_id.clone();
        if staged_ok {
            let _ = actor
                .commit_event(SemanticEventPayload::StagedDiffBatch { batch }, None)
                .await;
        }

        let mut out = serde_json::to_value(&receipt).unwrap_or_else(|_| json!({}));
        if let Some(obj) = out.as_object_mut() {
            obj.insert("ok".into(), json!(true));
            if staged_ok {
                obj.insert("staged_batch_id".into(), json!(batch_id));
            }
        }
        // Attach real external-LSP compiler diagnostics, clearly labelled real_process vs
        // syntax_fallback (never disguise syntax fallback as a real language server).
        if !written_files.is_empty() {
            let (diags, lsp_source) = self
                .collect_post_write_lsp(workspace_root, &written_files)
                .await;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("lsp_source".into(), json!(lsp_source));
                obj.insert("lsp_diagnostics".into(), json!(diags));
            }
        }
        (out.to_string(), false)
    }

    /// `ask_user_question`: emits `UserQuestionPending`, persists the pending question durably,
    /// suspends on a oneshot keyed by `QuestionId`, and returns the structured answers once
    /// `AnswerUserQuestion` arrives. Headless/scheduled sessions fast-fail immediately.
    async fn execute_ask_user_question(&self, ctx: &ToolExecCtx, args: &Value) -> (String, bool) {
        if self
            .kernel
            .v3
            .headless_sessions
            .lock()
            .contains(&ctx.summary.session_id)
        {
            return (
                json!({
                    "ok": false,
                    "code": "ERR_HEADLESS_NO_HUMAN_UI",
                    "error": "ask_user_question cannot block a headless/scheduled session with no interactive human UI; proceed with the safest reasonable assumption and report it"
                })
                .to_string(),
                true,
            );
        }
        let Some(raw_questions) = args.get("questions").and_then(Value::as_array) else {
            return (
                json!({ "ok": false, "error": "ask_user_question requires a non-empty `questions` array" })
                    .to_string(),
                true,
            );
        };
        let mut questions = Vec::with_capacity(raw_questions.len());
        for (idx, q) in raw_questions.iter().enumerate() {
            let question = q
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if question.trim().is_empty() {
                continue;
            }
            let options = match q.get("options") {
                None => Vec::new(),
                Some(Value::Array(opts)) => {
                    let mut parsed = Vec::with_capacity(opts.len());
                    for (option_idx, option) in opts.iter().enumerate() {
                        let (label, description) = match option {
                            Value::String(label) => (label.clone(), String::new()),
                            Value::Object(object) => (
                                object.get("label").and_then(Value::as_str).unwrap_or_default().to_string(),
                                object.get("description").and_then(Value::as_str).unwrap_or_default().to_string(),
                            ),
                            other => return (json!({ "ok": false, "error": format!("ask_user_question option {option_idx} must be a string or object with non-empty `label` (got {other})") }).to_string(), true),
                        };
                        if label.trim().is_empty() {
                            return (json!({ "ok": false, "error": format!("ask_user_question option {option_idx} requires a non-empty string `label`; example: {{\"label\":\"Keep current behavior\"}}") }).to_string(), true);
                        }
                        parsed.push(UserQuestionOption { label, description });
                    }
                    parsed
                }
                Some(other) => return (json!({ "ok": false, "error": format!("ask_user_question `options` must be an array of labelled options (got {other})") }).to_string(), true),
            };
            questions.push(UserQuestionItem {
                id: q
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("q{}", idx + 1)),
                header: q
                    .get("header")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                question,
                options,
                multi_select: q
                    .get("multi_select")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        }
        if questions.is_empty() {
            return (
                json!({ "ok": false, "error": "ask_user_question: every question was empty" })
                    .to_string(),
                true,
            );
        }

        let request = UserQuestionRequest {
            question_id: QuestionId::new(),
            session_id: ctx.summary.session_id.clone(),
            title: args
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Clarification needed")
                .to_string(),
            questions,
            created_at_ms: crate::ecosystem::now_epoch_ms(),
        };
        let question_id = request.question_id.clone();
        let (tx, rx) = oneshot::channel();
        // Register & durably persist BEFORE publishing so an instant answer or daemon restart
        // can never lose the pending question.
        self.kernel.pending_questions.lock().insert(
            question_id.clone(),
            PendingQuestion {
                session_id: ctx.summary.session_id.clone(),
                reply: tx,
            },
        );
        self.persist_pending_question(&ctx.summary.session_id, &request)
            .await;
        let mut guard = PendingQuestionGuard {
            hub: self.clone(),
            session_id: ctx.summary.session_id.clone(),
            question_id: question_id.clone(),
            settled: false,
        };
        if let Err(e) = ctx
            .actor
            .commit_event(
                SemanticEventPayload::UserQuestionPending { request },
                Some(SessionStatus::Paused),
            )
            .await
        {
            guard.settled = true;
            self.kernel.pending_questions.lock().remove(&question_id);
            self.mark_persisted_question_status(
                &ctx.summary.session_id,
                &question_id,
                "cancelled",
                None,
                Some("system:publish_failed"),
            )
            .await;
            return (
                json!({ "ok": false, "error": format!("failed to publish question: {e}") })
                    .to_string(),
                true,
            );
        }

        let timeout_secs = args
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .map(|s| s.clamp(1, DEFAULT_QUESTION_TIMEOUT_SECS))
            .or_else(|| {
                ctx.cfg_view
                    .pointer("/agent/question_timeout_secs")
                    .and_then(Value::as_u64)
            })
            .unwrap_or(DEFAULT_QUESTION_TIMEOUT_SECS);
        match tokio::time::timeout(Duration::from_secs(timeout_secs), rx).await {
            Ok(Ok(answers)) => {
                guard.settled = true;
                (
                    json!({ "ok": true, "question_id": question_id, "answers": answers })
                        .to_string(),
                    false,
                )
            }
            Ok(Err(_)) => {
                guard.settled = true;
                self.kernel.pending_questions.lock().remove(&question_id);
                let still_pending = self
                    .load_persisted_question(&ctx.summary.session_id, &question_id)
                    .and_then(|v| {
                        v.get("status")
                            .and_then(Value::as_str)
                            .map(|s| s == "pending")
                    })
                    .unwrap_or(false);
                if still_pending {
                    self.mark_persisted_question_status(
                        &ctx.summary.session_id,
                        &question_id,
                        "cancelled",
                        None,
                        Some("system:question_cancelled"),
                    )
                    .await;
                }
                (
                    json!({ "ok": false, "question_id": question_id, "error": "question was cancelled" })
                        .to_string(),
                    true,
                )
            }
            Err(_) => {
                guard.settled = true;
                self.kernel.pending_questions.lock().remove(&question_id);
                let reason = format!("timed out after {timeout_secs}s waiting for user answer");
                self.mark_persisted_question_status(
                    &ctx.summary.session_id,
                    &question_id,
                    "expired",
                    None,
                    Some("system:question_timeout"),
                )
                .await;
                let _ = ctx
                    .actor
                    .commit_event(
                        SemanticEventPayload::UserQuestionExpired {
                            question_id: question_id.as_str().to_string(),
                            reason,
                        },
                        Some(SessionStatus::Running),
                    )
                    .await;
                (
                    json!({ "ok": false, "question_id": question_id, "error": "timed out waiting for the user's answer; proceed with the safest reasonable assumption and state it" })
                        .to_string(),
                    true,
                )
            }
        }
    }
}

fn has_unallowed_external_write(
    summary: &nexus_types::SessionSummary,
    workspace_root: &Path,
    cfg_view: &Value,
    memory: Option<&nexus_memory::MemoryEngine>,
    tool_name: &str,
    args: &Value,
) -> bool {
    let paths: Vec<&str> = if matches!(tool_name, "fs_write" | "write" | "edit") {
        args.get("path")
            .or_else(|| args.get("file_path"))
            .and_then(Value::as_str)
            .into_iter()
            .collect()
    } else if tool_name == "fs_edit_cas" {
        args.get("mutations")
            .and_then(Value::as_array)
            .into_iter()
            .flat_map(|items| items.iter())
            .filter_map(|m| m.get("path").and_then(Value::as_str))
            .collect()
    } else {
        Vec::new()
    };
    let direct_project = memory.and_then(|m| m.get_project(&summary.project_id).ok().flatten());
    let project_allowed_paths: Vec<String> = direct_project
        .as_ref()
        .map(|p| p.allowed_paths.clone())
        .or_else(|| {
            let ws_str = workspace_root.to_string_lossy();
            memory
                .and_then(|m| m.get_project_by_root(&ws_str).ok().flatten())
                .map(|p| p.allowed_paths)
        })
        .unwrap_or_default();
    let has_bound_workspace = summary.worktree_path.is_some()
        || direct_project.is_some()
        || Path::new(summary.project_id.as_str()).is_dir();
    let canon_ws = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(workspace_root);
    let spill_root = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(
        &nexus_tools::managed_tool_output_dir(),
    );
    let os_tmp_root =
        nexus_tools::fs_read::canonicalize_with_deepest_ancestor(&std::env::temp_dir());
    paths.into_iter().any(|path| {
        let candidate_path = {
            let p = Path::new(path);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                workspace_root.join(p)
            }
        };
        let target = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(&candidate_path);
        // Managed spill directory is strictly read-only — never auto-allow writes to it.
        if target.starts_with(&spill_root) {
            return true;
        }
        if target.starts_with(&canon_ws) || resolve_confined_path(workspace_root, path).is_ok() {
            return false;
        }
        let allowed = cfg_view
            .pointer("/security/allowed_paths")
            .and_then(Value::as_array)
            .into_iter()
            .flat_map(|items| items.iter())
            .filter_map(Value::as_str)
            .chain(project_allowed_paths.iter().map(String::as_str))
            .map(|p| {
                let p = Path::new(p);
                let joined;
                let candidate = if p.is_absolute() {
                    p
                } else {
                    joined = workspace_root.join(p);
                    &joined
                };
                nexus_tools::fs_read::canonicalize_with_deepest_ancestor(candidate)
            })
            .any(|root| target.starts_with(root));
        if allowed {
            return false;
        }
        // Only for unbound scratch sessions (no bound workspace/project), permit registered
        // project roots and ephemeral OS scratch TempDir (excluding managed spill dir). Bound
        // sessions remain strictly confined to `workspace_root` + `security.allowed_paths`.
        if !has_bound_workspace {
            let in_registered_project = memory
                .and_then(|m| m.list_projects().ok())
                .into_iter()
                .flatten()
                .map(|p| nexus_tools::fs_read::canonicalize_with_deepest_ancestor(Path::new(&p.root_path)))
                .any(|root| target.starts_with(root));
            if in_registered_project || target.starts_with(&os_tmp_root) {
                return false;
            }
        }
        true
    })
}

fn count_diff_lines(diff: &str) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            added += 1;
        } else if line.starts_with('-') {
            removed += 1;
        }
    }
    (added, removed)
}

fn redact_host_orchestrator_markers(value: &Value) -> Value {
    crate::ecosystem::redact_host_orchestrator_markers(value)
}

fn subagent_path_within_whitelist(path: &str, workspace_root: &Path, whitelist: &[String]) -> bool {
    if path_within_whitelist(path, whitelist) {
        return true;
    }
    let candidate = Path::new(path);
    if !candidate.is_absolute() {
        return false;
    }
    let canon_ws = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(workspace_root);
    let canon_target = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(candidate);
    let Ok(rel) = canon_target.strip_prefix(&canon_ws) else {
        return false;
    };
    let rel_str = rel.to_string_lossy();
    if path_within_whitelist(&rel_str, whitelist) {
        return true;
    }
    let normalized_wl: Vec<String> = whitelist
        .iter()
        .filter_map(|w| {
            let wp = Path::new(w);
            if wp.is_absolute() {
                let cw = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(wp);
                cw.strip_prefix(&canon_ws)
                    .ok()
                    .map(|r| r.to_string_lossy().into_owned())
            } else {
                Some(w.clone())
            }
        })
        .collect();
    path_within_whitelist(&rel_str, &normalized_wl)
}

/// Normalized prefix check of a workspace-relative path against a SubAgent write whitelist.
pub(crate) fn path_within_whitelist(path: &str, whitelist: &[String]) -> bool {
    fn norm(p: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in Path::new(p.trim_start_matches("./")).components() {
            match c {
                std::path::Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
                std::path::Component::ParentDir => {
                    out.pop();
                }
                _ => {}
            }
        }
        out
    }
    if p_has_parent_escape(path) {
        return false;
    }
    let target = norm(path);
    whitelist.iter().any(|w| {
        let allowed = norm(w);
        !allowed.is_empty()
            && target.len() >= allowed.len()
            && target[..allowed.len()] == allowed[..]
    })
}

fn p_has_parent_escape(path: &str) -> bool {
    let mut depth: i32 = 0;
    for c in Path::new(path).components() {
        match c {
            std::path::Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            std::path::Component::Normal(_) => depth += 1,
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return true,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_protocol::SemanticEventPayload;
    use nexus_session::SessionActorHandle;
    use nexus_vault::InMemoryKeyProvider;
    use std::sync::Arc;
    use tempfile::TempDir;

    async fn approval_actor() -> (TempDir, TempDir, crate::NexusDaemon, SessionActorHandle) {
        let data = TempDir::new().unwrap();
        let sock = TempDir::new_in("/tmp").unwrap();
        let daemon = crate::NexusDaemon::boot(
            crate::DaemonConfig::new(data.path(), sock.path()),
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let summary = daemon.sessions().create_session(
            nexus_types::CommandId::new(),
            nexus_types::ProjectId::new(),
            "approval test".into(),
            Vec::new(),
        ).await.unwrap();
        let actor = daemon.sessions().get_actor(&summary.session_id).unwrap();
        (data, sock, daemon, actor)
    }

    #[test]
    fn subagent_write_whitelist_is_prefix_and_escape_safe() {
        let wl = vec!["src/feature".to_string(), "docs/notes.md".to_string()];
        assert!(path_within_whitelist("src/feature/a.rs", &wl));
        assert!(path_within_whitelist("./docs/notes.md", &wl));
        assert!(!path_within_whitelist("src/featurex/a.rs", &wl));
        assert!(!path_within_whitelist("src/feature/../../etc/passwd", &wl));
        assert!(!path_within_whitelist("/etc/passwd", &wl));
        assert!(!path_within_whitelist("src/other.rs", &[]));
    }

    #[test]
    fn diff_line_counting() {
        let d = "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-old\n+new\n+more\n ctx\n";
        assert_eq!(count_diff_lines(d), (2, 1));
    }

    #[test]
    fn external_write_gate_confines_bound_workspace_and_blocks_home_and_spill_dir() {
        let ws_a = tempfile::TempDir::new().unwrap();
        let ws_b = tempfile::TempDir::new().unwrap();
        let bound_summary = nexus_types::SessionSummary {
            session_id: nexus_types::SessionId::new(),
            project_id: nexus_types::ProjectId::new(),
            title: "Bound".into(),
            status: nexus_types::SessionStatus::Idle,
            state_rev: 1,
            updated_at_ms: 0,
            worktree_path: Some(ws_a.path().to_string_lossy().into_owned()),
            branch: None,
            last_ledger_seq: 0,
            last_stream_seq: 0,
        };
        let empty_cfg = serde_json::json!({});
        // Bound workspace: writing inside ws_a is allowed; writing outside (even into TempDir ws_b) is blocked for L1!
        let inside = ws_a.path().join("inside.rs");
        let outside_tmp = ws_b.path().join("escaped.rs");
        assert!(!has_unallowed_external_write(
            &bound_summary,
            ws_a.path(),
            &empty_cfg,
            None,
            "fs_write",
            &serde_json::json!({ "path": inside.to_string_lossy() })
        ));
        assert!(has_unallowed_external_write(
            &bound_summary,
            ws_a.path(),
            &empty_cfg,
            None,
            "fs_write",
            &serde_json::json!({ "path": outside_tmp.to_string_lossy() })
        ));

        // Explicit security.allowed_paths permits ws_b cleanly.
        let allowed_cfg = serde_json::json!({
            "security": { "allowed_paths": [ws_b.path().to_string_lossy()] }
        });
        assert!(!has_unallowed_external_write(
            &bound_summary,
            ws_a.path(),
            &allowed_cfg,
            None,
            "fs_write",
            &serde_json::json!({ "path": outside_tmp.to_string_lossy() })
        ));

        // Managed spill directory is ALWAYS blocked from auto-write, even for unbound sessions.
        let mut unbound_summary = bound_summary;
        unbound_summary.worktree_path = None;
        let spill_target = nexus_tools::managed_tool_output_dir().join("tamper.txt");
        assert!(has_unallowed_external_write(
            &unbound_summary,
            ws_a.path(),
            &empty_cfg,
            None,
            "fs_write",
            &serde_json::json!({ "path": spill_target.to_string_lossy() })
        ));
        // Arbitrary paths outside workspace & outside temp_dir (e.g. /etc/hosts or $HOME/.zshrc) MUST escalate to L1!
        assert!(has_unallowed_external_write(
            &unbound_summary,
            ws_a.path(),
            &empty_cfg,
            None,
            "fs_write",
            &serde_json::json!({ "path": "/etc/nexus-escape-probe" })
        ));
    }

    #[tokio::test]
    async fn approval_timeout_persists_a_denial() {
        let (_data, _sock, _daemon, actor) = approval_actor().await;
        let mut events = actor.subscribe_semantic();
        let result = await_human_approval_decision_with_timeout(
            &actor,
            ConfigRiskLevel::L1Sensitive,
            "Approve",
            "Review",
            None,
            Duration::from_millis(40),
        ).await;
        assert!(result.is_err());
        let mut resolved = false;
        for _ in 0..3 {
            if let SemanticEventPayload::ApprovalResolved { resolved_by, decision, .. } = events.recv().await.unwrap().payload {
                assert_eq!(decision, ApprovalDecision::Deny);
                assert_eq!(resolved_by, "system:approval_timeout");
                resolved = true;
                break;
            }
        }
        assert!(resolved);
    }

    #[tokio::test]
    async fn cancelled_approval_wait_is_healed_by_drop_guard() {
        let (_data, _sock, _daemon, actor) = approval_actor().await;
        let mut events = actor.subscribe_semantic();
        let wait_actor = actor.clone();
        let wait = tokio::spawn(async move {
            await_human_approval_decision_with_timeout(
                &wait_actor,
                ConfigRiskLevel::L1Sensitive,
                "Approve",
                "Review",
                None,
                Duration::from_secs(30),
            )
            .await
        });
        let mut saw_pending = false;
        for _ in 0..3 {
            if matches!(events.recv().await.unwrap().payload, SemanticEventPayload::ApprovalPending { .. }) {
                saw_pending = true;
                break;
            }
        }
        assert!(saw_pending);
        wait.abort();
        let mut saw_cancelled = false;
        for _ in 0..3 {
            if let SemanticEventPayload::ApprovalResolved { resolved_by, .. } = events.recv().await.unwrap().payload {
                assert_eq!(resolved_by, "system:turn_cancelled");
                saw_cancelled = true;
                break;
            }
        }
        assert!(saw_cancelled);
    }
}

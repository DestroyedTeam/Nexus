//! V3 structured Plan mode (`propose_plan` → `ApprovePlan` / `RejectPlan` → automatic
//! permission-mode transition), live `todo_write` checklist, autonomous `/goal` verification
//! loop contract, turn-level `/undo` (`UndoLastTurn`), and structured `output_schema` validation.

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use crate::kernel::tools::ToolExecCtx;
use crate::kernel::{bounded_preview, is_human_origin};
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_providers::CanonicalToolSpec;
use nexus_session::SessionManager;
use nexus_storage::SessionDocKind;
use nexus_types::{
    CallerOrigin, DiffBatchId, DiffHunkDecision, GoalId, GoalSpec, PermissionMode, PlanDraftRecord,
    PlanId, PlanStatus, RewindScope, SessionId, TodoStepItem, TodoStepStatus, ToolCallStatus,
    ToolCallTrace,
};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

pub(crate) const TOOL_PROPOSE_PLAN: &str = "propose_plan";
pub(crate) const TOOL_TODO_WRITE: &str = "todo_write";
pub(crate) const PLAN_CURRENT_KEY: &str = "current";
pub(crate) const TODOS_KEY: &str = "current";
pub(crate) const RUNTIME_GOAL_KEY: &str = "goal";
const DEFAULT_GOAL_ITERATIONS: u32 = 5;
const MAX_GOAL_ITERATIONS: u32 = 50;
const VERIFY_TIMEOUT_SECS: u64 = 600;
const VERIFY_PREVIEW_CHARS: usize = 2_000;

/// Kernel-intercepted V3 tool specs (deduplicated by name against V3-B Tier-0 specs).
pub(crate) fn v3_kernel_tool_specs() -> Vec<CanonicalToolSpec> {
    let step_schema = json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "title": { "type": "string" },
            "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "skipped", "failed"] },
            "detail": { "type": "string" }
        },
        "required": ["title"]
    });
    vec![
        CanonicalToolSpec {
            name: TOOL_PROPOSE_PLAN.into(),
            description: "Plan mode: submit a structured implementation plan (markdown + ordered steps) for human review. Execution tools stay blocked until the human approves; approval switches the session to target_execution_mode.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "markdown": { "type": "string" },
                    "steps": { "type": "array", "minItems": 1, "items": step_schema.clone() },
                    "target_execution_mode": { "type": "string", "enum": ["ask", "auto_edit", "full_access"] }
                },
                "required": ["title", "markdown", "steps"]
            }),
            cache_control: None,
        },
        CanonicalToolSpec {
            name: TOOL_TODO_WRITE.into(),
            description: "Replace the live task checklist shown to the user (full list every call). Keep exactly one step in_progress while working; mark steps completed as soon as they are done.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "steps": { "type": "array", "items": step_schema } },
                "required": ["steps"]
            }),
            cache_control: None,
        },
    ]
}

/// Appends V3 kernel tools not already offered (by name).
pub(crate) fn merge_v3_kernel_tools(tools: &mut Vec<CanonicalToolSpec>) {
    for spec in v3_kernel_tool_specs() {
        if !tools.iter().any(|t| t.name == spec.name) {
            tools.push(spec);
        }
    }
}

pub(crate) fn is_v3_kernel_tool(name: &str) -> bool {
    let bare = name.rsplit("__").next().unwrap_or(name);
    bare == TOOL_PROPOSE_PLAN || bare == TOOL_TODO_WRITE
}

#[derive(Debug)]
pub(crate) struct ParsedTodoWrite {
    pub steps: Vec<TodoStepItem>,
    pub warnings: Vec<String>,
}

fn parse_step_status(raw: &str) -> Result<TodoStepStatus, String> {
    let normalized = raw
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_");
    match normalized.as_str() {
        "pending" => Ok(TodoStepStatus::Pending),
        "in_progress" => Ok(TodoStepStatus::InProgress),
        "completed" => Ok(TodoStepStatus::Completed),
        "skipped" => Ok(TodoStepStatus::Skipped),
        "failed" => Ok(TodoStepStatus::Failed),
        "done" => Ok(TodoStepStatus::Completed),
        _ => Err(format!("invalid todo status `{raw}`; expected one of pending, in_progress, completed, skipped, failed")),
    }
}

fn todo_status_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key == "status" || key == "state" || key.contains("status") || key.contains("state")
}

fn todo_schema_error(message: impl Into<String>) -> String {
    json!({
        "ok": false,
        "error": message.into(),
        "expected_schema": {
            "steps": [{"id": "step-1", "title": "...", "status": "pending|in_progress|completed|skipped|failed"}]
        }
    }).to_string()
}

/// Strict checklist parser (`steps` / `todos` / `items`; string or object entries).
pub(crate) fn parse_todo_steps(args: &Value) -> Result<ParsedTodoWrite, String> {
    let arr = args
        .get("steps")
        .or_else(|| args.get("todos"))
        .or_else(|| args.get("items"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut warnings = Vec::new();
    let mut steps = Vec::new();
    for (i, v) in arr.iter().enumerate() {
        let step = match v {
            Value::String(s) if !s.trim().is_empty() => TodoStepItem {
                id: (i + 1).to_string(), title: s.trim().to_string(),
                status: TodoStepStatus::Pending, detail: None,
            },
            Value::Object(map) => {
                let Some(title) = v
                    .get("title")
                    .or_else(|| v.get("content"))
                    .or_else(|| v.get("task"))
                    .or_else(|| v.get("name"))
                    .or_else(|| v.get("text"))
                    .and_then(Value::as_str) else {
                    return Err(format!("step {} must contain a non-empty text field: `title`, `content`, `task`, `name`, or `text`", i + 1));
                };
                let title = title.trim().to_string();
                if title.is_empty() {
                    return Err(format!("step {} has an empty title/content/task/name field", i + 1));
                }
                let id = v
                        .get("id")
                        .map(|id| match id {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| (i + 1).to_string());
                let mut status = TodoStepStatus::Pending;
                let mut status_key = None;
                if v.get("done").is_some() {
                    let done = v.get("done").and_then(Value::as_bool)
                        .ok_or_else(|| format!("step `{id}` field `done` must be boolean"))?;
                    status = if done { TodoStepStatus::Completed } else { TodoStepStatus::Pending };
                    status_key = Some("done");
                }
                for (key, value) in map.iter().filter(|(key, _)| todo_status_key(key)) {
                    let raw = value.as_str().ok_or_else(|| format!("step `{id}` has non-string status-like field `{key}`; use canonical `status` with a string value"))?;
                    let parsed = parse_step_status(raw).map_err(|message| format!("step `{id}` field `{key}`: {message}; use canonical `status`"))?;
                    if key == "status" || status_key.is_none() {
                        status = parsed;
                        status_key = Some(key.as_str());
                    }
                }
                if let Some(key) = status_key.filter(|key| *key != "status") {
                    warnings.push(format!("Step '{id}' used alias key '{key}'; use canonical key 'status'."));
                }
                TodoStepItem {
                    id, title, status,
                    detail: v
                        .get("detail")
                        .or_else(|| v.get("description"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                }
            }
            Value::Array(_) | Value::Null | Value::Bool(_) | Value::Number(_) => {
                return Err(format!("step {} must be a string or object", i + 1));
            }
            _ => continue,
        };
        steps.push(step);
    }
    Ok(ParsedTodoWrite { steps, warnings })
}

fn parse_mode(raw: Option<&str>) -> Option<PermissionMode> {
    serde_json::from_value(Value::String(raw?.trim().to_ascii_lowercase())).ok()
}

// ===========================================================================================
// JSON Schema (structured output) validation
// ===========================================================================================

/// Extracts a JSON value from model output (raw, fenced, or embedded in prose).
pub(crate) fn extract_json_value(text: &str) -> Option<Value> {
    let t = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        return Some(v);
    }
    if let Some(inner) = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .and_then(|s| s.trim_end().strip_suffix("```"))
        && let Ok(v) = serde_json::from_str::<Value>(inner.trim())
    {
        return Some(v);
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(s), Some(e)) = (t.find(open), t.rfind(close))
            && s < e
            && let Ok(v) = serde_json::from_str::<Value>(&t[s..=e])
        {
            return Some(v);
        }
    }
    None
}

fn type_matches(v: &Value, ty: &str) -> bool {
    match ty {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        _ => true,
    }
}

fn validate_at(v: &Value, schema: &Value, path: &str, errors: &mut Vec<String>) {
    let Some(obj) = schema.as_object() else {
        return;
    };
    if let Some(ty) = obj.get("type") {
        let ok = match ty {
            Value::String(t) => type_matches(v, t),
            Value::Array(ts) => ts
                .iter()
                .filter_map(Value::as_str)
                .any(|t| type_matches(v, t)),
            _ => true,
        };
        if !ok {
            errors.push(format!(
                "{path}: expected type {ty}, found {}",
                short_type(v)
            ));
            return;
        }
    }
    if let Some(Value::Array(options)) = obj.get("enum")
        && !options.contains(v)
    {
        errors.push(format!(
            "{path}: value {v} not in enum {}",
            Value::Array(options.clone())
        ));
    }
    if let Some(map) = v.as_object() {
        if let Some(Value::Array(req)) = obj.get("required") {
            for key in req.iter().filter_map(Value::as_str) {
                if !map.contains_key(key) {
                    errors.push(format!("{path}: missing required property `{key}`"));
                }
            }
        }
        if let Some(Value::Object(props)) = obj.get("properties") {
            for (k, sub) in props {
                if let Some(child) = map.get(k) {
                    validate_at(child, sub, &format!("{path}.{k}"), errors);
                }
            }
            if obj.get("additionalProperties") == Some(&Value::Bool(false)) {
                for k in map.keys() {
                    if !props.contains_key(k) {
                        errors.push(format!("{path}: unexpected property `{k}`"));
                    }
                }
            }
        }
    }
    if let (Some(items), Some(arr)) = (obj.get("items"), v.as_array()) {
        for (i, child) in arr.iter().enumerate() {
            validate_at(child, items, &format!("{path}[{i}]"), errors);
        }
    }
}

fn short_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Validates model output text against a JSON Schema subset (type / required / properties /
/// items / enum / additionalProperties=false). Returns the parsed value or the violations.
pub(crate) fn validate_structured_output(text: &str, schema: &Value) -> Result<Value, Vec<String>> {
    let Some(v) = extract_json_value(text) else {
        return Err(vec!["output is not valid JSON".to_string()]);
    };
    let mut errors = Vec::new();
    validate_at(&v, schema, "$", &mut errors);
    if errors.is_empty() {
        Ok(v)
    } else {
        Err(errors)
    }
}

/// Runs a `/goal` verification command via `sh -c` in the workspace (bounded, kill-on-drop).
pub(crate) async fn run_verification_command(cmd: &str, cwd: &Path) -> (bool, Option<i32>, String) {
    let fut = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(cwd)
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(VERIFY_TIMEOUT_SECS), fut).await {
        Ok(Ok(out)) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&out.stderr);
            if !stderr.trim().is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&stderr);
            }
            (
                out.status.success(),
                out.status.code(),
                bounded_preview(text.trim(), VERIFY_PREVIEW_CHARS),
            )
        }
        Ok(Err(e)) => (
            false,
            None,
            format!("failed to spawn verification command: {e}"),
        ),
        Err(_) => (
            false,
            None,
            format!("verification command timed out after {VERIFY_TIMEOUT_SECS}s"),
        ),
    }
}

fn err(code: &str, message: impl Into<String>) -> ServerResponse {
    ServerResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

impl NexusEcosystemHub {
    pub(crate) fn session_goal(&self, session_id: &SessionId) -> Option<GoalSpec> {
        self.load_doc(SessionDocKind::RuntimeState, session_id, RUNTIME_GOAL_KEY)
    }

    pub(crate) async fn save_goal(&self, goal: &GoalSpec) -> bool {
        self.save_doc(
            SessionDocKind::RuntimeState,
            &goal.session_id,
            RUNTIME_GOAL_KEY,
            goal,
        )
        .await
    }

    pub(crate) fn session_todos(&self, session_id: &SessionId) -> Vec<TodoStepItem> {
        self.load_doc(SessionDocKind::Todos, session_id, TODOS_KEY)
            .unwrap_or_default()
    }

    fn current_plan(&self, session_id: &SessionId) -> Option<PlanDraftRecord> {
        self.load_doc(SessionDocKind::Plan, session_id, PLAN_CURRENT_KEY)
    }

    pub(crate) fn session_plan_awaiting_approval(&self, session_id: &SessionId) -> bool {
        self.current_plan(session_id)
            .is_some_and(|plan| plan.status == PlanStatus::AwaitingApproval)
    }

    async fn store_plan(&self, plan: &PlanDraftRecord) {
        self.save_doc(
            SessionDocKind::Plan,
            &plan.session_id,
            plan.plan_id.as_str(),
            plan,
        )
        .await;
        self.save_doc(
            SessionDocKind::Plan,
            &plan.session_id,
            PLAN_CURRENT_KEY,
            plan,
        )
        .await;
    }

    /// Intercepts kernel-owned V3 tools (`propose_plan`, `todo_write`) inside the agent turn.
    pub(crate) async fn execute_v3_kernel_tool(
        &self,
        exec: &ToolExecCtx,
        call_id: &str,
        name: &str,
        arguments_json: &str,
    ) -> (String, bool) {
        let started = Instant::now();
        let bare = name.rsplit("__").next().unwrap_or(name);
        let args: Value = match serde_json::from_str(arguments_json) {
            Ok(value) => value,
            Err(err) => {
                let message = format!("invalid JSON arguments for `{bare}`: {err}; expected an object such as {{\"steps\":[{{\"title\":\"...\",\"status\":\"pending\"}}]}}");
                let content = todo_schema_error(message);
                self.emit_tool_trace(&exec.actor, ToolCallTrace {
                    call_id: call_id.to_string(), tool_name: name.to_string(),
                    summary: "Invalid V3 kernel tool arguments".into(),
                    arguments_preview: Some(bounded_preview(arguments_json, 240)),
                    output_preview: Some(bounded_preview(&content, 400)),
                    status: ToolCallStatus::Failed,
                    duration_ms: Some(started.elapsed().as_millis() as u64),
                    superstep: Some(exec.superstep.min(u64::from(u32::MAX)) as u32),
                }).await;
                return (content, true);
            }
        };
        let session_id = exec.summary.session_id.clone();
        let (content, is_error) = match bare {
            TOOL_PROPOSE_PLAN => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let markdown = args
                    .get("markdown")
                    .or_else(|| args.get("plan"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let steps_present = args.get("steps").or_else(|| args.get("todos")).or_else(|| args.get("items"));
                if title.is_none() {
                    (
                        json!({"ok": false, "error": "propose_plan requires a non-empty `title`"})
                            .to_string(),
                        true,
                    )
                } else if markdown.trim().is_empty() {
                    (
                        json!({ "ok": false, "error": "propose_plan requires non-empty `markdown`" })
                            .to_string(),
                        true,
                    )
                } else if !steps_present.is_some_and(Value::is_array) {
                    (json!({"ok": false, "error": "propose_plan requires a non-empty `steps` array"}).to_string(), true)
                } else {
                    let now = now_epoch_ms();
                    let target_result = match args.get("target_execution_mode").and_then(Value::as_str) {
                        None => Ok(PermissionMode::AutoEdit),
                        Some(raw) => parse_mode(Some(raw))
                            .filter(|m| *m != PermissionMode::Plan)
                            .ok_or_else(|| format!("invalid `target_execution_mode` `{raw}`; expected one of: ask, auto_edit, full_access")),
                    };
                    match target_result {
                        Err(err) => (json!({"ok": false, "error": err}).to_string(), true),
                        Ok(target) => match parse_todo_steps(&args) {
                            Err(message) => (todo_schema_error(message), true),
                            Ok(ParsedTodoWrite { steps, .. }) if steps.is_empty() => (json!({"ok": false, "error": "propose_plan requires a non-empty `steps` array"}).to_string(), true),
                            Ok(parsed) => {
                                let plan = PlanDraftRecord {
                                    plan_id: PlanId::new(),
                                    session_id: session_id.clone(),
                                    title: title.unwrap_or_default(),
                                    markdown,
                                    steps: parsed.steps,
                                    target_execution_mode: target,
                                    status: PlanStatus::AwaitingApproval,
                                    created_at_ms: now,
                                    updated_at_ms: now,
                                };
                                self.store_plan(&plan).await;
                                let _ = exec.actor.commit_event(
                                    SemanticEventPayload::PlanProposed { plan: plan.clone() },
                                    None,
                                ).await;
                                (
                                    json!({
                                        "ok": true,
                                        "plan_id": plan.plan_id,
                                        "status": "awaiting_approval",
                                        "note": "Plan recorded and shown to the human for approval. Do not start editing until it is approved; summarize the plan and stop.",
                                    }).to_string(),
                                    false,
                                )
                            }
                        },
                    }
                }
            }
            _ => {
                match parse_todo_steps(&args) {
                    Err(message) => (todo_schema_error(message), true),
                    Ok(ParsedTodoWrite { steps, warnings: _ }) if steps.is_empty() => (
                        json!({ "ok": false, "error": "todo_write requires a non-empty `steps` array" }).to_string(), true,
                    ),
                    Ok(ParsedTodoWrite { steps, warnings }) => {
                        self.save_doc(SessionDocKind::Todos, &session_id, TODOS_KEY, &steps).await;
                        let _ = exec.actor.commit_event(
                            SemanticEventPayload::TodoChecklistUpdated { steps: steps.clone() },
                            None,
                        ).await;
                        let done = steps.iter().filter(|s| s.status == TodoStepStatus::Completed).count();
                        let counts = |status| steps.iter().filter(|s| s.status == status).count();
                        (
                            json!({
                                "ok": true,
                                "total": steps.len(), "steps_count": steps.len(), "steps": steps.len(),
                                "completed": done,
                                "pending": counts(TodoStepStatus::Pending),
                                "in_progress": counts(TodoStepStatus::InProgress),
                                "skipped": counts(TodoStepStatus::Skipped),
                                "failed": counts(TodoStepStatus::Failed),
                                "normalized_steps": steps.iter().map(|step| json!({
                                    "id": step.id, "title": step.title,
                                    "status": serde_json::to_value(step.status).unwrap_or_else(|_| json!("pending")),
                                })).collect::<Vec<_>>(),
                                "warnings": (!warnings.is_empty()).then_some(warnings),
                            }).to_string(), false,
                        )
                    }
                }
            }
        };
        self.emit_tool_trace(
            &exec.actor,
            ToolCallTrace {
                call_id: call_id.to_string(),
                tool_name: name.to_string(),
                summary: if bare == TOOL_PROPOSE_PLAN {
                    "Propose plan".into()
                } else {
                    "Update checklist".into()
                },
                arguments_preview: Some(bounded_preview(arguments_json, 240)),
                output_preview: Some(bounded_preview(&content, 400)),
                status: if is_error {
                    ToolCallStatus::Failed
                } else {
                    ToolCallStatus::Succeeded
                },
                duration_ms: Some(started.elapsed().as_millis() as u64),
                superstep: Some(exec.superstep.min(u64::from(u32::MAX)) as u32),
            },
        )
        .await;
        (content, is_error)
    }

    /// Batches staged in the most recent turn that still has live (un-rolled-back) edits.
    fn undo_candidates(
        &self,
        session_id: &SessionId,
        target_ledger_seq: Option<u64>,
    ) -> (u64, Vec<DiffBatchId>) {
        let Some(storage) = self.storage.as_ref() else {
            return (0, Vec::new());
        };
        let events = storage.load_events_after(session_id, 0).unwrap_or_default();
        // (turn_prompt_seq, batches in commit order)
        let mut turns: Vec<(u64, Vec<DiffBatchId>)> = Vec::new();
        for ev in &events {
            match &ev.payload {
                SemanticEventPayload::UserPromptCommitted { .. } => {
                    turns.push((ev.ledger_seq, Vec::new()));
                }
                SemanticEventPayload::StagedDiffBatch { batch } if batch.rollback_available => {
                    if turns.is_empty() {
                        turns.push((0, Vec::new()));
                    }
                    if let Some(last) = turns.last_mut()
                        && !last.1.contains(&batch.batch_id)
                    {
                        last.1.push(batch.batch_id.clone());
                    }
                }
                _ => {}
            }
        }
        let live = |ids: &[DiffBatchId]| -> Vec<DiffBatchId> {
            ids.iter()
                .filter(|id| {
                    storage
                        .get_staged_diff_batch(id)
                        .ok()
                        .flatten()
                        .is_some_and(|r| !r.rolled_back)
                })
                .cloned()
                .collect()
        };
        if let Some(target) = target_ledger_seq {
            let ids: Vec<DiffBatchId> = turns
                .iter()
                .filter(|(seq, _)| *seq > target)
                .flat_map(|(_, ids)| live(ids))
                .collect();
            return (target, ids);
        }
        for (seq, ids) in turns.iter().rev() {
            let l = live(ids);
            if !l.is_empty() {
                return (seq.saturating_sub(1), l);
            }
        }
        let last_prompt = turns.last().map(|(s, _)| s.saturating_sub(1)).unwrap_or(0);
        if let Ok(all_batches) = storage.list_staged_diff_batches(session_id) {
            let fallback: Vec<DiffBatchId> = all_batches
                .into_iter()
                .filter(|b| b.rollback_available)
                .map(|b| b.batch_id)
                .collect();
            if !fallback.is_empty() {
                return (last_prompt, fallback);
            }
        }
        (last_prompt, Vec::new())
    }

    pub(crate) async fn handle_v3_plan_request(
        &self,
        sessions: &SessionManager,
        caller_origin: CallerOrigin,
        client_label: &str,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        let resp = match req {
            ClientRequest::ApplyDiffHunkDecision { decision } => {
                if !is_human_origin(caller_origin) {
                    return Some(err(
                        nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
                        "diff hunk decisions require a verified human surface",
                    ));
                }
                if !decision.persist_to_disk {
                    return Some(ServerResponse::DiffHunkDecisionApplied { persisted: false });
                }
                let Some(storage) = self.storage.as_ref() else {
                    return Some(err(
                        "ERR_STORAGE_UNAVAILABLE",
                        "diff hunk decisions require SQLite storage",
                    ));
                };
                let record = match storage.get_staged_diff_batch(&decision.batch_id) {
                    Ok(Some(record)) => record,
                    Ok(None) => {
                        return Some(err(
                            "ERR_DIFF_BATCH_NOT_FOUND",
                            format!("diff batch not found: {}", decision.batch_id),
                        ));
                    }
                    Err(e) => return Some(err("ERR_STORAGE", e.to_string())),
                };
                if record.summary.session_id != decision.session_id {
                    return Some(err(
                        "ERR_DIFF_BATCH_SESSION_MISMATCH",
                        "diff batch belongs to another session",
                    ));
                }
                let Some(snapshot) = record
                    .snapshots
                    .iter()
                    .find(|s| s.path == decision.file_path)
                else {
                    return Some(err(
                        "ERR_DIFF_FILE_NOT_FOUND",
                        format!("file not found in diff batch: {}", decision.file_path),
                    ));
                };
                let file_diff = record.summary.files.iter().find(|f| f.path == decision.file_path).map(|f| f.unified_diff.as_str()).unwrap_or("");
                let hunk_headers = file_diff.lines().filter(|line| line.starts_with("@@")).collect::<Vec<_>>();
                if decision.hunk_index as usize >= hunk_headers.len().max(1) {
                    return Some(err("ERR_DIFF_HUNK_NOT_FOUND", "hunk index is out of range"));
                }
                let Ok(actor) = sessions.get_actor(&decision.session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {}", decision.session_id),
                    ));
                };
                let summary = match actor.summary().await {
                    Ok(s) => s,
                    Err(e) => return Some(e.to_server_error_response()),
                };
                let root = self
                    .memory
                    .as_ref()
                    .map(|m| crate::ecosystem::resolve_session_workspace_root(&summary, m))
                    .unwrap_or_else(crate::ecosystem::safe_default_workspace_root);
                let full = match nexus_tools::resolve_confined_path(&root, &decision.file_path) {
                    Ok(p) => p,
                    Err(e) => return Some(err("ERR_DIFF_PATH", e.to_string())),
                };
                let current_hash = std::fs::read(&full).ok().map(|bytes| crate::kernel::sha256_hex(&bytes));
                if current_hash != snapshot.after_sha256 {
                    return Some(err("ERR_DIFF_CAS_CONFLICT", "file changed since staged diff; refusing to apply hunk decision"));
                }
                let mut decisions = parse_file_hunk_decisions(&record.summary.label);
                let file_state = decisions.entry(decision.file_path.clone()).or_default();
                if matches!(decision.decision, DiffHunkDecision::Reject) {
                    if file_state.rejected.contains(&decision.hunk_index) {
                        return Some(err("ERR_DIFF_HUNK_ALREADY_DECIDED", "hunk was already rejected"));
                    }
                    let current_bytes = match std::fs::read(&full) { Ok(b) => b, Err(e) => return Some(err("ERR_DIFF_IO", e.to_string())) };
                    let permissions = std::fs::metadata(&full).ok().map(|m| m.permissions());
                    match &snapshot.before_bytes {
                        Some(before) => {
                            let updated_bytes = match reject_unified_hunk(before, &current_bytes, file_diff, decision.hunk_index as usize, &hunk_headers, &file_state.rejected) {
                                Ok(bytes) => bytes,
                                Err(e) => return Some(err("ERR_DIFF_HUNK", e)),
                            };
                            let tmp = full.with_file_name(format!(".nexus-hunk-{}.tmp", ulid::Ulid::new()));
                            if let Err(e) = std::fs::write(&tmp, &updated_bytes) { return Some(err("ERR_DIFF_IO", e.to_string())); }
                            if let Some(perms) = permissions && let Err(e) = std::fs::set_permissions(&tmp, perms) { let _ = std::fs::remove_file(&tmp); return Some(err("ERR_DIFF_IO", e.to_string())); }
                            if let Err(e) = std::fs::rename(&tmp, &full) { let _ = std::fs::remove_file(&tmp); return Some(err("ERR_DIFF_IO", e.to_string())); }
                            let mut updated = record.clone();
                            updated.snapshots.iter_mut().find(|s| s.path == decision.file_path).unwrap().after_sha256 = Some(crate::kernel::sha256_hex(&updated_bytes));
                            file_state.accepted.remove(&decision.hunk_index);
                            file_state.rejected.insert(decision.hunk_index);
                            updated.summary.label = encode_file_hunk_decisions(&record.summary.label, &decisions);
                            if all_batch_files_reverted(&updated, &decisions) {
                                updated.rolled_back = true;
                                updated.summary.rollback_available = false;
                            }
                            if storage.update_staged_diff_batch(&updated).await.is_err() { return Some(err("ERR_STORAGE", "failed to persist diff hunk decision")); }
                        }
                        None => {
                            if let Err(e) = std::fs::remove_file(&full) {
                                return Some(err("ERR_DIFF_IO", e.to_string()));
                            }
                            let mut updated = record.clone();
                            updated.snapshots.iter_mut().find(|s| s.path == decision.file_path).unwrap().after_sha256 = None;
                            file_state.accepted.remove(&decision.hunk_index);
                            file_state.rejected.insert(decision.hunk_index);
                            updated.summary.label = encode_file_hunk_decisions(&record.summary.label, &decisions);
                            if all_batch_files_reverted(&updated, &decisions) {
                                updated.rolled_back = true;
                                updated.summary.rollback_available = false;
                            }
                            if storage.update_staged_diff_batch(&updated).await.is_err() { return Some(err("ERR_STORAGE", "failed to persist diff hunk decision")); }
                        }
                    }
                } else {
                    if file_state.rejected.contains(&decision.hunk_index) {
                        return Some(err("ERR_DIFF_HUNK_ALREADY_DECIDED", "cannot accept an already-rejected hunk"));
                    }
                    // Accept persists the staged on-disk bytes, which are already the accepted state.
                    let mut accepted = record.clone();
                    file_state.accepted.insert(decision.hunk_index);
                    accepted.summary.label = encode_file_hunk_decisions(&accepted.summary.label, &decisions);
                    if storage.update_staged_diff_batch(&accepted).await.is_err() { return Some(err("ERR_STORAGE", "failed to persist accepted hunk decision")); }
                }
                ServerResponse::DiffHunkDecisionApplied { persisted: true }
            }
            ClientRequest::GetSessionPlan { session_id } => {
                if sessions.get_actor(session_id).is_err() {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                }
                let plan = self.current_plan(session_id);
                let mut steps = self.session_todos(session_id);
                if steps.is_empty()
                    && let Some(p) = &plan
                {
                    steps = p.steps.clone();
                }
                ServerResponse::SessionPlanReport { plan, steps }
            }
            ClientRequest::ApprovePlan {
                command_id,
                session_id,
                plan_id,
                target_mode,
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(err(
                        nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
                        "'approve_plan' requires a verified human surface (CLI / Desktop)",
                    ));
                }
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                let Some(storage) = self.storage.clone() else {
                    return Some(err(
                        "ERR_STORAGE_UNAVAILABLE",
                        "plans require SQLite storage",
                    ));
                };
                let _decision = self.kernel.v3.plan_decisions.lock().await;
                let Some(mut plan) = self.load_doc::<PlanDraftRecord>(
                    SessionDocKind::Plan,
                    session_id,
                    plan_id.as_str(),
                ) else {
                    return Some(err(
                        "ERR_PLAN_NOT_FOUND",
                        format!("plan not found: {plan_id}"),
                    ));
                };
                if !matches!(
                    plan.status,
                    PlanStatus::AwaitingApproval | PlanStatus::Draft
                ) {
                    return Some(err(
                        "ERR_PLAN_NOT_PENDING",
                        format!("plan {plan_id} is {:?}, not awaiting approval", plan.status),
                    ));
                }
                let cfg_view = self
                    .vault
                    .redacted_config_view()
                    .unwrap_or(serde_json::Value::Null);
                let current_mode = self.session_permission_mode(session_id, &cfg_view);
                let requested_mode = target_mode
                    .filter(|m| *m != PermissionMode::Plan)
                    .unwrap_or(plan.target_execution_mode);
                let (mode, escalation_notice) = if requested_mode == PermissionMode::FullAccess
                    && current_mode != PermissionMode::FullAccess
                {
                    (
                        PermissionMode::AutoEdit,
                        Some(
                            "FullAccess escalation via ApprovePlan was guarded and downgraded to AutoEdit; switch explicitly to FullAccess with confirmation if needed."
                                .to_string(),
                        ),
                    )
                } else {
                    (requested_mode, None)
                };
                plan.status = PlanStatus::Approved;
                plan.target_execution_mode = mode;
                plan.updated_at_ms = now_epoch_ms();
                self.store_plan(&plan).await;
                if self.session_todos(session_id).is_empty() && !plan.steps.is_empty() {
                    self.save_doc(SessionDocKind::Todos, session_id, TODOS_KEY, &plan.steps)
                        .await;
                }
                let _ = actor
                    .commit_event(
                        SemanticEventPayload::PlanDecisionRecorded {
                            plan_id: plan_id.clone(),
                            status: PlanStatus::Approved,
                            feedback: escalation_notice.clone(),
                        },
                        None,
                    )
                    .await;
                let mut meta = storage
                    .get_session_meta(session_id)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| self.default_session_meta(session_id));
                meta.permission_mode = mode;
                if let Err(e) = storage.upsert_session_meta(&meta, now_epoch_ms()).await {
                    return Some(err("ERR_STORAGE", e.to_string()));
                }
                self.kernel
                    .v3
                    .permission_modes
                    .lock()
                    .insert(session_id.clone(), mode);
                match actor
                    .commit_event(
                        SemanticEventPayload::PermissionModeChanged {
                            mode,
                            changed_by: if escalation_notice.is_some() {
                                format!("{client_label} (plan approved; FullAccess guarded -> AutoEdit)")
                            } else {
                                format!("{client_label} (plan approved)")
                            },
                        },
                        None,
                    )
                    .await
                {
                    Ok(_) => {
                        let prompt = format!("Execute the approved plan {} ({}). Follow the approved steps and verify the result.\n{}",
                            plan.title, plan.plan_id, plan.markdown);
                        let (_, rev) = self.enqueue_prompt(sessions, &actor, session_id, prompt, Vec::new(), None).await;
                        ServerResponse::CommandApplied { command_id: command_id.clone(), new_state_rev: rev }
                    }
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::RejectPlan {
                command_id,
                session_id,
                plan_id,
                feedback,
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(err(
                        nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
                        "'reject_plan' requires a verified human surface (CLI / Desktop)",
                    ));
                }
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                let _decision = self.kernel.v3.plan_decisions.lock().await;
                let Some(mut plan) = self.load_doc::<PlanDraftRecord>(
                    SessionDocKind::Plan,
                    session_id,
                    plan_id.as_str(),
                ) else {
                    return Some(err(
                        "ERR_PLAN_NOT_FOUND",
                        format!("plan not found: {plan_id}"),
                    ));
                };
                plan.status = PlanStatus::Rejected;
                plan.updated_at_ms = now_epoch_ms();
                self.store_plan(&plan).await;
                match actor
                    .commit_event(
                        SemanticEventPayload::PlanDecisionRecorded {
                            plan_id: plan_id.clone(),
                            status: PlanStatus::Rejected,
                            feedback: Some(feedback.clone()).filter(|f| !f.trim().is_empty()),
                        },
                        None,
                    )
                    .await
                {
                    Ok(ev) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: ev.state_rev,
                    },
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::SetSessionGoal {
                session_id,
                objective,
                verification_command,
                max_iterations,
                ..
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(err(
                        nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
                        "'set_session_goal' runs verification commands and requires a verified human surface",
                    ));
                }
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                if objective.trim().is_empty() {
                    return Some(err("ERR_INVALID_GOAL", "objective must not be empty"));
                }
                let goal = GoalSpec {
                    goal_id: GoalId::new(),
                    session_id: session_id.clone(),
                    objective: objective.trim().to_string(),
                    verification_command: verification_command
                        .clone()
                        .filter(|c| !c.trim().is_empty()),
                    max_iterations: if *max_iterations == 0 {
                        DEFAULT_GOAL_ITERATIONS
                    } else {
                        (*max_iterations).min(MAX_GOAL_ITERATIONS)
                    },
                    current_iteration: 0,
                    active: true,
                    achieved: false,
                    last_evidence: None,
                };
                if !self.save_goal(&goal).await {
                    return Some(err("ERR_STORAGE", "failed to persist goal"));
                }
                let _ = actor
                    .commit_event(
                        SemanticEventPayload::GoalProgressUpdated { goal: goal.clone() },
                        None,
                    )
                    .await;
                ServerResponse::GoalStatusReport { goal: Some(goal) }
            }
            ClientRequest::StopSessionGoal { session_id, .. } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                let goal = match self.session_goal(session_id) {
                    Some(mut g) => {
                        if g.active {
                            g.active = false;
                            g.last_evidence = Some(format!("stopped by {client_label}"));
                            self.save_goal(&g).await;
                            let _ = actor
                                .commit_event(
                                    SemanticEventPayload::GoalProgressUpdated { goal: g.clone() },
                                    None,
                                )
                                .await;
                        }
                        Some(g)
                    }
                    None => None,
                };
                ServerResponse::GoalStatusReport { goal }
            }
            ClientRequest::UndoLastTurn {
                session_id,
                target_ledger_seq,
                scope,
                ..
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(err(
                        nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
                        "'undo_last_turn' requires a verified human surface (CLI / Desktop)",
                    ));
                }
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                let Some(storage) = self.storage.clone() else {
                    return Some(err(
                        "ERR_STORAGE_UNAVAILABLE",
                        "undo requires SQLite storage",
                    ));
                };
                if self.has_active_turn(session_id) {
                    return Some(err(
                        "ERR_TURN_ACTIVE",
                        "cannot undo while a turn is running; cancel it first",
                    ));
                }
                let (target, batches) = self.undo_candidates(session_id, *target_ledger_seq);
                let data_dir = self.vault.vault_path().parent().unwrap_or(Path::new(".")).to_path_buf();
                let has_shadow = super::turn::shadow_manifest_exists(session_id, &data_dir);
                if batches.is_empty() && !has_shadow && *scope == RewindScope::CodeOnly {
                    return Some(err("ERR_NOTHING_TO_UNDO", "no staged file edits to undo"));
                }
                let mut restored: Vec<String> = Vec::new();
                if *scope != RewindScope::ConversationOnly {
                    // Newest first: each batch's pre-image is the previous batch's post-image.
                    for batch_id in batches.iter().rev() {
                        match self
                            .rollback_diff_batch(sessions, &storage, session_id, batch_id)
                            .await
                        {
                            ServerResponse::DiffBatchRolledBack { restored_files, .. } => {
                                for f in restored_files {
                                    if !restored.contains(&f) {
                                        restored.push(f);
                                    }
                                }
                            }
                            other => return Some(other),
                        }
                    }
                    // Shell commands can mutate tracked files without creating staged diff batches.
                    // Restore the last turn's shadow-Git manifest; this only writes tracked paths
                    // and intentionally never enumerates or deletes untracked files.
                    if let Ok(summary) = actor.summary().await {
                        let root = self
                            .memory
                            .as_ref()
                            .map(|m| crate::ecosystem::resolve_session_workspace_root(&summary, m))
                            .unwrap_or_else(crate::ecosystem::safe_default_workspace_root);
                        if let Ok(files) = super::turn::restore_shadow_manifest(
                            session_id,
                            &root,
                            &data_dir,
                            self.storage.as_ref(),
                        ) {
                            for f in files {
                                if !restored.contains(&f) {
                                    restored.push(f);
                                }
                            }
                        }
                    }
                }
                let _ = actor
                    .commit_event(
                        SemanticEventPayload::TurnRewound {
                            target_ledger_seq: target,
                            scope: *scope,
                            restored_files: restored.clone(),
                        },
                        None,
                    )
                    .await;
                ServerResponse::TurnRewoundReport {
                    target_ledger_seq: target,
                    scope: *scope,
                    restored_files: restored,
                }
            }
            _ => return None,
        };
        Some(resp)
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct FileHunkDecisions {
    #[serde(default)]
    rejected: std::collections::BTreeSet<u32>,
    #[serde(default)]
    accepted: std::collections::BTreeSet<u32>,
}

const HUNKS_TAG: &str = "|nexus-hunks:";

fn parse_file_hunk_decisions(label: &str) -> std::collections::BTreeMap<String, FileHunkDecisions> {
    label
        .split_once(HUNKS_TAG)
        .and_then(|(_, raw)| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

fn encode_file_hunk_decisions(
    label: &str,
    decisions: &std::collections::BTreeMap<String, FileHunkDecisions>,
) -> String {
    let base = label
        .split(HUNKS_TAG)
        .next()
        .unwrap_or(label)
        .split("|nexus-rejected:")
        .next()
        .unwrap_or(label)
        .split("|nexus-accepted:")
        .next()
        .unwrap_or(label);
    let encoded = serde_json::to_string(decisions).unwrap_or_else(|_| "{}".into());
    format!("{base}{HUNKS_TAG}{encoded}")
}

fn all_batch_files_reverted(
    batch: &nexus_storage::StagedDiffBatchRecord,
    decisions: &std::collections::BTreeMap<String, FileHunkDecisions>,
) -> bool {
    batch.snapshots.iter().all(|snap| {
        if snap.before_bytes.is_none() {
            return snap.after_sha256.is_none();
        }
        let hunk_count = batch
            .summary
            .files
            .iter()
            .find(|f| f.path == snap.path)
            .map(|f| f.unified_diff.lines().filter(|l| l.starts_with("@@")).count())
            .unwrap_or(0)
            .max(1);
        decisions
            .get(&snap.path)
            .is_some_and(|d| d.rejected.len() >= hunk_count)
    })
}

fn unified_range(raw: &str) -> Option<(usize, usize)> {
    let (start, count) = raw.split_once(',').map_or((raw, "1"), |(a,b)| (a,b));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn reject_unified_hunk(before: &[u8], current: &[u8], diff: &str, index: usize, headers: &[&str], rejected: &std::collections::BTreeSet<u32>) -> Result<Vec<u8>, String> {
    let header = *headers.get(index).ok_or("hunk index is out of range")?;
    let fields: Vec<&str> = header.trim_matches('@').split_whitespace().collect();
    let old = fields.iter().find_map(|v| v.strip_prefix('-')).and_then(unified_range).ok_or("invalid old hunk range")?;
    let new = fields.iter().find_map(|v| v.strip_prefix('+')).and_then(unified_range).ok_or("invalid new hunk range")?;
    let delta: isize = rejected.iter().filter(|h| (**h as usize) < index).filter_map(|h| {
        let hdr = headers.get(*h as usize)?;
        let parts: Vec<&str> = hdr.trim_matches('@').split_whitespace().collect();
        let a = parts.iter().find_map(|v| v.strip_prefix('-')).and_then(unified_range)?;
        let b = parts.iter().find_map(|v| v.strip_prefix('+')).and_then(unified_range)?;
        Some(a.1 as isize - b.1 as isize)
    }).sum();
    let before_lines: Vec<&[u8]> = before.split_inclusive(|b| *b == b'\n').collect();
    let current_lines: Vec<&[u8]> = current.split_inclusive(|b| *b == b'\n').collect();
    let old_start = if old.1 == 0 { old.0 } else { old.0.saturating_sub(1) };
    let base_new = if new.1 == 0 { new.0 } else { new.0.saturating_sub(1) };
    let new_start = if delta < 0 { base_new.saturating_sub(delta.unsigned_abs()) } else { base_new.saturating_add(delta as usize) };
    let old_end = old_start.checked_add(old.1).ok_or("old hunk range overflow")?;
    let new_end = new_start.checked_add(new.1).ok_or("new hunk range overflow")?;
    if old_end > before_lines.len() || new_end > current_lines.len() { return Err("hunk range exceeds file length".into()); }
    let mut out = Vec::new();
    for line in &current_lines[..new_start] { out.extend_from_slice(line); }
    for line in &before_lines[old_start..old_end] { out.extend_from_slice(line); }
    for line in &current_lines[new_end..] { out.extend_from_slice(line); }
    let _ = diff;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todo_parser_accepts_aliases_and_rejects_silent_drops() {
        let parsed = parse_todo_steps(&json!({
            "steps": [
                {"id": "1", "title": "Write red tests", "status": "completed"},
                {"id": 2, "content": "Implement", "status": "in-progress"},
                "plain string step",
                {"task": "Alias task", "done": true}
            ]
        })).unwrap();
        assert_eq!(parsed.steps.len(), 4);
        assert_eq!(parsed.steps[0].status, TodoStepStatus::Completed);
        assert_eq!(parsed.steps[1].id, "2");
        assert_eq!(parsed.steps[1].status, TodoStepStatus::InProgress);
        assert_eq!(parsed.steps[2].title, "plain string step");
        assert_eq!(parsed.steps[3].status, TodoStepStatus::Completed);
        assert!(parse_todo_steps(&json!({"steps":[{"status":"pending"}]})).is_err());
    }

    #[test]
    fn structured_output_validation() {
        let schema = json!({
            "type": "object",
            "properties": {
                "verdict": { "type": "string", "enum": ["pass", "fail"] },
                "score": { "type": "integer" },
                "tags": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["verdict", "score"]
        });
        assert!(validate_structured_output("not valid json", &schema).is_err());
        let ok = validate_structured_output(
            "```json\n{\"verdict\":\"pass\",\"score\":98}\n```",
            &schema,
        )
        .unwrap();
        assert_eq!(ok["score"], 98);
        let errs =
            validate_structured_output(r#"{"verdict":"maybe","score":1.5,"tags":[1]}"#, &schema)
                .unwrap_err();
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(
            validate_structured_output(r#"Here: {"verdict":"fail","score":3} done"#, &schema)
                .is_ok()
        );
        let missing = validate_structured_output(r#"{"verdict":"pass"}"#, &schema).unwrap_err();
        assert!(missing[0].contains("score"));
    }

    #[test]
    fn kernel_tool_merge_is_deduplicated() {
        let mut tools = v3_kernel_tool_specs();
        merge_v3_kernel_tools(&mut tools);
        assert_eq!(tools.len(), 2);
        assert!(is_v3_kernel_tool("todo_write"));
        assert!(is_v3_kernel_tool("mcp__nexus-kernel__propose_plan"));
        assert!(!is_v3_kernel_tool("fs_read"));
    }

    #[tokio::test]
    async fn verification_command_reports_exit_status() {
        let dir = std::env::temp_dir();
        let (ok, code, _) = run_verification_command("true", &dir).await;
        assert!(ok);
        assert_eq!(code, Some(0));
        let (ok, code, out) = run_verification_command("echo boom >&2; exit 3", &dir).await;
        assert!(!ok);
        assert_eq!(code, Some(3));
        assert!(out.contains("boom"));
    }

    #[tokio::test]
    async fn goal_loop_iterates_with_fs_edit_cas_and_undo_restores_exact_bytes() {
        use crate::{DaemonConfig, NexusDaemon};
        use async_trait::async_trait;
        use futures_util::stream;
        use nexus_providers::{
            CanonicalRequest, CanonicalStreamChunk, FinishReason, ModelProvider, ProviderError,
            ProviderLocality, ProviderStream, ProviderTrack,
        };
        use nexus_types::{CommandId, ModelRole, ProjectId};
        use nexus_vault::InMemoryKeyProvider;
        use parking_lot::Mutex;
        use std::collections::VecDeque;
        use std::sync::Arc;
        use tempfile::TempDir;

        enum Step {
            Tool(String, Value),
            Text(String),
        }
        struct ScriptProvider(Mutex<VecDeque<Step>>);
        #[async_trait]
        impl ModelProvider for ScriptProvider {
            fn id(&self) -> &str {
                "auto/deepseek-v4-pro"
            }
            fn model_id(&self) -> &str {
                "auto/deepseek-v4-pro"
            }
            fn model_family(&self) -> &str {
                "deepseek"
            }
            fn track(&self) -> ProviderTrack {
                ProviderTrack::TrackADirectHttp
            }
            fn locality(&self) -> ProviderLocality {
                ProviderLocality::RemoteCloud
            }
            async fn stream_completion(
                &self,
                _req: CanonicalRequest,
            ) -> Result<ProviderStream, ProviderError> {
                let step = self
                    .0
                    .lock()
                    .pop_front()
                    .unwrap_or_else(|| Step::Text("done".into()));
                match step {
                    Step::Text(t) => Ok(Box::pin(stream::iter(vec![
                        Ok(CanonicalStreamChunk::TextDelta { index: 0, text: t }),
                        Ok(CanonicalStreamChunk::Finish {
                            reason: FinishReason::Stop,
                        }),
                    ]))),
                    Step::Tool(name, args) => {
                        let cid = format!("call_{}", ulid::Ulid::new());
                        Ok(Box::pin(stream::iter(vec![
                            Ok(CanonicalStreamChunk::ToolCallStart {
                                index: 0,
                                call_id: cid.clone(),
                                name,
                            }),
                            Ok(CanonicalStreamChunk::ToolCallArgumentsDelta {
                                index: 0,
                                call_id: Some(cid),
                                arguments_delta: args.to_string(),
                            }),
                            Ok(CanonicalStreamChunk::Finish {
                                reason: FinishReason::ToolCalls,
                            }),
                        ])))
                    }
                }
            }
            async fn health_probe(&self) -> Result<(), ProviderError> {
                Ok(())
            }
        }

        let sock = TempDir::new_in("/tmp").unwrap();
        let data = TempDir::new().unwrap();
        let ws = TempDir::new().unwrap();
        let target = ws.path().join("goal_target.txt");
        let v0 = b"INITIAL_V0\n";
        let v1 = b"ATTEMPT_1\n";
        std::fs::write(&target, v0).unwrap();
        let h0 = blake3::hash(v0).to_hex().to_string();
        let h1 = blake3::hash(v1).to_hex().to_string();

        let daemon = NexusDaemon::boot(
            DaemonConfig::new(data.path(), sock.path()),
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        daemon.ecosystem().set_env_secret_fallback(false);

        let provider: Arc<dyn ModelProvider> =
            Arc::new(ScriptProvider(Mutex::new(VecDeque::from(vec![
                Step::Tool(
                    "fs_edit_cas".into(),
                    json!({
                        "mutations": [{
                            "kind": "replace_full",
                            "path": "goal_target.txt",
                            "expected_blake3": h0,
                            "content": "ATTEMPT_1\n"
                        }]
                    }),
                ),
                Step::Text("First attempt written.".into()),
                Step::Tool(
                    "fs_edit_cas".into(),
                    json!({
                        "mutations": [{
                            "kind": "replace_full",
                            "path": "goal_target.txt",
                            "expected_blake3": h1,
                            "content": "GOAL_ACHIEVED\n"
                        }]
                    }),
                ),
                Step::Text("Goal achieved!".into()),
            ]))));
        daemon
            .ecosystem()
            .install_manual_role_pools(vec![(ModelRole::SessionPrimary, vec![provider])]);

        let proj_id = match daemon
            .ecosystem()
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "unit",
                None,
                &ClientRequest::RegisterProject {
                    command_id: CommandId::new(),
                    name: "goal-ws".into(),
                    root_path: ws.path().to_string_lossy().into_owned(),
                },
            )
            .await
            .unwrap()
        {
            ServerResponse::ProjectRegistered { project } => project.project_id,
            other => panic!("RegisterProject failed: {other:?}"),
        };

        let summary = match daemon
            .sessions()
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                std::process::id(),
                "unit",
                ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: ProjectId(proj_id.0),
                    title: "Goal+Undo".into(),
                    workspace_root: None,
                    permission_mode: None,
                },
            )
            .await
        {
            ServerResponse::SessionCreated { summary } => summary,
            other => panic!("CreateSession failed: {other:?}"),
        };
        let sid = summary.session_id.clone();

        let _ = daemon
            .ecosystem()
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "unit",
                None,
                &ClientRequest::SetSessionPermissionMode {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    mode: PermissionMode::AutoEdit,
                },
            )
            .await;

        let verify_cmd = format!("grep -q GOAL_ACHIEVED '{}'", target.display());
        let g = daemon
            .ecosystem()
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "unit",
                None,
                &ClientRequest::SetSessionGoal {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    objective: "Write GOAL_ACHIEVED".into(),
                    verification_command: Some(verify_cmd),
                    max_iterations: 4,
                },
            )
            .await
            .unwrap();
        assert!(matches!(g, ServerResponse::GoalStatusReport { .. }));

        let mut rx = daemon.sessions().subscribe_all_semantic_events();
        let rev = daemon
            .sessions()
            .get_actor(&sid)
            .unwrap()
            .summary()
            .await
            .unwrap()
            .state_rev;
        let _ = daemon
            .sessions()
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                std::process::id(),
                "unit",
                ClientRequest::SubmitPrompt {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    expected_state_rev: rev,
                    prompt: "Achieve goal".into(),
                },
            )
            .await;
        daemon.ecosystem().spawn_turn_execution(
            daemon.sessions().clone(),
            daemon.memory().clone(),
            sid.clone(),
            "Achieve goal".into(),
        );

        let mut achieved = false;
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Ok(ev) = rx.recv().await {
                if ev.session_id != sid {
                    continue;
                }
                if let SemanticEventPayload::GoalProgressUpdated { goal } = &ev.payload
                    && goal.achieved
                {
                    achieved = true;
                }
                if matches!(ev.payload, SemanticEventPayload::TurnCompleted { .. }) {
                    break;
                }
            }
        })
        .await
        .expect("goal turn timed out");
        assert!(achieved, "goal must succeed on iteration 2");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "GOAL_ACHIEVED\n");

        let undo = daemon
            .ecosystem()
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "unit",
                None,
                &ClientRequest::UndoLastTurn {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    target_ledger_seq: None,
                    scope: RewindScope::CodeAndConversation,
                },
            )
            .await
            .unwrap();
        match undo {
            ServerResponse::TurnRewoundReport { restored_files, .. } => {
                assert!(!restored_files.is_empty());
            }
            other => panic!("expected TurnRewoundReport, got {other:?}"),
        }
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "INITIAL_V0\n");
    }
}

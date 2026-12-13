//! Clean-Room SubAgent executor on the persistent `RoleModelRouter`.
//!
//! `CleanRoomSubAgentScheduler` enforces depth = 1, `ContextSlice` budgets, disjoint
//! `write_paths` leases, timeouts and output schema validation; this module supplies the real
//! executor: a bounded tool loop on the role's model pool with a zero-inheritance prompt, where
//! read-only SubAgents get read tools only and implementers may edit strictly inside their
//! `write_paths` (still through the parent session's permission gate).

use crate::ecosystem::NexusEcosystemHub;
use crate::kernel::bounded_preview;
use crate::kernel::tools::{
    SubAgentBoundary, TOOL_DISPATCH_SUBAGENT, ToolExecCtx, tier0_kernel_tool_specs,
};
use nexus_graph::GraphError;
use nexus_protocol::{SemanticEventPayload, ServerResponse};
use nexus_providers::{
    CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole, CanonicalToolSpec,
    ProviderError, StreamAccumulator,
};
use nexus_session::SessionManager;
use nexus_tools::{FsReadEngine, FsReadRequest, FsReadResponse};
use nexus_types::{
    ContextSlice, FileSpanRef, ModelRole, SubAgentRequest, SubAgentResult, SubAgentRunId,
};
use serde_json::{Value, json};
use std::future::Future;
use std::time::{Duration, Instant};

const SUBAGENT_MAX_STEPS: usize = 24;
const SUBAGENT_HARD_MAX_STEPS: usize = 40;
const READ_TOOLS: [&str; 8] = [
    "fs_read",
    "read",
    "code_intel",
    "glob",
    "grep",
    "process_list",
    "mcp__nexus-web__web_search",
    "mcp__nexus-web__web_fetch",
];
const WRITE_TOOLS: [&str; 4] = ["fs_edit_cas", "edit", "apply_patch", "fs_write"];
const SUBAGENT_STREAM_STALL_TIMEOUT: Duration = Duration::from_secs(90);

async fn next_with_stall_timeout<F, T>(next: F, timeout: Duration) -> Result<T, ProviderError>
where
    F: Future<Output = T>,
{
    tokio::time::timeout(timeout, next).await.map_err(|_| {
        ProviderError::Transport(format!("subagent upstream stream stalled after {}s", timeout.as_secs()))
    })
}

pub(crate) fn parse_model_role(raw: &str) -> Option<ModelRole> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "subagent_explore" | "explore" => Some(ModelRole::SubagentExplore),
        "subagent_implement" | "implement" => Some(ModelRole::SubagentImplement),
        "subagent_review" | "review" => Some(ModelRole::SubagentReview),
        "background_utility" | "utility" => Some(ModelRole::BackgroundUtility),
        "session_primary" | "primary" => Some(ModelRole::SessionPrimary),
        _ => None,
    }
}

fn extract_json_payload(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Some(v);
    }
    let inner = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)?;
    serde_json::from_str(inner).ok()
}

impl NexusEcosystemHub {
    /// Resolves the tool allow-list for a request (read-only tools including `glob`/`grep`/`read`/
    /// `code_intel`/`process_list`/`web_*` + controlled `pty_exec` when requested; adds write tools
    /// when `write_paths` is non-empty; retains `dispatch_subagent` while `current_depth < max_depth`).
    pub(crate) fn subagent_tools(
        req: &SubAgentRequest,
        current_depth: u8,
        max_depth: u8,
    ) -> Vec<String> {
        let can_recurse = current_depth < max_depth;
        let mut base: Vec<String> = if req.allowed_tools.is_empty() {
            let mut defaults: Vec<String> = READ_TOOLS.iter().map(|s| s.to_string()).collect();
            if can_recurse {
                defaults.push(TOOL_DISPATCH_SUBAGENT.into());
            }
            defaults
        } else {
            req.allowed_tools
                .iter()
                .filter(|t| {
                    let s = t.as_str();
                    READ_TOOLS.contains(&s)
                        || WRITE_TOOLS.contains(&s)
                        || s == "pty_exec"
                        || (can_recurse && s == TOOL_DISPATCH_SUBAGENT)
                })
                .cloned()
                .collect()
        };
        if req.write_paths.is_empty() {
            base.retain(|t| !WRITE_TOOLS.contains(&t.as_str()));
        } else if req.allowed_tools.is_empty() {
            for wt in WRITE_TOOLS {
                base.push(wt.to_string());
            }
        }
        if !can_recurse {
            base.retain(|t| t != TOOL_DISPATCH_SUBAGENT);
        }
        base
    }

    /// Runs one SubAgent through `CleanRoomSubAgentScheduler`, emitting `SubAgentSpawned` /
    /// `SubAgentCompleted` on the parent session ledger.
    pub(crate) async fn run_subagent(
        &self,
        sessions: &SessionManager,
        req: SubAgentRequest,
        caller_depth: u8,
    ) -> Result<SubAgentResult, GraphError> {
        let Some(storage) = self.storage.clone() else {
            return Err(GraphError::JoinFailure(
                "SubAgent scheduler requires durable storage".into(),
            ));
        };
        let governance = self.load_subagent_governance();
        let max_depth = governance
            .max_depth
            .clamp(1, nexus_graph::MAX_DYNAMIC_SUBAGENT_DEPTH);
        let parent_actor = sessions.get_actor(&req.parent_session_id).ok();
        let run_id = req.run_id.clone();
        let parent_id = req.parent_session_id.clone();
        let started = Instant::now();
        self.kernel
            .active_subagents
            .lock()
            .entry(parent_id.clone())
            .or_default()
            .push(run_id.clone());
        if let Some(actor) = &parent_actor {
            let _ = actor
                .commit_event(
                    SemanticEventPayload::SubAgentSpawned {
                        run_id: run_id.clone(),
                        role: req.role,
                        objective: bounded_preview(&req.context_slice.objective, 400),
                    },
                    None,
                )
                .await;
        }

        // Tracked + cooperatively cancellable (`ListSubAgents` / `MessageSubAgent` / `KillSubAgent`).
        let cancel = self.register_subagent_run(&req);
        let current_depth = self
            .kernel
            .v3
            .subagent_runs
            .lock()
            .get(&run_id)
            .map(|e| e.depth)
            .unwrap_or_else(|| caller_depth.saturating_add(1));
        let effective_caller_depth = current_depth.saturating_sub(1);
        let dispatch = self.kernel.subagents.dispatch_with_max_depth(
            effective_caller_depth,
            max_depth,
            req,
            &storage,
            |r| self.subagent_executor(sessions, r, current_depth, max_depth),
        );
        let res = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(GraphError::JoinFailure(
                "SubAgent cancelled by KillSubAgent".into(),
            )),
            r = dispatch => r,
        };
        match &res {
            Ok(r) => {
                let full_text = r
                    .structured_output
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| r.structured_output.to_string());
                self.finish_subagent_run_with_metrics(
                    &run_id,
                    if r.succeeded { "completed" } else { "failed" },
                    Some(full_text.clone()),
                    r.input_tokens,
                    r.output_tokens,
                    Some(full_text),
                );
            }
            Err(e) if cancel.is_cancelled() => {
                let (acc_in, acc_out) = self.subagent_run_tokens(&run_id);
                self.finish_subagent_run_with_metrics(
                    &run_id,
                    "cancelled",
                    Some(e.to_string()),
                    acc_in,
                    acc_out,
                    Some(e.to_string()),
                );
            }
            Err(e) => {
                let (acc_in, acc_out) = self.subagent_run_tokens(&run_id);
                self.finish_subagent_run_with_metrics(
                    &run_id,
                    "failed",
                    Some(e.to_string()),
                    acc_in,
                    acc_out,
                    Some(e.to_string()),
                );
            }
        }
        {
            let mut guard = self.kernel.active_subagents.lock();
            if let Some(runs) = guard.get_mut(&parent_id) {
                runs.retain(|r| r != &run_id);
                if runs.is_empty() {
                    guard.remove(&parent_id);
                }
            }
        }

        if let Some(actor) = &parent_actor
            && self.try_mark_subagent_completed_emitted(&run_id)
        {
            let (succeeded, summary) = match &res {
                Ok(r) => (
                    r.succeeded,
                    bounded_preview(
                        &r.structured_output
                            .get("summary")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| r.structured_output.to_string()),
                        600,
                    ),
                ),
                Err(e) => (false, e.to_string()),
            };
            let duration_ms = res
                .as_ref()
                .map(|r| r.duration_ms)
                .unwrap_or_else(|_| started.elapsed().as_millis() as u64);
            let _ = actor
                .commit_event(
                    SemanticEventPayload::SubAgentCompleted {
                        run_id,
                        succeeded,
                        summary,
                        duration_ms,
                    },
                    None,
                )
                .await;
        }
        res
    }

    async fn subagent_executor(
        &self,
        sessions: &SessionManager,
        req: SubAgentRequest,
        current_depth: u8,
        max_depth: u8,
    ) -> Result<SubAgentResult, GraphError> {
        let started = Instant::now();
        let run_opts = self
            .kernel
            .v3
            .subagent_options
            .lock()
            .get(&req.run_id)
            .cloned()
            .unwrap_or_default();
        let max_steps = run_opts
            .max_steps
            .unwrap_or(SUBAGENT_MAX_STEPS)
            .clamp(1, SUBAGENT_HARD_MAX_STEPS);
        let child_session_id = nexus_types::SessionId(format!("sub_{}", req.run_id));
        let actor = sessions
            .get_actor(&req.parent_session_id)
            .map_err(|e| GraphError::JoinFailure(e.to_string()))?;
        let summary = actor
            .summary()
            .await
            .map_err(|e| GraphError::JoinFailure(e.to_string()))?;
        let cfg_view = self
            .vault
            .redacted_config_view()
            .unwrap_or_else(|_| json!({}));
        let workspace_root = match self.memory.as_ref() {
            Some(mem) => crate::ecosystem::resolve_session_workspace_root(&summary, mem),
            None => crate::ecosystem::safe_default_workspace_root(),
        };
        let _ = self.refresh_router_pools(&cfg_view);

        let allowed = Self::subagent_tools(&req, current_depth, max_depth);
        let mut tool_specs: Vec<CanonicalToolSpec> = self
            .active_tools_for_session(&req.parent_session_id)
            .into_iter()
            .filter(|spec| {
                let bare = spec.name.rsplit("__").next().unwrap_or(&spec.name);
                allowed.iter().any(|a| a == bare || a == &spec.name)
            })
            .collect();
        if allowed.iter().any(|a| a == TOOL_DISPATCH_SUBAGENT)
            && !tool_specs.iter().any(|t| t.name == TOOL_DISPATCH_SUBAGENT)
            && let Some(spec) = tier0_kernel_tool_specs()
                .into_iter()
                .find(|s| s.name == TOOL_DISPATCH_SUBAGENT)
        {
            tool_specs.push(spec);
        }

        let mut system = format!(
            "You are a Nexus Clean-Room SubAgent (role: {:?}). You have NO access to any parent conversation; rely only on the objective, facts and file excerpts provided.\nWorkspace root: {}\nTools: {}.",
            req.role,
            workspace_root.display(),
            if allowed.is_empty() {
                "none".to_string()
            } else {
                allowed.join(", ")
            }
        );
        if req.write_paths.is_empty() {
            system.push_str("\nYou are strictly READ-ONLY.");
        } else {
            system.push_str(&format!(
                "\nYou may edit files ONLY inside these disjoint write_paths: {}.",
                req.write_paths.join(", ")
            ));
        }
        if let Some(schema) = &req.output_schema {
            system.push_str(&format!(
                "\nYour FINAL message must be a single JSON value matching this JSON Schema (no prose): {schema}"
            ));
        } else {
            system.push_str("\nFinish with a concise, factual summary of your findings.");
        }

        let mut messages = vec![
            CanonicalMessageIR::system_text(system),
            CanonicalMessageIR::user_text(render_context_slice(
                &req.context_slice,
                &workspace_root,
            )),
        ];

        let ctx = ToolExecCtx {
            sessions: sessions.clone(),
            actor: actor.clone(),
            summary: summary.clone(),
            workspace_root: workspace_root.clone(),
            cfg_view: cfg_view.clone(),
            superstep: 0,
            subagent_boundary: Some(SubAgentBoundary {
                run_id: req.run_id.clone(),
                depth: current_depth,
                write_paths: req.write_paths.clone(),
                allowed_tools: allowed.clone(),
            }),
        };

        let router = self.router();
        let preferred_provider_id: Option<String> = run_opts.model.as_deref().map(|model_id| {
            // Register a live Magpie provider for this model when using vault/Magpie pools;
            // otherwise resolve against already-configured/registered providers in the router.
            if let Some(pid) = self.register_session_magpie_provider(&cfg_view, model_id) {
                return pid;
            }
            let magpie_id = nexus_providers::magpie_provider_id(model_id);
            router
                .configured_models()
                .into_iter()
                .find(|(pid, mid, _)| pid == model_id || mid == model_id || pid == &magpie_id)
                .map(|(pid, _, _)| pid)
                .unwrap_or_else(|| model_id.to_string())
        });
        let mut input_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut final_text = String::new();
        let mut succeeded = false;

        for step in 0..max_steps {
            for follow_up in self.drain_subagent_inbox(&req.run_id) {
                messages.push(CanonicalMessageIR::user_text(format!(
                    "[Follow-up instruction from the parent session]\n{follow_up}"
                )));
            }
            let creq = CanonicalRequest {
                session_id: Some(child_session_id.clone()),
                project_id: Some(summary.project_id.clone()),
                role: req.role,
                messages: messages.clone(),
                tools: tool_specs.clone(),
                max_output_tokens: Some(req.token_budget.max(256)),
                temperature: None,
                reasoning_effort: run_opts.reasoning_effort.clone(),
                service_tier: run_opts.service_tier.clone(),
                verbosity: run_opts.verbosity.clone(),
                thinking_budget_tokens: run_opts.thinking_budget_tokens,
                offline_local_only: cfg_view
                    .pointer("/security/offline_local_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                // Preserve heterogeneous review when no explicit model override was requested;
                // when `run_opts.model` is explicitly requested, prevent heterogeneous demotion
                // so `preferred_provider_id` remains index 0 even on `SubagentReview`.
                primary_model_family: preferred_provider_id
                    .as_ref()
                    .map(|_| "__explicit_subagent_override__".to_string()),
            };
            let mut routed = router
                .route_stream_with_preferred_provider(creq, preferred_provider_id.as_deref())
                .await
                .map_err(|e| GraphError::JoinFailure(format!("SubAgent routing failed: {e}")))?;
            let mut acc = StreamAccumulator::new();
            while let Some(chunk) = next_with_stall_timeout(routed.next_chunk(), SUBAGENT_STREAM_STALL_TIMEOUT)
                .await
                .map_err(|e| GraphError::JoinFailure(format!("SubAgent stream: {e}")))?
            {
                let chunk =
                    chunk.map_err(|e| GraphError::JoinFailure(format!("SubAgent stream: {e}")))?;
                acc.push(chunk);
            }
            let (assistant, usage, _finish) = acc.finish();
            input_tokens += usage.input_tokens;
            output_tokens += usage.output_tokens;
            self.add_subagent_run_tokens(&req.run_id, usage.input_tokens, usage.output_tokens);
            self.record_provider_usage(
                &req.parent_session_id,
                &routed.model_id,
                &routed.model_family,
                &usage,
            )
            .await;

            let calls: Vec<(String, String, String)> = assistant
                .parts
                .iter()
                .filter_map(|p| match p {
                    CanonicalContentPart::ToolCall {
                        call_id,
                        name,
                        arguments_json,
                    } => Some((call_id.clone(), name.clone(), arguments_json.clone())),
                    _ => None,
                })
                .collect();
            if calls.is_empty() || step + 1 == max_steps {
                final_text = assistant.plain_text();
                succeeded = calls.is_empty();
                break;
            }
            messages.push(assistant);
            let mut results = Vec::with_capacity(calls.len());
            for (call_id, name, args) in calls {
                let sub_call_id = format!("{}:{call_id}", req.run_id);
                let (content, is_error) = self
                    .execute_tool_gated(&ctx, &sub_call_id, &name, &args)
                    .await;
                results.push(CanonicalContentPart::ToolResult {
                    call_id,
                    name: Some(name),
                    content,
                    is_error,
                    cache_control: None,
                });
            }
            messages.push(CanonicalMessageIR::new(CanonicalRole::Tool, results));
        }

        let structured_output = if req.output_schema.is_some() {
            extract_json_payload(&final_text).ok_or_else(|| {
                GraphError::OutputSchemaViolation(format!(
                    "SubAgent final message is not valid JSON: {}",
                    bounded_preview(&final_text, 200)
                ))
            })?
        } else {
            json!({ "summary": final_text })
        };

        self.kernel.v3.subagent_options.lock().remove(&req.run_id);

        Ok(SubAgentResult {
            run_id: req.run_id,
            succeeded,
            structured_output,
            artifact_blobs: Vec::new(),
            input_tokens,
            output_tokens,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Tier-0 `dispatch_subagent` tool: synchronous SubAgent run returning its structured output.
    pub(crate) fn execute_dispatch_subagent_tool<'a>(
        &'a self,
        ctx: &'a ToolExecCtx,
        call_id: &'a str,
        args: &'a Value,
    ) -> nexus_graph::BoxFuture<'a, (String, bool)> {
        // Boxed: breaks the async recursion cycle (gated tool -> SubAgent -> gated tool).
        Box::pin(async move {
            let (parent_run_id, caller_depth_hint): (Option<SubAgentRunId>, u8) =
                if let Some(b) = ctx.subagent_boundary.as_ref() {
                    (Some(b.run_id.clone()), b.depth)
                } else {
                    let arg_parent = args
                        .get("parent_run_id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| SubAgentRunId(s.to_string()));
                    (arg_parent, 0)
                };
            let role = match args.get("role") {
                None => ModelRole::SubagentExplore,
                Some(Value::String(raw)) => match parse_model_role(raw) {
                    Some(role) => role,
                    None => return (json!({ "ok": false, "error": format!("dispatch_subagent unknown role '{raw}'; valid roles: explore, implement, review, utility, primary") }).to_string(), true),
                },
                Some(other) => return (json!({ "ok": false, "error": format!("dispatch_subagent `role` must be a string; valid roles: explore, implement, review, utility, primary (got {other})") }).to_string(), true),
            };
            let objective = args
                .get("objective")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if objective.trim().is_empty() {
                return (
                    json!({ "ok": false, "error": "dispatch_subagent requires a non-empty objective" })
                        .to_string(),
                    true,
                );
            }
            let strings = |key: &str| -> Result<Vec<String>, String> {
                match args.get(key) {
                    None => Ok(Vec::new()),
                    Some(Value::Array(items)) => items
                        .iter()
                        .enumerate()
                        .map(|(idx, item)| item.as_str().map(str::to_string).ok_or_else(|| format!("dispatch_subagent `{key}[{idx}]` must be a string (got {item})")))
                        .collect(),
                    Some(other) => Err(format!("dispatch_subagent `{key}` must be an array of strings, not {other}")),
                }
            };
            let facts = match strings("facts") { Ok(v) => v, Err(e) => return (json!({ "ok": false, "error": e }).to_string(), true) };
            let allowed_tools = match strings("allowed_tools") { Ok(v) => v, Err(e) => return (json!({ "ok": false, "error": e }).to_string(), true) };
            let write_paths = match strings("write_paths") { Ok(v) => v, Err(e) => return (json!({ "ok": false, "error": e }).to_string(), true) };
            let file_refs: Vec<FileSpanRef> = args
                .get("file_refs")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|f| {
                            Some(FileSpanRef {
                                path: f.get("path")?.as_str()?.to_string(),
                                start_line: f
                                    .get("start_line")
                                    .and_then(Value::as_u64)
                                    .map(|n| n as u32),
                                end_line: f
                                    .get("end_line")
                                    .and_then(Value::as_u64)
                                    .map(|n| n as u32),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let requested_model = args
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(ref model_id) = requested_model
                && let Err((code, available)) =
                    crate::kernel::model_catalog::preflight_model(self, model_id).await
            {
                return (
                    json!({
                        "ok": false,
                        "code": code,
                        "retryable": true,
                        "error": format!("SubAgent model '{model_id}' is not present in the live catalog"),
                        "hint": "Choose one of `details.available_models` or omit `model` to use the configured role pool.",
                        "details": { "available_models": available },
                    })
                    .to_string(),
                    true,
                );
            }
            let run_opts = crate::kernel::v3_control::SubAgentRunOptions {
                model: requested_model,
                reasoning_effort: args
                    .get("effort")
                    .or_else(|| args.get("reasoning_effort"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                service_tier: args
                    .get("tier")
                    .or_else(|| args.get("service_tier"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                verbosity: args
                    .get("verbosity")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                thinking_budget_tokens: args
                    .get("thinking")
                    .or_else(|| args.get("thinking_budget_tokens"))
                    .and_then(Value::as_u64)
                    .map(|n| n as u32),
                max_steps: args
                    .get("max_steps")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
            };
            let run_mode = args
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("wait")
                .to_ascii_lowercase();
            let request = SubAgentRequest {
                run_id: SubAgentRunId::new(),
                parent_session_id: ctx.summary.session_id.clone(),
                role,
                context_slice: ContextSlice {
                    objective,
                    explicit_facts: facts,
                    file_refs,
                    memory_snippets: Vec::new(),
                    max_input_tokens: nexus_graph::MAX_CONTEXT_SLICE_TOKENS,
                },
                allowed_tools,
                write_paths,
                token_budget: 4_096,
                timeout_ms: args
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(180_000)
                    .clamp(1_000, 900_000),
                output_schema: args.get("output_schema").cloned().filter(|v| v.is_object()),
            };
            let run_id = request.run_id.clone();
            self.kernel
                .v3
                .subagent_options
                .lock()
                .insert(run_id.clone(), run_opts);
            let _ = call_id;
            let reserved_depth = match self.reserve_subagent_tree_slot(&request, parent_run_id) {
                Ok((depth, _token)) => depth,
                Err(rejection) => {
                    self.kernel.v3.subagent_options.lock().remove(&run_id);
                    let (code, message) = match *rejection {
                        ServerResponse::Error { code, message } => (code, message),
                        other => ("ERR_SUBAGENT_GOVERNANCE".into(), format!("{other:?}")),
                    };
                    return (
                        json!({
                            "ok": false,
                            "run_id": run_id,
                            "code": code,
                            "error": message,
                        })
                        .to_string(),
                        true,
                    );
                }
            };
            let caller_depth = reserved_depth
                .saturating_sub(1)
                .max(caller_depth_hint);
            if run_mode == "async" {
                let hub_bg = self.clone();
                let sessions_bg = ctx.sessions.clone();
                tokio::spawn(async move {
                    let _ = hub_bg.run_subagent(&sessions_bg, request, caller_depth).await;
                });
                return (
                    json!({
                        "ok": true,
                        "status": "running",
                        "run_id": run_id,
                        "depth": reserved_depth,
                        "hint": "Use `agent_control` with action='list'|'wait'|'send'|'cancel' to monitor or steer this background SubAgent."
                    })
                    .to_string(),
                    false,
                );
            }
            match self.run_subagent(&ctx.sessions, request, caller_depth).await {
                Ok(r) => (
                    json!({
                        "ok": r.succeeded,
                        "run_id": run_id,
                        "depth": reserved_depth,
                        "output": r.structured_output,
                        "artifact_blobs": r.artifact_blobs,
                        "input_tokens": r.input_tokens,
                        "output_tokens": r.output_tokens,
                        "duration_ms": r.duration_ms,
                    })
                    .to_string(),
                    !r.succeeded,
                ),
                Err(e) => (
                    json!({ "ok": false, "run_id": run_id, "error": e.to_string() }).to_string(),
                    true,
                ),
            }
        })
    }

    /// Unified async SubAgent lifecycle control tool (`capabilities` | `list` | `wait` | `send` | `cancel`).
    pub(crate) async fn execute_agent_control_tool(
        &self,
        parent_session_id: &nexus_types::SessionId,
        args: &Value,
    ) -> (String, bool) {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("list")
            .trim()
            .to_ascii_lowercase();
        match action.as_str() {
            "capabilities" => {
                let catalog = crate::kernel::model_catalog::list(self, false).await;
                let models: Vec<Value> = catalog
                    .items
                    .iter()
                    .take(40)
                    .map(|m| {
                        json!({
                            "model_id": m.model_id,
                            "provider": m.provider,
                            "context_window": m.context_window,
                            "reasoning_efforts": m.reasoning_efforts,
                            "supports_vision": m.supports_vision,
                            "supports_prompt_caching": m.supports_prompt_caching,
                        })
                    })
                    .collect();
                (
                    json!({
                        "ok": true,
                        "source": catalog.source,
                        "default_max_steps": SUBAGENT_MAX_STEPS,
                        "hard_max_steps": SUBAGENT_HARD_MAX_STEPS,
                        "read_tools": READ_TOOLS,
                        "write_tools": WRITE_TOOLS,
                        "models": models,
                    })
                    .to_string(),
                    false,
                )
            }
            "list" => {
                let runs: Vec<Value> = {
                    let guard = self.kernel.v3.subagent_runs.lock();
                    guard
                        .values()
                        .filter(|e| &e.summary.parent_session_id == parent_session_id)
                        .map(|e| {
                            json!({
                                "run_id": e.summary.run_id,
                                "role": e.summary.role,
                                "status": e.summary.status,
                                "depth": e.depth,
                                "objective": e.summary.objective,
                                "input_tokens": e.token_usage_in,
                                "output_tokens": e.token_usage_out,
                                "summary": e.summary.summary,
                            })
                        })
                        .collect()
                };
                (json!({ "ok": true, "agents": runs }).to_string(), false)
            }
            "wait" => {
                let run_id_str = args
                    .get("agent")
                    .or_else(|| args.get("run_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if run_id_str.is_empty() {
                    return (
                        json!({ "ok": false, "code": "INVALID_ARGS", "error": "agent_control wait requires `run_id` (or `agent`)" }).to_string(),
                        true,
                    );
                }
                let run_id = SubAgentRunId(run_id_str.to_string());
                let timeout_ms = args
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(30_000)
                    .clamp(100, 180_000);
                let deadline = Instant::now() + Duration::from_millis(timeout_ms);
                loop {
                    let snap = {
                        let guard = self.kernel.v3.subagent_runs.lock();
                        guard.get(&run_id).map(|e| {
                            (
                                e.summary.status.clone(),
                                e.summary.summary.clone(),
                                e.token_usage_in,
                                e.token_usage_out,
                                e.output_log.clone(),
                            )
                        })
                    };
                    match snap {
                        None => {
                            return (
                                json!({ "ok": false, "code": "AGENT_NOT_FOUND", "error": format!("unknown subagent run_id '{run_id}'") }).to_string(),
                                true,
                            );
                        }
                        Some((status, summary, tin, tout, log)) if status != "running" => {
                            return (
                                json!({
                                    "ok": status == "completed",
                                    "run_id": run_id,
                                    "status": status,
                                    "summary": summary,
                                    "output": log,
                                    "input_tokens": tin,
                                    "output_tokens": tout,
                                })
                                .to_string(),
                                status != "completed",
                            );
                        }
                        Some((status, summary, tin, tout, _)) => {
                            if Instant::now() >= deadline {
                                return (
                                    json!({
                                        "ok": true,
                                        "run_id": run_id,
                                        "status": status,
                                        "still_running": true,
                                        "summary": summary,
                                        "input_tokens": tin,
                                        "output_tokens": tout,
                                    })
                                    .to_string(),
                                    false,
                                );
                            }
                            tokio::time::sleep(Duration::from_millis(120)).await;
                        }
                    }
                }
            }
            "send" => {
                let run_id_str = args
                    .get("agent")
                    .or_else(|| args.get("run_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let message = args
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if run_id_str.is_empty() || message.is_empty() {
                    return (
                        json!({ "ok": false, "code": "INVALID_ARGS", "error": "agent_control send requires `run_id` and non-empty `message`" }).to_string(),
                        true,
                    );
                }
                let run_id = SubAgentRunId(run_id_str.to_string());
                let mut guard = self.kernel.v3.subagent_runs.lock();
                if let Some(entry) = guard.get_mut(&run_id) {
                    if entry.summary.status != "running" {
                        return (
                            json!({ "ok": false, "code": "AGENT_FINISHED", "error": format!("subagent '{run_id}' already finished (status={})", entry.summary.status) }).to_string(),
                            true,
                        );
                    }
                    entry.inbox.push(message.to_string());
                    (json!({ "ok": true, "run_id": run_id, "queued": true }).to_string(), false)
                } else {
                    (
                        json!({ "ok": false, "code": "AGENT_NOT_FOUND", "error": format!("unknown subagent run_id '{run_id}'") }).to_string(),
                        true,
                    )
                }
            }
            "cancel" => {
                let run_id_str = args
                    .get("agent")
                    .or_else(|| args.get("run_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if run_id_str.is_empty() {
                    return (
                        json!({ "ok": false, "code": "INVALID_ARGS", "error": "agent_control cancel requires `run_id`" }).to_string(),
                        true,
                    );
                }
                let run_id = SubAgentRunId(run_id_str.to_string());
                let guard = self.kernel.v3.subagent_runs.lock();
                if let Some(entry) = guard.get(&run_id) {
                    entry.token.cancel();
                    (
                        json!({
                            "ok": true,
                            "run_id": run_id,
                            "already_finished": entry.summary.status != "running",
                        })
                        .to_string(),
                        false,
                    )
                } else {
                    (
                        json!({ "ok": false, "code": "AGENT_NOT_FOUND", "error": format!("unknown subagent run_id '{run_id}'") }).to_string(),
                        true,
                    )
                }
            }
            other => (
                json!({
                    "ok": false,
                    "code": "INVALID_ARGS",
                    "error": format!("unknown agent_control action '{other}'; expected capabilities|list|wait|send|cancel"),
                })
                .to_string(),
                true,
            ),
        }
    }
}

/// Renders a `ContextSlice` as the SubAgent's sole user message (bounded file excerpts).
fn render_context_slice(slice: &ContextSlice, workspace_root: &std::path::Path) -> String {
    let mut out = format!("Objective:\n{}\n", slice.objective);
    if !slice.explicit_facts.is_empty() {
        out.push_str("\nFacts:\n");
        for f in &slice.explicit_facts {
            out.push_str(&format!("- {f}\n"));
        }
    }
    if !slice.memory_snippets.is_empty() {
        out.push_str("\nMemory:\n");
        for m in &slice.memory_snippets {
            out.push_str(&format!("- {m}\n"));
        }
    }
    if !slice.file_refs.is_empty() {
        let reader = FsReadEngine::new(workspace_root);
        for fr in &slice.file_refs {
            let excerpt = match reader.read(&FsReadRequest {
                path: fr.path.clone(),
                start_line: fr.start_line.map(|n| n as usize),
                end_line: fr.end_line.map(|n| n as usize),
                include_hashlines: false,
                max_inline_bytes: Some(4_096),
            }) {
                Ok(FsReadResponse::Text { rendered, .. }) => rendered,
                Ok(_) => "(binary/media file omitted)".to_string(),
                Err(e) => format!("(unreadable: {e})"),
            };
            out.push_str(&format!("\nFile `{}`:\n```\n{}\n```\n", fr.path, excerpt));
        }
    }
    out
}

#[cfg(test)]
mod w2_subagent_tests {
    use super::*;
    use nexus_types::{ContextSlice, ModelRole, SessionId, SubAgentRunId};

    fn make_req(write_paths: Vec<String>) -> SubAgentRequest {
        SubAgentRequest {
            run_id: SubAgentRunId::new(),
            parent_session_id: SessionId::new(),
            role: ModelRole::SubagentExplore,
            context_slice: ContextSlice {
                objective: "inspect codebase".into(),
                explicit_facts: Vec::new(),
                file_refs: Vec::new(),
                memory_snippets: Vec::new(),
                max_input_tokens: nexus_graph::MAX_CONTEXT_SLICE_TOKENS,
            },
            allowed_tools: Vec::new(),
            write_paths,
            token_budget: 2048,
            timeout_ms: 30_000,
            output_schema: None,
        }
    }

    #[test]
    fn w2_read_only_subagent_receives_search_and_read_tools() {
        let req = make_req(Vec::new());
        let tools = NexusEcosystemHub::subagent_tools(&req, 1, 2);
        for required in [
            "fs_read",
            "read",
            "code_intel",
            "glob",
            "grep",
            "process_list",
            "mcp__nexus-web__web_search",
            "mcp__nexus-web__web_fetch",
        ] {
            assert!(
                tools.iter().any(|t| t == required),
                "read-only subagent must have '{required}': {tools:?}"
            );
        }
        assert!(
            !tools.iter().any(|t| t == "edit" || t == "fs_write" || t == "apply_patch"),
            "read-only subagent without write_paths must not receive write tools: {tools:?}"
        );

        let writer = make_req(vec!["src/".into()]);
        let writer_tools = NexusEcosystemHub::subagent_tools(&writer, 1, 2);
        for wt in ["fs_edit_cas", "edit", "apply_patch", "fs_write"] {
            assert!(
                writer_tools.iter().any(|t| t == wt),
                "writer subagent with write_paths must have '{wt}': {writer_tools:?}"
            );
        }
    }

    #[tokio::test]
    async fn w2_model_catalog_preflight_rejects_unconfigured_slug() {
        let dir = tempfile::TempDir::new().unwrap();
        let daemon = crate::NexusDaemon::boot(
            crate::DaemonConfig::new(dir.path().join("data"), dir.path().join("nexus.sock")),
            std::sync::Arc::new(nexus_vault::InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let (code, _avail) = crate::kernel::model_catalog::preflight_model(
            daemon.ecosystem(),
            "nonexistent/stale-model-id",
        )
        .await
        .expect_err("unconfigured model slug must be rejected");
        assert_eq!(code, "MODEL_UNAVAILABLE");
    }
}

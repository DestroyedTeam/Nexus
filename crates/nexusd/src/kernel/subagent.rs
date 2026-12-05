//! Clean-Room SubAgent executor on the persistent `RoleModelRouter`.
//!
//! `CleanRoomSubAgentScheduler` enforces depth = 1, `ContextSlice` budgets, disjoint
//! `write_paths` leases, timeouts and output schema validation; this module supplies the real
//! executor: a bounded tool loop on the role's model pool with a zero-inheritance prompt, where
//! read-only SubAgents get read tools only and implementers may edit strictly inside their
//! `write_paths` (still through the parent session's permission gate).

use crate::ecosystem::NexusEcosystemHub;
use crate::kernel::bounded_preview;
use crate::kernel::tools::{SubAgentBoundary, ToolExecCtx};
use nexus_graph::GraphError;
use nexus_protocol::SemanticEventPayload;
use nexus_providers::{
    CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole, CanonicalToolSpec,
    StreamAccumulator,
};
use nexus_session::SessionManager;
use nexus_tools::{FsReadEngine, FsReadRequest, FsReadResponse};
use nexus_types::{
    ContextSlice, FileSpanRef, ModelRole, SubAgentRequest, SubAgentResult, SubAgentRunId,
};
use serde_json::{Value, json};
use std::time::Instant;

const SUBAGENT_MAX_STEPS: usize = 4;
const READ_TOOLS: [&str; 2] = ["fs_read", "code_intel"];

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
    /// Resolves the tool allow-list for a request (read-only unless `write_paths` is non-empty).
    fn subagent_tools(req: &SubAgentRequest) -> Vec<String> {
        let mut base: Vec<String> = if req.allowed_tools.is_empty() {
            READ_TOOLS.iter().map(|s| s.to_string()).collect()
        } else {
            req.allowed_tools
                .iter()
                .filter(|t| READ_TOOLS.contains(&t.as_str()) || t.as_str() == "fs_edit_cas")
                .cloned()
                .collect()
        };
        if req.write_paths.is_empty() {
            base.retain(|t| t != "fs_edit_cas");
        } else if req.allowed_tools.is_empty() {
            base.push("fs_edit_cas".into());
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
        let dispatch = self
            .kernel
            .subagents
            .dispatch(caller_depth, req, &storage, |r| {
                self.subagent_executor(sessions, r)
            });
        let res = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(GraphError::JoinFailure(
                "SubAgent cancelled by KillSubAgent".into(),
            )),
            r = dispatch => r,
        };
        match &res {
            Ok(r) => self.finish_subagent_run(
                &run_id,
                if r.succeeded { "completed" } else { "failed" },
                Some(
                    r.structured_output
                        .get("summary")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| r.structured_output.to_string()),
                ),
            ),
            Err(e) if cancel.is_cancelled() => {
                self.finish_subagent_run(&run_id, "cancelled", Some(e.to_string()))
            }
            Err(e) => self.finish_subagent_run(&run_id, "failed", Some(e.to_string())),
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

        if let Some(actor) = &parent_actor {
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
    ) -> Result<SubAgentResult, GraphError> {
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
            None => std::env::current_dir().unwrap_or_default(),
        };
        let _ = self.refresh_router_pools(&cfg_view);

        let allowed = Self::subagent_tools(&req);
        let tool_specs: Vec<CanonicalToolSpec> = {
            let guard = self.lazy_tools.lock();
            guard
                .active_tools()
                .iter()
                .filter(|d| {
                    let bare = d
                        .qualified_name
                        .rsplit("__")
                        .next()
                        .unwrap_or(&d.qualified_name);
                    allowed.iter().any(|a| a == bare || a == &d.qualified_name)
                })
                .map(|d| CanonicalToolSpec {
                    name: d.qualified_name.clone(),
                    description: d.description.clone(),
                    input_schema: d.input_schema.clone(),
                    cache_control: None,
                })
                .collect()
        };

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
                write_paths: req.write_paths.clone(),
                allowed_tools: allowed.clone(),
            }),
        };

        let router = self.router();
        let mut input_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut final_text = String::new();
        let mut succeeded = false;

        for step in 0..SUBAGENT_MAX_STEPS {
            for follow_up in self.drain_subagent_inbox(&req.run_id) {
                messages.push(CanonicalMessageIR::user_text(format!(
                    "[Follow-up instruction from the parent session]\n{follow_up}"
                )));
            }
            let creq = CanonicalRequest {
                session_id: Some(req.parent_session_id.clone()),
                project_id: Some(summary.project_id.clone()),
                role: req.role,
                messages: messages.clone(),
                tools: tool_specs.clone(),
                max_output_tokens: Some(req.token_budget.max(256)),
                temperature: None,
                reasoning_effort: None,
                service_tier: None,
                verbosity: None,
                thinking_budget_tokens: None,
                offline_local_only: false,
                primary_model_family: None,
            };
            let mut routed = router
                .route_stream(creq)
                .await
                .map_err(|e| GraphError::JoinFailure(format!("SubAgent routing failed: {e}")))?;
            let mut acc = StreamAccumulator::new();
            while let Some(chunk) = routed.next_chunk().await {
                let chunk =
                    chunk.map_err(|e| GraphError::JoinFailure(format!("SubAgent stream: {e}")))?;
                acc.push(chunk);
            }
            let (assistant, usage, _finish) = acc.finish();
            input_tokens += usage.input_tokens;
            output_tokens += usage.output_tokens;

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
            if calls.is_empty() || step + 1 == SUBAGENT_MAX_STEPS {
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

        Ok(SubAgentResult {
            run_id: req.run_id,
            succeeded,
            structured_output,
            artifact_blobs: Vec::new(),
            input_tokens,
            output_tokens,
            duration_ms: 0,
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
            let depth: u8 = if ctx.subagent_boundary.is_some() {
                1
            } else {
                0
            };
            let role = args
                .get("role")
                .and_then(Value::as_str)
                .and_then(parse_model_role)
                .unwrap_or(ModelRole::SubagentExplore);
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
            let strings = |key: &str| -> Vec<String> {
                args.get(key)
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default()
            };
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
            let request = SubAgentRequest {
                run_id: SubAgentRunId::new(),
                parent_session_id: ctx.summary.session_id.clone(),
                role,
                context_slice: ContextSlice {
                    objective,
                    explicit_facts: strings("facts"),
                    file_refs,
                    memory_snippets: Vec::new(),
                    max_input_tokens: nexus_graph::MAX_CONTEXT_SLICE_TOKENS,
                },
                allowed_tools: strings("allowed_tools"),
                write_paths: strings("write_paths"),
                token_budget: 4_096,
                timeout_ms: args
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(180_000)
                    .clamp(1_000, 900_000),
                output_schema: args.get("output_schema").cloned().filter(|v| v.is_object()),
            };
            let run_id = request.run_id.clone();
            let _ = call_id;
            match self.run_subagent(&ctx.sessions, request, depth).await {
                Ok(r) => (
                    json!({
                        "ok": r.succeeded,
                        "run_id": run_id,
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

//! Real `nexus-graph` agent turn: `run_fast_loop_observed` (`plan ⇄ act`) with the act node
//! running read-only tools through `run_parallel_fan_out`, mutating tools sequentially through
//! the permission gate (`edit_2pc`), post-edit integrity verification via
//! `run_bounded_verify_repair_loop` (`verify` / `repair`), a diagnostic-fingerprint
//! `DiagnosticCircuitBreaker`, and `GraphNodeTransition` ledger events for every phase.

use crate::ecosystem::{
    MAX_AGENT_TOOL_ITERATIONS, NexusEcosystemHub, build_agent_system_prompt, emit_lane_delta,
    now_epoch_ms,
};
use crate::kernel::bounded_preview;
use crate::kernel::tools::{
    TOOL_ASK_USER_QUESTION, TOOL_DISPATCH_SUBAGENT, ToolExecCtx, tier0_kernel_tool_specs,
};
use nexus_graph::{
    ActStepOutput, BoxFuture, DiagnosticCircuitBreaker, GraphError, GraphRunOutcome, GraphState,
    GraphTransition, GraphTransitionSink, GraphTurnItem, ReasonStepDecision, VerificationReport,
    phase, run_bounded_verify_repair_loop, run_fast_loop_observed, run_parallel_fan_out,
};
use nexus_memory::MemoryEngine;
use nexus_policy::{ToolMutationClass, classify_tool};
use nexus_protocol::SemanticEventPayload;
use nexus_providers::{
    CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole,
    CanonicalStreamChunk, CanonicalToolSpec, StreamAccumulator,
};
use nexus_session::{SessionActorHandle, SessionManager};
use nexus_tools::resolve_confined_path;
use nexus_types::{
    ComputerUseRouteDecision, ComputerUseSubstrateStatus, GraphNodeStatus, ModelRole,
    SessionSummary,
};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

/// Emits `GraphNodeTransition` events onto the session ledger (awaited → strictly ordered).
pub(crate) struct LedgerTransitionSink {
    pub actor: SessionActorHandle,
}

impl GraphTransitionSink for LedgerTransitionSink {
    fn on_transition(&self, t: GraphTransition) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = self
                .actor
                .commit_event(
                    SemanticEventPayload::GraphNodeTransition {
                        node: t.node,
                        status: t.status,
                        attempt: t.attempt,
                        detail: t.detail,
                    },
                    None,
                )
                .await;
        })
    }
}

struct PendingCall {
    call_id: String,
    name: String,
    arguments_json: String,
}

struct TurnCtx {
    messages: Vec<CanonicalMessageIR>,
    pending_calls: Vec<PendingCall>,
    final_text: String,
    failed: bool,
    breaker: DiagnosticCircuitBreaker,
    breaker_tripped: Option<String>,
    graph_items: Vec<GraphTurnItem>,
}

/// Post-edit integrity target: the file must now hash to the committed `post_blake3`.
struct EditVerifyTarget {
    path: String,
    post_blake3: Option<String>,
}

impl NexusEcosystemHub {
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_graph_agent_turn(
        &self,
        sessions: &SessionManager,
        actor: &SessionActorHandle,
        summary: &SessionSummary,
        memory: &MemoryEngine,
        workspace_root: &Path,
        cfg_view: &Value,
        is_en: bool,
        offline_local_only: bool,
        route: &ComputerUseRouteDecision,
        rwi_status: Option<&ComputerUseSubstrateStatus>,
        prompt: &str,
    ) {
        let session_id = summary.session_id.clone();
        let stored_session = memory.get_session_context(&session_id).ok().flatten();
        let pinned_constraints = stored_session
            .as_ref()
            .map(|s| s.pinned_constraints.clone())
            .unwrap_or_default();

        let mut graph_state = GraphState::new(session_id.clone(), pinned_constraints);
        graph_state.state_rev = summary.state_rev;
        graph_state.items.push(GraphTurnItem::UserPrompt {
            prompt: prompt.to_string(),
        });

        let proactive = memory
            .assemble_proactive_context(
                Some(&summary.project_id),
                Some(workspace_root),
                prompt,
                &[],
                now_epoch_ms(),
            )
            .await
            .ok();
        let session_hits = memory
            .search_session(&session_id, prompt, 3)
            .unwrap_or_default();
        let tier1_dir = self.lazy_tools.lock().tier1_directory_prompt().to_string();
        let mode = self.session_permission_mode(&session_id, cfg_view);
        let mut system_prompt = build_agent_system_prompt(
            workspace_root,
            &tier1_dir,
            proactive
                .as_ref()
                .map(|b| b.rendered_prompt())
                .unwrap_or_default()
                .as_str(),
            &session_hits,
            route,
            rwi_status,
        );
        system_prompt.push_str(&format!(
            "\n\n[Permission Mode]\nThis session runs in `{}` mode.{}",
            serde_json::to_value(mode)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            match mode {
                nexus_types::PermissionMode::Plan =>
                    " Read-only: do not attempt file writes or mutating commands; propose a plan instead.",
                nexus_types::PermissionMode::Ask =>
                    " Mutating tools pause for human approval.",
                nexus_types::PermissionMode::AutoEdit =>
                    " File edits auto-apply (staged for one-click rollback); shell commands need approval.",
                nexus_types::PermissionMode::FullAccess =>
                    " Autonomous within immutable sandbox and blacklist baselines.",
            }
        ));

        let mut messages = Vec::with_capacity(12);
        messages.push(CanonicalMessageIR::system_text(system_prompt));
        if let Some(ref storage) = self.storage
            && let Ok(events) = storage.load_events_after(&session_id, 0)
        {
            let last_prompt_idx = events.iter().rposition(|e| {
                matches!(e.payload, SemanticEventPayload::UserPromptCommitted { .. })
            });
            for (idx, ev) in events.into_iter().enumerate() {
                if Some(idx) == last_prompt_idx {
                    continue;
                }
                match ev.payload {
                    SemanticEventPayload::UserPromptCommitted { prompt: p } => {
                        messages.push(CanonicalMessageIR::user_text(p));
                    }
                    SemanticEventPayload::TurnCompleted { summary: ans } => {
                        messages.push(CanonicalMessageIR::assistant_text(ans));
                    }
                    _ => {}
                }
            }
        }
        messages.push(CanonicalMessageIR::user_text(prompt.to_string()));

        let ctx = Arc::new(AsyncMutex::new(TurnCtx {
            messages,
            pending_calls: Vec::new(),
            final_text: String::new(),
            failed: false,
            breaker: DiagnosticCircuitBreaker::new(3),
            breaker_tripped: None,
            graph_items: Vec::new(),
        }));
        let sink = LedgerTransitionSink {
            actor: actor.clone(),
        };
        let exec_base = ToolExecCtx {
            sessions: sessions.clone(),
            actor: actor.clone(),
            summary: summary.clone(),
            workspace_root: workspace_root.to_path_buf(),
            cfg_view: cfg_view.clone(),
            superstep: 0,
            subagent_boundary: None,
        };
        let hub = self;

        let outcome = run_fast_loop_observed(
            self.storage.as_ref(),
            graph_state,
            MAX_AGENT_TOOL_ITERATIONS as u64,
            &sink,
            |state: &GraphState| {
                let ctx = ctx.clone();
                let superstep = state.superstep;
                let session_id = session_id.clone();
                let project_id = summary.project_id.clone();
                async move {
                    hub.reason_step(
                        &ctx,
                        actor,
                        &session_id,
                        &project_id,
                        superstep,
                        offline_local_only,
                        is_en,
                    )
                    .await
                }
            },
            |state: &mut GraphState, _plan: String| {
                let ctx = ctx.clone();
                let superstep = state.superstep;
                let mut exec = exec_base.clone();
                exec.superstep = superstep;
                if let Ok(mut guard) = ctx.try_lock() {
                    for item in guard.graph_items.drain(..) {
                        state.items.push(item);
                    }
                }
                let sink_ref = &sink;
                async move { hub.act_step(&ctx, &exec, sink_ref, superstep).await }
            },
            now_epoch_ms,
        )
        .await;

        let (final_text, checkpoint_state) = match outcome {
            Ok(GraphRunOutcome::Completed {
                response, state, ..
            }) => (response, Some(state)),
            Ok(GraphRunOutcome::Interrupted {
                approval, state, ..
            }) => (
                format!("Turn interrupted awaiting approval: {}", approval.title),
                Some(state),
            ),
            Err(GraphError::MaxSuperstepsExceeded(n)) => {
                let text = if is_en {
                    format!("Reached maximum tool-execution supersteps ({n}) for this turn.")
                } else {
                    format!("已达到单轮最大工具执行步数上限（{n} 步）。")
                };
                emit_lane_delta(actor, &session_id, "assistant", &text).await;
                (text, None)
            }
            Err(err) => {
                let text = if is_en {
                    format!("Agent graph failed: {err}")
                } else {
                    format!("智能体执行图失败：{err}")
                };
                emit_lane_delta(actor, &session_id, "assistant", &text).await;
                (text, None)
            }
        };

        if let Some(mut state) = checkpoint_state {
            let leftovers: Vec<GraphTurnItem> = ctx.lock().await.graph_items.drain(..).collect();
            if !leftovers.is_empty()
                && let Some(ref storage) = self.storage
            {
                for item in leftovers {
                    state.items.push(item);
                }
                let _ = state.save_checkpoint(storage, now_epoch_ms()).await;
            }
        }

        let _ = actor.complete_turn(final_text).await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn reason_step(
        &self,
        ctx: &Arc<AsyncMutex<TurnCtx>>,
        actor: &SessionActorHandle,
        session_id: &nexus_types::SessionId,
        project_id: &nexus_types::ProjectId,
        superstep: u64,
        offline_local_only: bool,
        is_en: bool,
    ) -> Result<ReasonStepDecision, GraphError> {
        let (messages, tripped) = {
            let g = ctx.lock().await;
            (g.messages.clone(), g.breaker_tripped.clone())
        };
        if let Some(reason) = tripped {
            let text = if is_en {
                format!(
                    "Stopped: the same tool failure repeated and tripped the circuit breaker ({reason})."
                )
            } else {
                format!("已停止：同一工具错误重复出现，触发熔断（{reason}）。")
            };
            emit_lane_delta(actor, session_id, "assistant", &text).await;
            let mut g = ctx.lock().await;
            g.failed = true;
            g.final_text = text.clone();
            return Ok(ReasonStepDecision::Complete { response: text });
        }

        let mut tools: Vec<CanonicalToolSpec> = {
            let guard = self.lazy_tools.lock();
            guard
                .active_tools()
                .iter()
                .map(|desc| CanonicalToolSpec {
                    name: desc.qualified_name.clone(),
                    description: desc.description.clone(),
                    input_schema: desc.input_schema.clone(),
                    cache_control: None,
                })
                .collect()
        };
        for spec in tier0_kernel_tool_specs() {
            if !tools.iter().any(|t| t.name == spec.name) {
                tools.push(spec);
            }
        }

        let req = CanonicalRequest {
            session_id: Some(session_id.clone()),
            project_id: Some(project_id.clone()),
            role: ModelRole::SessionPrimary,
            messages,
            tools,
            max_output_tokens: None,
            temperature: None,
            reasoning_effort: None,
            offline_local_only,
            primary_model_family: None,
        };

        let router = self.router();
        let mut routed = match router.route_stream(req).await {
            Ok(r) => r,
            Err(err) => {
                let text = if is_en {
                    format!("Provider routing failed on step {superstep}: {err}")
                } else {
                    format!("第 {superstep} 步模型路由调用失败：{err}")
                };
                emit_lane_delta(actor, session_id, "assistant", &text).await;
                let mut g = ctx.lock().await;
                g.failed = true;
                g.final_text = text.clone();
                return Ok(ReasonStepDecision::Complete { response: text });
            }
        };

        let mut acc = StreamAccumulator::new();
        let mut stream_err = None;
        while let Some(chunk_res) = routed.next_chunk().await {
            match chunk_res {
                Ok(chunk) => {
                    match &chunk {
                        CanonicalStreamChunk::ReasoningDelta { text, .. } if !text.is_empty() => {
                            emit_lane_delta(actor, session_id, "reasoning", text).await;
                        }
                        CanonicalStreamChunk::TextDelta { text, .. } if !text.is_empty() => {
                            emit_lane_delta(actor, session_id, "assistant", text).await;
                        }
                        _ => {}
                    }
                    acc.push(chunk);
                }
                Err(err) => {
                    stream_err = Some(err.to_string());
                    break;
                }
            }
        }
        if let Some(err_str) = stream_err {
            let text = if is_en {
                format!("Model stream interrupted: {err_str}")
            } else {
                format!("模型流式响应中断：{err_str}")
            };
            emit_lane_delta(actor, session_id, "assistant", &text).await;
            let mut g = ctx.lock().await;
            g.failed = true;
            g.final_text = text.clone();
            return Ok(ReasonStepDecision::Complete { response: text });
        }

        let (assistant_msg, _usage, _finish) = acc.finish();
        let reasoning = assistant_msg.display_reasoning_blocks().join("\n");
        let calls: Vec<PendingCall> = assistant_msg
            .parts
            .iter()
            .filter_map(|part| match part {
                CanonicalContentPart::ToolCall {
                    call_id,
                    name,
                    arguments_json,
                } => Some(PendingCall {
                    call_id: call_id.clone(),
                    name: name.clone(),
                    arguments_json: arguments_json.clone(),
                }),
                _ => None,
            })
            .collect();

        let mut g = ctx.lock().await;
        if calls.is_empty() {
            let text = assistant_msg.plain_text();
            g.final_text = text.clone();
            return Ok(ReasonStepDecision::Complete { response: text });
        }
        let plan = calls
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        g.messages.push(assistant_msg);
        g.pending_calls = calls;
        Ok(ReasonStepDecision::Act {
            thought: reasoning,
            action_plan: plan,
        })
    }

    async fn act_step(
        &self,
        ctx: &Arc<AsyncMutex<TurnCtx>>,
        exec: &ToolExecCtx,
        sink: &LedgerTransitionSink,
        superstep: u64,
    ) -> Result<ActStepOutput, GraphError> {
        let attempt = superstep as u32;
        let calls: Vec<PendingCall> = std::mem::take(&mut ctx.lock().await.pending_calls);
        let total = calls.len();
        let mut results: Vec<Option<(String, bool)>> = (0..total).map(|_| None).collect();

        // --- tool_fanout: read-only calls run concurrently via `run_parallel_fan_out` ---
        let read_only_idx: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                classify_tool(&c.name) == ToolMutationClass::ReadOnly
                    && c.name != TOOL_ASK_USER_QUESTION
                    && c.name != TOOL_DISPATCH_SUBAGENT
                    && !c.name.starts_with("mcp__nexus-computer-use__")
                    && !c.name.starts_with("computer_")
                    && !c.name.starts_with("browser_")
            })
            .map(|(i, _)| i)
            .collect();
        sink.on_transition(GraphTransition::new(
            phase::TOOL_FANOUT,
            GraphNodeStatus::Running,
            attempt,
            Some(format!(
                "{} call(s), {} parallel read-only",
                total,
                read_only_idx.len()
            )),
        ))
        .await;

        if !read_only_idx.is_empty() {
            type Branch = Box<
                dyn FnOnce(
                        nexus_graph::CancellationToken,
                    )
                        -> BoxFuture<'static, Result<(usize, String, bool), GraphError>>
                    + Send,
            >;
            let branches: Vec<Branch> = read_only_idx
                .iter()
                .map(|&i| {
                    let hub = self.clone();
                    let exec = exec.clone();
                    let call_id = calls[i].call_id.clone();
                    let name = calls[i].name.clone();
                    let args = calls[i].arguments_json.clone();
                    Box::new(move |_cancel: nexus_graph::CancellationToken| {
                        Box::pin(async move {
                            let (content, is_error) =
                                hub.execute_tool_gated(&exec, &call_id, &name, &args).await;
                            Ok((i, content, is_error))
                        }) as BoxFuture<'static, _>
                    }) as Branch
                })
                .collect();
            let merged = run_parallel_fan_out(branches, |v: Vec<(usize, String, bool)>| v).await?;
            for (i, content, is_error) in merged {
                results[i] = Some((content, is_error));
            }
        }

        // --- edit_2pc + sequential mutating / interactive calls (approvals are serialized) ---
        let mut verify_targets: Vec<EditVerifyTarget> = Vec::new();
        let edit_count = calls
            .iter()
            .filter(|c| classify_tool(&c.name) == ToolMutationClass::FileWrite)
            .count();
        if edit_count > 0 {
            sink.on_transition(GraphTransition::new(
                phase::EDIT_2PC,
                GraphNodeStatus::Running,
                attempt,
                Some(format!("{edit_count} fs_edit_cas batch(es)")),
            ))
            .await;
        }
        let mut edit_failures = 0usize;
        for (i, call) in calls.iter().enumerate() {
            if results[i].is_some() {
                continue;
            }
            let (content, is_error) = self
                .execute_tool_gated(exec, &call.call_id, &call.name, &call.arguments_json)
                .await;
            if classify_tool(&call.name) == ToolMutationClass::FileWrite {
                if is_error {
                    edit_failures += 1;
                } else if let Ok(v) = serde_json::from_str::<Value>(&content)
                    && let Some(files) = v.get("files").and_then(Value::as_array)
                {
                    for f in files {
                        if let Some(path) = f.get("path").and_then(Value::as_str) {
                            verify_targets.push(EditVerifyTarget {
                                path: path.to_string(),
                                post_blake3: f
                                    .get("post_blake3")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            });
                        }
                    }
                }
            }
            results[i] = Some((content, is_error));
        }
        if edit_count > 0 {
            sink.on_transition(GraphTransition::new(
                phase::EDIT_2PC,
                if edit_failures == 0 {
                    GraphNodeStatus::Completed
                } else {
                    GraphNodeStatus::Failed
                },
                attempt,
                Some(format!(
                    "{} committed, {edit_failures} failed",
                    edit_count - edit_failures
                )),
            ))
            .await;
        }

        // --- verify / repair: bounded post-edit integrity loop + fingerprint breaker ---
        let mut verify_note: Option<String> = None;
        if !verify_targets.is_empty() {
            let root = exec.workspace_root.clone();
            let targets = &verify_targets;
            let verify_res = run_bounded_verify_repair_loop(
                1,
                2,
                |verify_attempt| {
                    let root = root.clone();
                    async move {
                        sink.on_transition(GraphTransition::new(
                            phase::VERIFY,
                            GraphNodeStatus::Running,
                            verify_attempt,
                            Some(format!("{} file(s)", targets.len())),
                        ))
                        .await;
                        Ok(verify_edit_targets(&root, targets))
                    }
                },
                |repair_attempt, report: &VerificationReport| {
                    let detail = bounded_preview(&report.raw_diagnostics, 300);
                    async move {
                        sink.on_transition(GraphTransition::new(
                            phase::REPAIR,
                            GraphNodeStatus::Running,
                            repair_attempt,
                            Some(detail),
                        ))
                        .await;
                        // Repair = settle concurrent writers, then re-verify on the next attempt.
                        tokio::task::yield_now().await;
                        sink.on_transition(GraphTransition::new(
                            phase::REPAIR,
                            GraphNodeStatus::Completed,
                            repair_attempt,
                            None,
                        ))
                        .await;
                        Ok(())
                    }
                },
            )
            .await;
            match verify_res {
                Ok(s) => {
                    sink.on_transition(GraphTransition::new(
                        phase::VERIFY,
                        GraphNodeStatus::Completed,
                        s.attempts,
                        Some(format!(
                            "{} assertion(s) passed",
                            s.final_report.executed_assertions
                        )),
                    ))
                    .await;
                }
                Err(err) => {
                    let msg = err.to_string();
                    sink.on_transition(GraphTransition::new(
                        phase::VERIFY,
                        GraphNodeStatus::Failed,
                        attempt,
                        Some(bounded_preview(&msg, 300)),
                    ))
                    .await;
                    verify_note = Some(msg);
                }
            }
        }

        // --- merge results back into the transcript in original call order ---
        let mut parts = Vec::with_capacity(total);
        let mut failures = 0usize;
        let mut g = ctx.lock().await;
        for (i, call) in calls.iter().enumerate() {
            let (mut content, is_error) = results[i].take().unwrap_or_else(|| {
                (
                    json!({"ok": false, "error": "tool not executed"}).to_string(),
                    true,
                )
            });
            if is_error {
                failures += 1;
                if g.breaker_tripped.is_none()
                    && let Err(e) = g.breaker.record_failure(&format!(
                        "{}:{}",
                        call.name,
                        bounded_preview(&content, 400)
                    ))
                {
                    g.breaker_tripped = Some(e.to_string());
                }
            }
            if i + 1 == total
                && let Some(note) = &verify_note
            {
                content.push_str(&format!("\n[post-edit verification failed: {note}]"));
            }
            let effect_id = nexus_types::EffectId::new();
            g.graph_items.push(GraphTurnItem::EffectScheduled {
                effect_id: effect_id.clone(),
                tool_name: call.name.clone(),
                idempotency_key: format!(
                    "{}:step{superstep}:{}",
                    exec.summary.session_id, call.call_id
                ),
            });
            g.graph_items.push(GraphTurnItem::EffectCompleted {
                effect_id,
                succeeded: !is_error,
                goal_verified: !is_error && verify_note.is_none(),
                summary: format!("{} (error={is_error})", call.name),
                outcome_blob_hash: None,
            });
            parts.push(CanonicalContentPart::ToolResult {
                call_id: call.call_id.clone(),
                name: Some(call.name.clone()),
                content,
                is_error,
                cache_control: None,
            });
        }
        g.messages
            .push(CanonicalMessageIR::new(CanonicalRole::Tool, parts));
        drop(g);

        sink.on_transition(GraphTransition::new(
            phase::TOOL_FANOUT,
            if failures == 0 {
                GraphNodeStatus::Completed
            } else {
                GraphNodeStatus::Failed
            },
            attempt,
            Some(format!("{}/{} succeeded", total - failures, total)),
        ))
        .await;

        Ok(ActStepOutput {
            summary: format!("{total} tool call(s), {failures} failed"),
            succeeded: failures == 0,
            goal_verified: failures == 0 && verify_note.is_none(),
        })
    }
}

fn verify_edit_targets(root: &Path, targets: &[EditVerifyTarget]) -> VerificationReport {
    let mut problems = Vec::new();
    for t in targets {
        let current = resolve_confined_path(root, &t.path)
            .ok()
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| blake3::hash(&b).to_hex().to_string());
        match (&t.post_blake3, &current) {
            (Some(expected), Some(actual)) if expected == actual => {}
            (None, None) => {}
            (expected, actual) => problems.push(format!(
                "{}: expected blake3 {:?}, found {:?}",
                t.path, expected, actual
            )),
        }
    }
    VerificationReport {
        exit_code: if problems.is_empty() { 0 } else { 1 },
        executed_assertions: targets.len() as u64,
        skipped_all_checks: targets.is_empty(),
        raw_diagnostics: problems.join("\n"),
    }
}

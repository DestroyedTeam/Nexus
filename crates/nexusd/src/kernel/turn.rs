//! Real `nexus-graph` agent turn: `run_fast_loop_observed` (`plan ⇄ act`) with the act node
//! running read-only tools through `run_parallel_fan_out`, mutating tools sequentially through
//! the permission gate (`edit_2pc`), post-edit integrity verification via
//! `run_bounded_verify_repair_loop` (`verify` / `repair`), a diagnostic-fingerprint
//! `DiagnosticCircuitBreaker`, and `GraphNodeTransition` ledger events for every phase.
//!
//! V3 runtime control layered on top:
//! - strict per-session serialization + cooperative `CancelTurn` (`tokio::select!` drops the
//!   in-flight stream / tools, never calls the LLM again, emits `TurnCancelled`, status → Idle),
//! - live `SteerTurn` guidance drained before every superstep (`TurnSteered`),
//! - layered instructions + weighted annotations + compaction summary in the system prompt,
//! - Stage-1 masking / Stage-2 auto-compaction / Stage-3 overflow guard,
//! - kernel-intercepted `propose_plan` / `todo_write`, `/goal` verification iterations,
//!   structured `output_schema` repair turns, multimodal prompt attachments,
//! - `ContextBudgetUpdated` + reconciled per-session cost after every turn.

use crate::ecosystem::{
    MAX_AGENT_TOOL_ITERATIONS, NexusEcosystemHub, build_agent_system_prompt, emit_lane_delta,
    emit_lane_delta_segmented, now_epoch_ms,
};
use crate::kernel::bounded_preview;
use crate::kernel::tools::{TOOL_ASK_USER_QUESTION, TOOL_DISPATCH_SUBAGENT, ToolExecCtx};
use crate::kernel::v3_context::{
    PromptSections, STAGE1_MASK_THRESHOLD_PCT, base64_encode, build_environment_context,
    enforce_overflow_guard, estimate_messages_tokens, estimate_tools_tokens,
    mask_stale_observations, reserved_output_headroom,
};
use crate::kernel::v3_control::TurnOptions;
use crate::kernel::v3_plan::{
    is_v3_kernel_tool, merge_v3_kernel_tools, run_verification_command, validate_structured_output,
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
    CacheControl, CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole,
    CanonicalStreamChunk, CanonicalToolSpec, FinishReason, ProviderError, StreamAccumulator,
};
use nexus_session::{SessionActorHandle, SessionManager};
use nexus_tools::{resolve_confined_path, verify_media_bytes};
use nexus_types::{
    ComputerUseRouteDecision, ComputerUseSubstrateStatus, GraphNodeStatus, ModelRole,
    ObserverAction, ObserverInterventionEvent, PromptAttachment, SessionId, SessionStatus,
    SessionSummary, StuckClass, ToolCallStatus, ToolCallTrace,
    TodoStepStatus,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;

/// Maximum structured-output repair turns after an invalid `output_schema` reply.
const MAX_SCHEMA_REPAIRS: u32 = 2;
const MAX_AUTO_CONTINUATIONS: u8 = 3;
/// Hard cap for inlined prompt attachments (bytes, aligned with 16 MiB WireFrame after 4/3 base64).
const MAX_ATTACHMENT_BYTES: usize = 11 * 1024 * 1024;
/// Hard cap for encoded provider images (<= 4.5 MiB satisfies Anthropic's 5 MiB raw cap).
const MAX_PROVIDER_IMAGE_BYTES: usize = 4_500_000;
/// Maximum pixel edge length before downscaling large Retina screenshots.
const MAX_PROVIDER_IMAGE_DIM: u32 = 1600;
/// Hard cap for inlined text attachments (chars).
const MAX_TEXT_ATTACHMENT_CHARS: usize = 64 * 1024;
const DEFAULT_UPSTREAM_STREAM_STALL_TIMEOUT: Duration = Duration::from_secs(90);

async fn next_with_stall_timeout<F, T>(next: F, timeout: Duration) -> Result<T, ProviderError>
where
    F: Future<Output = T>,
{
    tokio::time::timeout(timeout, next).await.map_err(|_| {
        let label = if timeout.as_secs() > 0 {
            format!("{}s", timeout.as_secs())
        } else {
            format!("{}ms", timeout.as_millis())
        };
        ProviderError::Transport(format!(
            "upstream LLM stream stalled after {label}; retryable transport failure"
        ))
    })
}

async fn persist_step_segments(
    actor: &SessionActorHandle,
    superstep: u64,
    turn_anchor_rev: u64,
    reasoning: &str,
    assistant: &str,
    duration_ms: u64,
    is_final: bool,
) {
    let step = superstep.min(u64::from(u32::MAX)) as u32;
    if !reasoning.trim().is_empty() {
        let _ = actor.commit_event(SemanticEventPayload::ReasoningSegment {
            superstep: step,
            segment_id: format!("t{turn_anchor_rev}-s{superstep}-reasoning"),
            text: reasoning.trim().to_string(),
            duration_ms: Some(duration_ms),
        }, None).await;
    }
    if !assistant.trim().is_empty() {
        let _ = actor.commit_event(SemanticEventPayload::AssistantSegment {
            superstep: step,
            segment_id: format!("t{turn_anchor_rev}-s{superstep}-assistant"),
            text: assistant.trim().to_string(),
            is_final,
        }, None).await;
    }
}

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

fn diagnostic_fingerprint_input(tool_name: &str, arguments_json: &str, output: &str) -> String {
    let args_hash = blake3::hash(arguments_json.as_bytes()).to_hex().to_string();
    let tail_start = output.len().saturating_sub(600);
    let mut start = tail_start;
    while start < output.len() && !output.is_char_boundary(start) { start += 1; }
    format!("{tool_name}:args={args_hash}:tail={}", &output[start..])
}

fn append_continuation_text(accumulated: &mut String, continued: &str) {
    if !accumulated.is_empty() && !continued.is_empty() && !accumulated.ends_with("\n\n") {
        if accumulated.ends_with('\n') {
            accumulated.push('\n');
        } else {
            accumulated.push_str("\n\n");
        }
    }
    accumulated.push_str(continued);
}

struct TurnCtx {
    messages: Vec<CanonicalMessageIR>,
    pending_calls: Vec<PendingCall>,
    final_text: String,
    failed: bool,
    fatal_failure: Option<(String, String)>,
    breaker: DiagnosticCircuitBreaker,
    breaker_tripped: Option<String>,
    graph_items: Vec<GraphTurnItem>,
    /// Assistant text streamed in the current superstep (committed on `CancelTurn`).
    partial_text: String,
    /// Accumulated progress from completed prior supersteps (preserved on `CancelTurn`).
    completed_steps_summary: Vec<String>,
    /// Tool calls currently executing (removed individually as each finishes; remaining ones closed on `CancelTurn`).
    inflight_calls: Vec<(String, String)>,
    /// Tool specs offered on the latest superstep (for transparent accounting).
    tools: Vec<CanonicalToolSpec>,
    repeated_calls: HashMap<String, u32>,
    last_diagnostic_signature: Option<String>,
    distinct_failure_count: u32,
    loop_recovery_strikes: u8,
    auto_continuations: u8,
    turn_had_tool_calls: bool,
    mid_turn_compacted: bool,
    active_todos_context: String,
    observer_notified: bool,
    shadow_manifest_captured: bool,
    usage: nexus_types::TurnUsageSummary,
}

impl TurnCtx {
    fn new() -> Self {
        Self {
            messages: Vec::new(),
            pending_calls: Vec::new(),
            final_text: String::new(),
            failed: false,
            fatal_failure: None,
            breaker: DiagnosticCircuitBreaker::new(3),
            breaker_tripped: None,
            graph_items: Vec::new(),
            partial_text: String::new(),
            completed_steps_summary: Vec::new(),
            inflight_calls: Vec::new(),
            tools: Vec::new(),
            repeated_calls: HashMap::new(),
            last_diagnostic_signature: None,
            distinct_failure_count: 0,
            loop_recovery_strikes: 0,
            auto_continuations: 0,
            turn_had_tool_calls: false,
            mid_turn_compacted: false,
            active_todos_context: String::new(),
            observer_notified: false,
            shadow_manifest_captured: false,
            usage: nexus_types::TurnUsageSummary::default(),
        }
    }
}

/// Post-edit integrity target: the file must now hash to the committed `post_blake3`.
struct EditVerifyTarget {
    path: String,
    post_blake3: Option<String>,
}

/// Minimal dependency-free standard base64 decoder (padding / whitespace tolerant).
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i as u32);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
        if chunk.len() == 1 {
            return None;
        }
    }
    Some(out)
}

/// Validates an image buffer with `verify_media_bytes`, downscales/compresses oversized Retina
/// images to provider-safe bounds (`<= 4.5 MiB`, `<= 1600px`), and returns `(mime_type, standard_base64)`.
fn prepare_provider_image(
    name_hint: &str,
    raw_bytes: &[u8],
    claimed_mime: &str,
) -> Result<(String, String), String> {
    let lower_mime = claimed_mime.trim().to_ascii_lowercase();
    if matches!(
        lower_mime.as_str(),
        "image/svg+xml" | "image/heic" | "image/heif" | "image/tiff"
    ) {
        return Err(format!("unsupported image format `{claimed_mime}`"));
    }
    let ext = match lower_mime.as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/png" => "png",
        _ => Path::new(name_hint)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png"),
    };
    let hint_path = Path::new(name_hint)
        .extension()
        .map(|_| Path::new(name_hint).to_path_buf())
        .unwrap_or_else(|| Path::new(name_hint).with_extension(ext));
    let meta = verify_media_bytes(&hint_path, raw_bytes).map_err(|e| e.to_string())?;
    let mut final_bytes = raw_bytes.to_vec();
    let mut final_mime = meta.mime_type.clone();

    if final_bytes.len() > MAX_PROVIDER_IMAGE_BYTES
        || meta.width > MAX_PROVIDER_IMAGE_DIM
        || meta.height > MAX_PROVIDER_IMAGE_DIM
    {
        #[cfg(target_os = "macos")]
        {
            let tmp_dir = std::env::temp_dir().join(format!("nexus_img_{}", ulid::Ulid::new()));
            if std::fs::create_dir_all(&tmp_dir).is_ok() {
                let src_path = tmp_dir.join(format!("in.{ext}"));
                let dst_path = tmp_dir.join("out.jpg");
                if std::fs::write(&src_path, raw_bytes).is_ok() {
                    let status = Command::new("/usr/bin/sips")
                        .args([
                            "-Z",
                            &MAX_PROVIDER_IMAGE_DIM.to_string(),
                            "-s",
                            "format",
                            "jpeg",
                            "-s",
                            "formatOptions",
                            "80",
                        ])
                        .arg(&src_path)
                        .arg("--out")
                        .arg(&dst_path)
                        .output();
                    if let Ok(out) = status
                        && out.status.success()
                        && let Ok(resized) = std::fs::read(&dst_path)
                        && verify_media_bytes(&dst_path, &resized).is_ok()
                        && (resized.len() < final_bytes.len()
                            || final_bytes.len() > MAX_PROVIDER_IMAGE_BYTES)
                    {
                        final_bytes = resized;
                        final_mime = "image/jpeg".to_string();
                    }
                }
                let _ = std::fs::remove_dir_all(&tmp_dir);
            }
        }
    }

    if final_bytes.len() > MAX_PROVIDER_IMAGE_BYTES {
        return Err(format!(
            "image exceeds provider {} byte cap after compression ({} bytes)",
            MAX_PROVIDER_IMAGE_BYTES,
            final_bytes.len()
        ));
    }

    Ok((final_mime, base64_encode(&final_bytes)))
}

/// Extracts and validates `__nexus_image_parts` BEFORE 48 KiB text truncation, stripping bulky
/// `base64_data` and `__nexus_image_parts` from the JSON string so >18 KiB tool images are never
/// corrupted into truncated base64 garbage.
fn extract_and_strip_multimodal_tool_output(
    raw_content: &str,
) -> (String, Vec<CanonicalContentPart>) {
    if !raw_content.contains("__nexus_image_parts") {
        return (raw_content.to_string(), Vec::new());
    }
    let Ok(mut val) = serde_json::from_str::<Value>(raw_content) else {
        return (raw_content.to_string(), Vec::new());
    };
    let extracted_raw = NexusEcosystemHub::extract_multimodal_tool_parts(raw_content);
    if extracted_raw.is_empty() {
        return (raw_content.to_string(), Vec::new());
    }

    let mut validated_images = Vec::with_capacity(extracted_raw.len());
    let mut dropped_notes = Vec::new();
    for (idx, part) in extracted_raw.into_iter().enumerate() {
        match part {
            CanonicalContentPart::Image {
                media_type,
                base64_or_url,
                is_url: false,
            } => match base64_decode(&base64_or_url) {
                Some(bytes) => {
                    match prepare_provider_image(&format!("tool_image_{idx}"), &bytes, &media_type) {
                        Ok((mime, clean_b64)) => {
                            validated_images.push(CanonicalContentPart::Image {
                                media_type: mime,
                                base64_or_url: clean_b64,
                                is_url: false,
                            });
                        }
                        Err(reason) => dropped_notes.push(format!("image #{idx} rejected: {reason}")),
                    }
                }
                None => dropped_notes.push(format!("image #{idx} rejected: invalid base64")),
            },
            other => validated_images.push(other),
        }
    }

    if let Some(obj) = val.as_object_mut() {
        obj.remove("__nexus_image_parts");
        if obj.contains_key("base64_data") {
            obj.insert(
                "base64_data".to_string(),
                json!(format!(
                    "[omitted from text JSON; {} validated image part(s) attached]",
                    validated_images.len()
                )),
            );
        }
        if !dropped_notes.is_empty() {
            obj.insert("image_validation_notes".to_string(), json!(dropped_notes));
        }
    }
    let stripped = serde_json::to_string(&val).unwrap_or_else(|_| raw_content.to_string());
    (stripped, validated_images)
}

/// Sanitizes an assistant message whose `ToolCall` was truncated at `MaxTokens` by stripping
/// incomplete `ToolCall` parts so the next superstep never sends an unanswered `tool_use` (HTTP 400).
fn sanitize_truncated_tool_call_message(assistant_msg: &CanonicalMessageIR) -> CanonicalMessageIR {
    let mut parts: Vec<CanonicalContentPart> = assistant_msg
        .parts
        .iter()
        .filter(|p| !matches!(p, CanonicalContentPart::ToolCall { .. }))
        .cloned()
        .collect();
    parts.push(CanonicalContentPart::Text {
        text: "[Previous tool call was truncated at the output token limit before completion and was not executed.]".to_string(),
        cache_control: None,
    });
    CanonicalMessageIR::new(CanonicalRole::Assistant, parts)
}

/// Builds the final user message: prompt text + multimodal image parts + inlined text files.
fn build_user_message(
    prompt: &str,
    attachments: &[PromptAttachment],
    workspace_root: &Path,
) -> CanonicalMessageIR {
    let mut parts = vec![CanonicalContentPart::Text {
        text: prompt.to_string(),
        cache_control: None,
    }];
    for a in attachments {
        let bytes: Result<Vec<u8>, String> = match (
            a.data_base64.as_deref().filter(|s| !s.trim().is_empty()),
            a.file_path.as_deref().filter(|s| !s.trim().is_empty()),
        ) {
            (Some(b64), _) => {
                base64_decode(b64).ok_or_else(|| "invalid base64 payload".to_string())
            }
            (None, Some(path)) => match resolve_confined_path(workspace_root, path) {
                Ok(p) => std::fs::read(p).map_err(|e| e.to_string()),
                Err(confine_err) => {
                    // Explicit user CLI `--attach` paths outside workspace_root (e.g. ~/Desktop/shot.png)
                    // are allowed when absolute and resolving to an existing regular file.
                    let raw_path = Path::new(path);
                    if raw_path.is_absolute() {
                        std::fs::canonicalize(raw_path)
                            .map_err(|e| format!("path rejected: {e}"))
                            .and_then(|canon| {
                                if !canon.is_file() {
                                    Err("attachment path is not a regular file".to_string())
                                } else {
                                    std::fs::read(canon).map_err(|e| e.to_string())
                                }
                            })
                    } else {
                        Err(format!("path rejected: {confine_err}"))
                    }
                }
            },
            (None, None) => Err("attachment carries no data".to_string()),
        };
        let bytes = match bytes {
            Ok(b) if b.len() > MAX_ATTACHMENT_BYTES => {
                Err(format!("attachment exceeds {MAX_ATTACHMENT_BYTES} bytes"))
            }
            other => other,
        };
        let is_image = a.mime_type.to_ascii_lowercase().starts_with("image/")
            || a.kind.eq_ignore_ascii_case("image");
        match bytes {
            Ok(b) if is_image => match prepare_provider_image(&a.name, &b, &a.mime_type) {
                Ok((mime, clean_b64)) => parts.push(CanonicalContentPart::Image {
                    media_type: mime,
                    base64_or_url: clean_b64,
                    is_url: false,
                }),
                Err(reason) => parts.push(CanonicalContentPart::Text {
                    text: format!("[Image attachment `{}` rejected: {reason}]", a.name),
                    cache_control: None,
                }),
            },
            Ok(b) => {
                let text = String::from_utf8_lossy(&b);
                parts.push(CanonicalContentPart::Text {
                    text: format!(
                        "[Attached file: {} ({})]\n```\n{}\n```",
                        a.name,
                        a.mime_type,
                        bounded_preview(&text, MAX_TEXT_ATTACHMENT_CHARS)
                    ),
                    cache_control: None,
                });
            }
            Err(e) => parts.push(CanonicalContentPart::Text {
                text: format!("[Attachment `{}` unavailable: {e}]", a.name),
                cache_control: None,
            }),
        }
    }
    CanonicalMessageIR::new(CanonicalRole::User, parts)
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
        // Strict per-session serialization: a racing second turn waits here.
        let (_slot, active) = self.acquire_turn_slot(&session_id).await;
        let summary = actor.summary().await.unwrap_or_else(|_| summary.clone());
        let options = self.take_turn_options(&session_id, prompt);
        let ctx = Arc::new(AsyncMutex::new(TurnCtx::new()));
        let token = active.token.clone();

        let body = self.run_turn_body(
            sessions,
            actor,
            &summary,
            memory,
            workspace_root,
            cfg_view,
            is_en,
            offline_local_only,
            route,
            rwi_status,
            prompt,
            &options,
            &ctx,
        );
        let outcome = tokio::select! {
            biased;
            _ = token.cancelled() => None,
            text = body => Some(text),
        };
        self.finish_turn_slot(&session_id, active.turn_seq);
        match outcome {
            Some(final_text) => {
                let (fatal_failure, partial_summary, usage) = {
                    let g = ctx.lock().await;
                    (
                        g.fatal_failure.clone(),
                        Some(g.partial_text.trim().to_string()).filter(|s| !s.is_empty()),
                        g.usage.clone(),
                    )
                };
                if let Some((code, message)) = fatal_failure {
                    let _ = actor
                        .commit_event(
                            SemanticEventPayload::TurnFailed {
                                code,
                                message,
                                partial_summary,
                            },
                            Some(SessionStatus::Idle),
                        )
                        .await;
                } else {
                    let _ = actor.complete_turn_with_usage(final_text, Some(usage)).await;
                }
            }
            None => {
                let reason = active
                    .cancel_reason
                    .lock()
                    .clone()
                    .unwrap_or_else(|| "user_interrupt".into());
                self.finalize_cancelled_turn(actor, &session_id, &ctx, reason)
                    .await;
            }
        }
    }

    /// Commits `TurnCancelled` (status → Idle) WITHOUT any further LLM call, closing only truly
    /// still-in-flight tool cards, cascade-cancelling active session subagents, and preserving
    /// multi-superstep partial progress.
    async fn finalize_cancelled_turn(
        &self,
        actor: &SessionActorHandle,
        session_id: &SessionId,
        ctx: &Arc<AsyncMutex<TurnCtx>>,
        reason: String,
    ) {
        let (partial, inflight) = {
            let mut g = ctx.lock().await;
            let mut summary_parts = std::mem::take(&mut g.completed_steps_summary);
            if !g.final_text.trim().is_empty() {
                summary_parts.push(g.final_text.trim().to_string());
            }
            if !g.partial_text.trim().is_empty() {
                summary_parts.push(g.partial_text.trim().to_string());
            }
            let partial = summary_parts.join("\n\n");
            let mut inflight = std::mem::take(&mut g.inflight_calls);
            for c in g.pending_calls.drain(..) {
                if !inflight.iter().any(|(id, _)| id == &c.call_id) {
                    inflight.push((c.call_id, c.name));
                }
            }
            (partial, inflight)
        };
        // Cascade-cancel any running SubAgents bound to this session and release their slots.
        let active_runs: Vec<nexus_types::SubAgentRunId> = {
            let guard = self.kernel.v3.subagent_runs.lock();
            guard
                .values()
                .filter(|e| {
                    e.summary.parent_session_id == *session_id
                        && e.summary.finished_at_ms.is_none()
                })
                .map(|e| e.summary.run_id.clone())
                .collect()
        };
        for run_id in active_runs {
            if let Ok(killed) = self.kill_subagent_tree_runs(session_id, &run_id, true)
                && !killed.is_empty()
            {
                self.emit_cancelled_subagent_events(actor, &killed).await;
            }
        }
        for (call_id, name) in inflight {
            self.emit_tool_trace(
                actor,
                ToolCallTrace {
                    call_id,
                    tool_name: name.clone(),
                    summary: format!("{name} (cancelled)"),
                    arguments_preview: None,
                    output_preview: Some("cancelled by user".into()),
                    status: ToolCallStatus::Failed,
                    duration_ms: None,
                    superstep: None,
                },
            )
            .await;
        }
        let _ = actor
            .commit_event(
                SemanticEventPayload::TurnCancelled {
                    reason,
                    partial_summary: Some(partial).filter(|p| !p.is_empty()),
                },
                Some(SessionStatus::Idle),
            )
            .await;
    }

    #[allow(clippy::too_many_arguments)]
    fn build_turn_sections(
        &self,
        summary: &SessionSummary,
        workspace_root: &Path,
        base: &str,
        memory_block: &str,
        options: &TurnOptions,
    ) -> PromptSections {
        let mut sections = self.build_prompt_sections(
            summary,
            workspace_root,
            base.to_string(),
            memory_block.to_string(),
        );
        let mut extra = Vec::new();
        if !sections.extra.trim().is_empty() {
            extra.push(sections.extra.trim().to_string());
        }
        if let Some(schema) = &options.output_schema {
            extra.push(format!(
                "[Structured Output Contract]\nYour FINAL answer must be ONLY a single JSON value that conforms to this JSON Schema (no prose, no markdown fences):\n{schema}"
            ));
        }
        if let Some(goal) = self.session_goal(&summary.session_id).filter(|g| g.active) {
            extra.push(format!(
                "[Active Goal]\nObjective: {}\n{}Iteration budget: {} (completed so far: {}). Keep working until the objective is verifiably achieved.",
                goal.objective,
                goal.verification_command
                    .as_deref()
                    .map(|c| format!("Verification command (must exit 0): `{c}`\n"))
                    .unwrap_or_default(),
                goal.max_iterations,
                goal.current_iteration
            ));
        }
        sections.extra = extra.join("\n\n");
        sections
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_turn_body(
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
        options: &TurnOptions,
        ctx: &Arc<AsyncMutex<TurnCtx>>,
    ) -> String {
        let session_id = summary.session_id.clone();
        // V031-LIVE-3: Auto-name placeholder sessions (e.g. `新会话 #N`, `<project> · 新会话`,
        // `New Session`, `New Thread`, `Untitled`) on the first substantive prompt.
        let _ = self.maybe_auto_name_session(actor, summary, prompt).await;
        // A new human turn clears any prior turn's reorientation stop gate.
        self.kernel.v3.reorientation_stop_gate.lock().remove(&session_id);

        // Initialize or rehydrate the per-session ReorientationEngine from SQLite before
        // assembling proactive context so touched paths feed path-aware memory recall too.
        let (reorient_touched, ledger_snapshot) = {
            let criteria = self
                .session_goal(&session_id)
                .filter(|g| g.active)
                .map(|g| vec![g.objective])
                .unwrap_or_default();
            let persisted = {
                let engines = self.kernel.v3.reorientation.lock();
                if engines.contains_key(&session_id) {
                    None
                } else {
                    self.load_persisted_reorientation_ledger(&session_id)
                }
            };
            let mut engines = self.kernel.v3.reorientation.lock();
            let eng = match engines.get_mut(&session_id) {
                Some(eng) => {
                    if eng.ledger.original_request.trim().is_empty() {
                        eng.ledger.original_request = prompt.to_string();
                    }
                    if eng.ledger.pivots_performed >= eng.max_auto_pivots {
                        // A new human turn arrived after pivot budget exhaustion; reset pivot/failure counters.
                        eng.ledger.pivots_performed = 0;
                        eng.ledger.consecutive_failures = 0;
                    }
                    eng
                }
                None => {
                    let mut engine = nexus_graph::ReorientationEngine::new(prompt, criteria);
                    if let Some(mut ledger) = persisted {
                        if ledger.original_request.trim().is_empty() {
                            ledger.original_request = prompt.to_string();
                        }
                        if ledger.pivots_performed >= engine.max_auto_pivots {
                            ledger.pivots_performed = 0;
                            ledger.consecutive_failures = 0;
                        }
                        engine.ledger = ledger;
                    }
                    engines.entry(session_id.clone()).or_insert(engine)
                }
            };
            (
                eng.ledger.touched_paths.iter().cloned().collect::<Vec<_>>(),
                eng.ledger.clone(),
            )
        };
        // Persist initial/re-anchored ledger asynchronously so turn-start SQLite fsync never
        // stalls time-to-first-LLM-request; subsequent tool steps durably await persistence.
        let hub_bg = self.clone();
        let sid_bg = session_id.clone();
        tokio::spawn(async move {
            hub_bg
                .persist_reorientation_ledger(&sid_bg, &ledger_snapshot)
                .await;
        });

        let pinned_constraints = self.pinned_constraints(&session_id);
        let compacted_through = self
            .compaction_state(&session_id)
            .compacted_through_ledger_seq;
        let mut history = self.session_history(&session_id, true);
        let active_paths =
            extract_active_paths(prompt, &history, workspace_root, &reorient_touched);

        let proactive = memory
            .assemble_proactive_context(
                Some(&summary.project_id),
                Some(workspace_root),
                prompt,
                &active_paths,
                now_epoch_ms(),
            )
            .await
            .ok();
        let session_hits: Vec<_> = memory
            .search_session(&session_id, prompt, 3)
            .unwrap_or_default()
            .into_iter()
            .filter(|h| h.ledger_seq > compacted_through)
            .collect();
        let tier1_dir = self.lazy_tools.lock().tier1_directory_prompt().to_string();
        let mode = self.session_permission_mode(&session_id, cfg_view);
        let mut base = build_agent_system_prompt(
            workspace_root,
            &tier1_dir,
            "",
            &session_hits,
            route,
            rwi_status,
        );
        base.push_str(&format!(
            "\n\n[Permission Mode]\nThis session runs in `{}` mode.{}",
            serde_json::to_value(mode)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            match mode {
                nexus_types::PermissionMode::Plan =>
                    " Read-only: do not attempt file writes or mutating commands; call `propose_plan` with a structured plan and wait for human approval.",
                nexus_types::PermissionMode::Ask =>
                    " Mutating tools pause for human approval.",
                nexus_types::PermissionMode::AutoEdit =>
                    " File edits auto-apply (staged for one-click rollback); shell commands need approval.",
                nexus_types::PermissionMode::FullAccess =>
                    " Unsandboxed full workspace and host access enabled; commands and edits run autonomously subject only to L2 Trust Anchor protection.",
            }
        ));
        let memory_block = proactive
            .as_ref()
            .map(|b| b.rendered_prompt())
            .unwrap_or_default();

        let mut sections =
            self.build_turn_sections(summary, workspace_root, &base, &memory_block, options);

        // Stage 2 pre-flight: auto-compact near the context limit (keeps the last 2 raw turns).
        {
            let (_, _, window) = self.session_model(&session_id);
            let mut tools = self.active_tools_for_session(&session_id);
            merge_v3_kernel_tools(&mut tools);
            let mut probe = vec![CanonicalMessageIR::system_text(sections.render())];
            probe.extend(history.iter().cloned());
            let used = estimate_messages_tokens(&probe)
                + estimate_tools_tokens(&tools)
                + reserved_output_headroom(window);
            let pct = used as f64 / window.max(1) as f64 * 100.0;
            let threshold = f64::from(
                self.compute_breakdown(&session_id, &sections, &[], &[])
                    .compaction_threshold_pct,
            );
            if pct >= threshold
                && !history.is_empty()
                && self
                    .compact_session(sessions, &session_id, None, 2, "auto")
                    .await
                    .is_ok()
            {
                sections = self.build_turn_sections(
                    summary,
                    workspace_root,
                    &base,
                    &memory_block,
                    options,
                );
                history = self.session_history(&session_id, true);
            }
        }

        let mut messages = Vec::with_capacity(history.len() + 2);
        let mut system_message = CanonicalMessageIR::system_text(sections.render());
        if let Some(CanonicalContentPart::Text { cache_control, .. }) =
            system_message.parts.first_mut()
        {
            *cache_control = Some(CacheControl::ephemeral());
        }
        messages.push(system_message);
        messages.extend(history);
        let turn_zero_prompt = format!("{}\n\n{}", build_environment_context(workspace_root), prompt);
        messages.push(build_user_message(
            &turn_zero_prompt,
            &options.attachments,
            workspace_root,
        ));
        ctx.lock().await.messages = messages;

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

        let mut first_state = {
            let mut s = GraphState::new(session_id.clone(), pinned_constraints.clone());
            s.state_rev = summary.state_rev;
            s.items.push(GraphTurnItem::UserPrompt {
                prompt: prompt.to_string(),
            });
            Some(s)
        };
        let mut goal = self.session_goal(&session_id).filter(|g| g.active);
        let mut schema_repairs = 0u32;

        let final_text = loop {
            let graph_state = first_state.take().unwrap_or_else(|| {
                let mut s = GraphState::new(session_id.clone(), pinned_constraints.clone());
                s.state_rev = summary.state_rev;
                s
            });
            {
                let mut g = ctx.lock().await;
                g.failed = false;
                g.fatal_failure = None;
                g.final_text.clear();
            }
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
                            sessions,
                            &project_id,
                            summary.state_rev,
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

            let (mut text, checkpoint_state) = match outcome {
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
                    emit_lane_delta(actor, &session_id, summary.state_rev, "assistant", &text).await;
                    (text, None)
                }
                Err(err) => {
                    let text = if is_en {
                        format!("Agent graph failed: {err}")
                    } else {
                        format!("智能体执行图失败：{err}")
                    };
                    emit_lane_delta(actor, &session_id, summary.state_rev, "assistant", &text).await;
                    (text, None)
                }
            };

            if let Some(mut state) = checkpoint_state {
                let leftovers: Vec<GraphTurnItem> =
                    std::mem::take(&mut ctx.lock().await.graph_items);
                if !leftovers.is_empty()
                    && let Some(ref storage) = self.storage
                {
                    for item in leftovers {
                        state.items.push(item);
                    }
                    let _ = state.save_checkpoint(storage, now_epoch_ms()).await;
                }
            }
            let failed = ctx.lock().await.failed;

            // --- structured output contract (`output_schema`) with bounded repair turns ---
            if let Some(schema) = &options.output_schema
                && !failed
            {
                match validate_structured_output(&text, schema) {
                    Ok(v) => text = serde_json::to_string(&v).unwrap_or(text),
                    Err(errors) if schema_repairs < MAX_SCHEMA_REPAIRS => {
                        schema_repairs += 1;
                        let mut g = ctx.lock().await;
                        g.messages.push(CanonicalMessageIR::assistant_text(text));
                        g.messages.push(CanonicalMessageIR::user_text(format!(
                            "[Structured output validation failed — repair {schema_repairs}/{MAX_SCHEMA_REPAIRS}]\nViolations: {}\nReply again with ONLY a single JSON value conforming to the required JSON Schema:\n{schema}",
                            errors.join("; ")
                        )));
                        continue;
                    }
                    Err(errors) => {
                        text = format!(
                            "Structured output validation failed after {MAX_SCHEMA_REPAIRS} repair attempt(s): {}\n\nLast output:\n{text}",
                            errors.join("; ")
                        );
                    }
                }
            }

            // --- autonomous `/goal` verification loop ---
            if let Some(g) = goal.as_mut() {
                let still_active = self
                    .session_goal(&session_id)
                    .is_some_and(|fresh| fresh.active && fresh.goal_id == g.goal_id);
                if still_active {
                    g.current_iteration += 1;
                    let (passed, evidence) = match &g.verification_command {
                        Some(cmd) => {
                            let (ok, code, out) =
                                run_verification_command(cmd, workspace_root).await;
                            if !ok {
                                self.record_verification_command_file_observations(
                                    &session_id,
                                    cmd,
                                    workspace_root,
                                );
                            }
                            (
                                ok,
                                format!(
                                    "exit={}\n{out}",
                                    code.map_or("?".to_string(), |c| c.to_string())
                                ),
                            )
                        }
                        None => (
                            !failed,
                            "no verification command configured; turn outcome used".to_string(),
                        ),
                    };
                    g.last_evidence = Some(evidence.clone());
                    let exhausted = g.current_iteration >= g.max_iterations;
                    if passed {
                        g.achieved = true;
                        g.active = false;
                    } else if exhausted {
                        g.active = false;
                    }
                    self.save_goal(g).await;
                    let _ = actor
                        .commit_event(
                            SemanticEventPayload::GoalProgressUpdated { goal: g.clone() },
                            None,
                        )
                        .await;
                    if !passed && !exhausted {
                        let mut c = ctx.lock().await;
                        c.messages.push(CanonicalMessageIR::assistant_text(text));
                        c.messages.push(CanonicalMessageIR::user_text(format!(
                            "[Goal verification failed — iteration {}/{}]\nObjective: {}\nCommand: `{}`\n{}\nInvestigate the failure, fix it, and continue working toward the goal.",
                            g.current_iteration,
                            g.max_iterations,
                            g.objective,
                            g.verification_command.as_deref().unwrap_or("(none)"),
                            evidence
                        )));
                        continue;
                    }
                    if !passed {
                        text.push_str(&format!(
                            "\n\n[Goal not achieved after {} iteration(s); last verification evidence:]\n{}",
                            g.current_iteration, evidence
                        ));
                    }
                }
            }
            break text;
        };

        // --- transparent context accounting (`ContextBudgetUpdated`) ---
        let (tools, msgs) = {
            let g = ctx.lock().await;
            (g.tools.clone(), g.messages.clone())
        };
        let breakdown = self.compute_breakdown(&session_id, &sections, &tools, &msgs);
        self.kernel
            .v3
            .last_breakdown
            .lock()
            .insert(session_id.clone(), breakdown.clone());
        let _ = actor
            .commit_event(
                SemanticEventPayload::ContextBudgetUpdated { breakdown },
                None,
            )
            .await;
        final_text
    }

    /// Scans a failed `/goal` `verification_command` for tokens referencing existing files and
    /// records their current on-disk BLAKE3 hashes in `observation_ledger` since the verifier just
    /// inspected them.
    fn record_verification_command_file_observations(
        &self,
        session_id: &SessionId,
        cmd: &str,
        workspace_root: &Path,
    ) {
        let mut tokens = Vec::new();
        let mut cur = String::new();
        let mut quote: Option<char> = None;
        for ch in cmd.chars() {
            match quote {
                Some(q) if ch == q => quote = None,
                Some(_) => cur.push(ch),
                None if ch == '\'' || ch == '"' => quote = Some(ch),
                None if ch.is_whitespace() => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                }
                None => cur.push(ch),
            }
        }
        if !cur.is_empty() {
            tokens.push(cur);
        }

        for raw in tokens {
            let trimmed = raw.trim_matches(|c| c == '\'' || c == '"');
            if trimmed.is_empty() || trimmed.starts_with('-') {
                continue;
            }
            let p = Path::new(trimmed);
            let candidate = if p.is_absolute() {
                p.to_path_buf()
            } else {
                workspace_root.join(p)
            };
            if !candidate.is_file() {
                continue;
            }
            let canonical_path = std::fs::canonicalize(&candidate).unwrap_or(candidate);
            if let Ok(bytes) = std::fs::read(&canonical_path) {
                let hash = blake3::hash(&bytes).to_hex().to_string();
                self.kernel.v3.observation_ledger.record(
                    session_id,
                    &canonical_path,
                    hash,
                    bytes.len(),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn reason_step(
        &self,
        ctx: &Arc<AsyncMutex<TurnCtx>>,
        actor: &SessionActorHandle,
        session_id: &nexus_types::SessionId,
        sessions: &SessionManager,
        project_id: &nexus_types::ProjectId,
        turn_anchor_rev: u64,
        superstep: u64,
        offline_local_only: bool,
        is_en: bool,
    ) -> Result<ReasonStepDecision, GraphError> {
        let step_started = Instant::now();
        let step_u32 = superstep.min(u64::from(u32::MAX)) as u32;
        let reasoning_segment_id = format!("t{turn_anchor_rev}-s{superstep}-reasoning");
        let assistant_segment_id = format!("t{turn_anchor_rev}-s{superstep}-assistant");
        {
            let mut g = ctx.lock().await;
            g.usage.supersteps = g
                .usage
                .supersteps
                .max(superstep.saturating_add(1).min(u64::from(u32::MAX)) as u32);
        }
        // --- pending reorientation checkpoints / safe-pivot guidance from ReorientationEngine ---
        let reorient_guidance = self
            .kernel
            .v3
            .pending_reorientation_guidance
            .lock()
            .remove(session_id)
            .unwrap_or_default();
        if !reorient_guidance.is_empty() {
            let mut g = ctx.lock().await;
            for note in reorient_guidance {
                g.messages.push(CanonicalMessageIR::user_text(note));
            }
        }

        // --- live mid-turn steering & inline selection annotations: injected before this superstep's LLM call ---
        let steers = self.drain_steers(session_id);
        if !steers.is_empty() {
            {
                let mut g = ctx.lock().await;
                for s in &steers {
                    let is_inline_annotation = s.guidance.starts_with("[用户划词批注]")
                        || s.guidance.starts_with("[User Annotation]")
                        || s.guidance.starts_with("[Selection Annotation]");
                    let framed = if is_inline_annotation {
                        format!(
                            "[User inline annotation — non-interrupting BTW note for this next model request; do NOT cancel or restart your task, simply incorporate this adjustment into your upcoming steps and response]\n{}",
                            s.guidance
                        )
                    } else {
                        format!(
                            "[Live steering from the user — priority weight {:.1}; follow it immediately and adjust your current plan]\n{}",
                            s.weight, s.guidance
                        )
                    };
                    g.messages.push(CanonicalMessageIR::user_text(framed));
                }
            }
            for s in steers {
                let _ = actor
                    .commit_event(
                        SemanticEventPayload::TurnSteered {
                            guidance: s.guidance,
                            weight: s.weight,
                            steered_by: s.steered_by,
                        },
                        None,
                    )
                    .await;
            }
        }

        let mut tools: Vec<CanonicalToolSpec> = self.active_tools_for_session(session_id);
        merge_v3_kernel_tools(&mut tools);
        // When `DriftAction::StopAndAskUser` tripped `reorientation_stop_gate`, strip all
        // autonomous tools from the next model request so it must either ask the user or stop.
        if self
            .kernel
            .v3
            .reorientation_stop_gate
            .lock()
            .contains(session_id)
        {
            tools.retain(|t| t.name == TOOL_ASK_USER_QUESTION);
        }
        let model_override = self.model_override(session_id);
        let (_, active_family, window) = self.session_model(session_id);

        let (messages, tripped, needs_mid_turn_compaction) = {
            let mut g = ctx.lock().await;
            g.partial_text.clear();
            g.tools = tools.clone();
            // Always strip foreign reasoning unconditionally so mid-turn failover and model
            // switches never replay incompatible thinking/signature blocks.
            let _ = (
                super::v3_context::strip_foreign_reasoning,
                super::v3_context::repair_dangling_tool_calls,
            );
            nexus_providers::strip_foreign_reasoning(&mut g.messages, &active_family);
            if superstep >= (MAX_AGENT_TOOL_ITERATIONS as u64).saturating_sub(1) {
                g.messages.push(CanonicalMessageIR::user_text(
                    "[Final step of this turn] Do not call more tools. Summarize all completed work, exact evidence, and any remaining next steps directly in your final response.",
                ));
            }
            // Stage 1: observation masking (zero LLM calls) above 75% utilization.
            let headroom = reserved_output_headroom(window);
            let used = estimate_messages_tokens(&g.messages) + estimate_tools_tokens(&tools);
            if (used + headroom) as f64 / window.max(1) as f64 * 100.0
                >= f64::from(STAGE1_MASK_THRESHOLD_PCT)
            {
                mask_stale_observations(&mut g.messages);
            }
            let todo_context = self
                .session_todos(session_id)
                .into_iter()
                .filter(|todo| matches!(todo.status, TodoStepStatus::InProgress | TodoStepStatus::Pending))
                .map(|todo| format!("- {:?}: {}", todo.status, todo.title))
                .collect::<Vec<_>>()
                .join("\n");
            if !todo_context.is_empty() && todo_context != g.active_todos_context {
                g.messages.push(CanonicalMessageIR::user_text(format!(
                    "[Active todos — keep these current during this turn]\n{todo_context}"
                )));
                g.active_todos_context = todo_context;
            }
            let post_mask_pressure = (estimate_messages_tokens(&g.messages)
                + estimate_tools_tokens(&tools)
                + headroom) as f64
                / window.max(1) as f64
                * 100.0;
            let needs_mid_turn_compaction = post_mask_pressure >= 80.0 && !g.mid_turn_compacted;
            if needs_mid_turn_compaction {
                g.mid_turn_compacted = true;
            }
            // Stage 3: pre-flight overflow guard.
            let usable = window
                .saturating_sub(headroom)
                .saturating_sub(estimate_tools_tokens(&tools));
            enforce_overflow_guard(&mut g.messages, usable);
            (g.messages.clone(), g.breaker_tripped.clone(), needs_mid_turn_compaction)
        };
        if needs_mid_turn_compaction {
            // The durable compaction call is guarded by the per-turn flag above; this branch is
            // intentionally best-effort so a provider request is never blocked by storage.
            let _ = self.compact_session(sessions, session_id, None, 2, "mid_turn_stage_2").await;
        }
        if let Some(reason) = tripped {
            let text = if is_en {
                format!(
                    "Stopped: the same tool failure repeated and tripped the circuit breaker ({reason})."
                )
            } else {
                format!("已停止：同一工具错误重复出现，触发熔断（{reason}）。")
            };
            emit_lane_delta_segmented(actor, session_id, turn_anchor_rev, Some(step_u32), Some(&assistant_segment_id), "assistant", &text).await;
            let mut g = ctx.lock().await;
            g.failed = true;
            g.final_text = text.clone();
            return Ok(ReasonStepDecision::Complete { response: text });
        }

        let prompt_tokens_estimate = estimate_messages_tokens(&messages);
        let session_budget = { self.kernel.v3.budgets.lock().get(session_id).cloned() };
        if let Some(budget) = session_budget {
            let spent = self
                .kernel
                .v3
                .costs
                .lock()
                .get(session_id)
                .map(|c| {
                    c.total_input_tokens
                        + c.total_output_tokens
                        + c.total_cache_read_tokens
                        + c.total_cache_creation_tokens
                })
                .unwrap_or(0);
            let projected = spent.saturating_add(prompt_tokens_estimate);
            let spent_usd = self
                .kernel
                .v3
                .costs
                .lock()
                .get(session_id)
                .map(|c| c.estimated_cost_usd)
                .unwrap_or(0.0);
            if budget.max_tokens.is_some_and(|cap| projected > cap)
                || budget
                    .max_cost_usd
                    .is_some_and(|cap| spent_usd + prompt_tokens_estimate as f64 * 0.00001 > cap)
            {
                let text =
                    "ERR_SESSION_BUDGET_EXCEEDED: projected session spend exceeds the hard cap"
                        .to_string();
                let mut g = ctx.lock().await;
                g.failed = true;
                g.final_text = text.clone();
                emit_lane_delta_segmented(actor, session_id, turn_anchor_rev, Some(step_u32), Some(&assistant_segment_id), "assistant", &text).await;
                return Ok(ReasonStepDecision::Complete { response: text });
            }
        }
        let runtime_options = super::v4_control_plane::options_for(self, session_id);
        let req = CanonicalRequest {
            session_id: Some(session_id.clone()),
            project_id: Some(project_id.clone()),
            role: ModelRole::SessionPrimary,
            messages,
            tools,
            max_output_tokens: None,
            temperature: runtime_options.as_ref().and_then(|o| o.temperature),
            reasoning_effort: runtime_options
                .as_ref()
                .and_then(|o| o.reasoning_effort.clone())
                .or_else(|| {
                    model_override
                        .as_ref()
                        .and_then(|o| o.reasoning_effort.clone())
                }),
            service_tier: runtime_options
                .as_ref()
                .and_then(|o| o.service_tier.clone()),
            verbosity: runtime_options.as_ref().and_then(|o| o.verbosity.clone()),
            thinking_budget_tokens: runtime_options
                .as_ref()
                .and_then(|o| o.thinking_budget_tokens),
            offline_local_only,
            primary_model_family: model_override.as_ref().map(|o| o.provider_family.clone()),
        };

        let routing_view = self.vault.redacted_config_view().unwrap_or_else(|_| serde_json::json!({}));
        let preferred_provider_id = model_override.as_ref().and_then(|override_model| {
            self.register_session_magpie_provider(&routing_view, &override_model.model_id)
        });
        let router = self.router();
        let stall_policy = self.kernel.v3.sse_policies.lock().get(session_id).cloned();
        let mut retry_count = 0u32;
        let mut stream_retry_count = 0u8;
        let (assistant_msg, finish_reason) = loop {
            let model_started = Instant::now();
            let mut first_chunk_ms = None;
            let mut routed = match router
                .route_stream_with_preferred_provider(req.clone(), preferred_provider_id.as_deref())
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    let text = if is_en {
                        format!("Provider routing failed on step {superstep}: {err}")
                    } else {
                        format!("第 {superstep} 步模型路由调用失败：{err}")
                    };
                    emit_lane_delta_segmented(actor, session_id, turn_anchor_rev, Some(step_u32), Some(&assistant_segment_id), "assistant", &text).await;
                    let mut g = ctx.lock().await;
                    g.failed = true;
                    g.fatal_failure = Some(("ERR_PROVIDER_ROUTING".to_string(), err.to_string()));
                    g.final_text = text.clone();
                    return Ok(ReasonStepDecision::Complete { response: text });
                }
            };
            let mut acc = StreamAccumulator::new();
            let mut stream_err: Option<ProviderError> = None;
            let mut stalled = false;
            let mut saw_text_or_tool = false;
            let stream_stall_timeout = stall_policy
                .as_ref()
                .map(|policy| {
                    if policy.idle_timeout_ms > 0 {
                        Duration::from_millis(policy.idle_timeout_ms)
                    } else {
                        DEFAULT_UPSTREAM_STREAM_STALL_TIMEOUT
                    }
                })
                .unwrap_or(DEFAULT_UPSTREAM_STREAM_STALL_TIMEOUT);
            loop {
                let next = match next_with_stall_timeout(
                    routed.next_chunk(),
                    stream_stall_timeout,
                )
                .await
                {
                    Ok(v) => v,
                    Err(err) => {
                        stalled = true;
                        stream_err = Some(err);
                        let _ = actor
                            .commit_event(
                                SemanticEventPayload::StreamStalled {
                                    idle_ms: stream_stall_timeout.as_millis() as u64,
                                },
                                None,
                            )
                            .await;
                        break;
                    }
                };
                let Some(chunk_res) = next else {
                    break;
                };
                match chunk_res {
                    Ok(chunk) => {
                        let carries_output = match &chunk {
                            CanonicalStreamChunk::TextDelta { text, .. }
                            | CanonicalStreamChunk::ReasoningDelta { text, .. } => !text.is_empty(),
                            CanonicalStreamChunk::ToolCallStart { .. } => true,
                            CanonicalStreamChunk::ToolCallArgumentsDelta { arguments_delta, .. } => !arguments_delta.is_empty(),
                            _ => false,
                        };
                        saw_text_or_tool |= matches!(
                            &chunk,
                            CanonicalStreamChunk::TextDelta { text, .. } if !text.is_empty()
                        ) || matches!(&chunk, CanonicalStreamChunk::ToolCallStart { .. })
                            || matches!(
                                &chunk,
                                CanonicalStreamChunk::ToolCallArgumentsDelta {
                                    arguments_delta, ..
                                } if !arguments_delta.is_empty()
                            );
                        if first_chunk_ms.is_none() && carries_output {
                            first_chunk_ms = Some((model_started.elapsed().as_millis() as u64).max(1));
                        }
                        match &chunk {
                            CanonicalStreamChunk::ReasoningDelta { text, .. }
                                if !text.is_empty() =>
                            {
                                emit_lane_delta_segmented(actor, session_id, turn_anchor_rev, Some(step_u32), Some(&reasoning_segment_id), "reasoning", text).await
                            }
                            CanonicalStreamChunk::TextDelta { text, .. } if !text.is_empty() => {
                                ctx.lock().await.partial_text.push_str(text);
                                emit_lane_delta_segmented(actor, session_id, turn_anchor_rev, Some(step_u32), Some(&assistant_segment_id), "assistant", text).await;
                            }
                            _ => {}
                        }
                        acc.push(chunk);
                    }
                    Err(err) => {
                        stream_err = Some(err);
                        break;
                    }
                }
            }
            {
                let mut g = ctx.lock().await;
                g.usage.llm_duration_ms = g.usage.llm_duration_ms
                    .saturating_add((model_started.elapsed().as_millis() as u64).max(1));
                if g.usage.ttft_ms == 0 {
                    g.usage.ttft_ms = first_chunk_ms.unwrap_or_default();
                }
            }
            let effective_stall_retries = stall_policy
                .as_ref()
                .map(|p| p.max_retries)
                .unwrap_or(1);
            let allow_stall_retry = stall_policy.is_some() || !saw_text_or_tool;
            if stalled && allow_stall_retry && retry_count < effective_stall_retries {
                retry_count += 1;
                ctx.lock().await.partial_text.clear();
                continue;
            }
            if stream_err.is_some() && !stalled && !saw_text_or_tool && stream_retry_count < 2 {
                let delay_ms = if stream_retry_count == 0 { 300 } else { 800 };
                stream_retry_count += 1;
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                ctx.lock().await.partial_text.clear();
                continue;
            }
            if stalled || stream_err.is_some() {
                let raw_detail = stream_err.map_or_else(
                    || {
                        format!(
                            "idle stream exceeded {}ms after {} retries",
                            stream_stall_timeout.as_millis(),
                            retry_count
                        )
                    },
                    |err| err.to_string(),
                );
                let detail = bounded_preview(&raw_detail, 1_024);
                let text = if is_en {
                    format!("Model stream interrupted: {detail}")
                } else {
                    format!("模型流式响应中断：{detail}")
                };
                emit_lane_delta_segmented(actor, session_id, turn_anchor_rev, Some(step_u32), Some(&assistant_segment_id), "assistant", &text).await;
                let mut g = ctx.lock().await;
                g.failed = true;
                g.fatal_failure = Some(("ERR_PROVIDER_STREAM".to_string(), detail.clone()));
                g.final_text = text.clone();
                return Ok(ReasonStepDecision::Complete { response: text });
            }
            let (assistant_msg, usage, finish_reason) = acc.finish();
            self.record_provider_usage(session_id, &routed.model_id, &routed.model_family, &usage)
                .await;
            let (pi, po, pc) = super::v3_context::model_price_per_mtok(&routed.model_id);
            let mut g = ctx.lock().await;
            g.usage.input_tokens = g.usage.input_tokens.saturating_add(usage.input_tokens);
            g.usage.output_tokens = g.usage.output_tokens.saturating_add(usage.output_tokens);
            g.usage.cache_read_tokens = g.usage.cache_read_tokens.saturating_add(usage.cache_read_tokens);
            g.usage.cached_tokens = g.usage.cached_tokens.saturating_add(usage.cache_read_tokens);
            g.usage.cache_creation_tokens = g.usage.cache_creation_tokens.saturating_add(usage.cache_write_tokens);
            g.usage.cache_write_tokens = g.usage.cache_write_tokens.saturating_add(usage.cache_write_tokens);
            g.usage.estimated_cost_usd += (usage.input_tokens as f64 * pi
                + usage.output_tokens as f64 * po
                + usage.cache_read_tokens as f64 * pc
                + usage.cache_write_tokens as f64 * pi * 1.25) / 1_000_000.0;
            g.usage.model_id = routed.model_id.clone();
            drop(g);
            break (assistant_msg, finish_reason);
        };
        let reasoning = assistant_msg.display_reasoning_blocks().join("\n");
        let assistant_text = assistant_msg.plain_text();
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
        let truncated_tool_call = matches!(finish_reason, Some(FinishReason::MaxTokens))
            && calls.iter().any(|call| serde_json::from_str::<Value>(&call.arguments_json)
                .map(|value| !value.is_object()).unwrap_or(true));

        let mut g = ctx.lock().await;
        if matches!(finish_reason, Some(FinishReason::ContentFilter)) {
            let diagnostic = if is_en { "The provider stopped this turn because the response was blocked by its content filter. Rephrase the request or remove the blocked content and try again." } else { "提供商因内容安全过滤器拦截而停止本轮响应。请改写请求或移除被拦截内容后重试。" };
            g.failed = true;
            g.fatal_failure = Some(("ERR_PROVIDER_CONTENT_FILTER".into(), diagnostic.into()));
            g.final_text = diagnostic.into();
            return Ok(ReasonStepDecision::Complete { response: diagnostic.into() });
        }
        if truncated_tool_call {
            if g.auto_continuations < MAX_AUTO_CONTINUATIONS {
                g.auto_continuations = g.auto_continuations.saturating_add(1);
                // Strip incomplete ToolCall parts so the next superstep never sends an unanswered
                // tool_use/tool_calls block (guaranteed HTTP 400 on Anthropic/OpenAI/DeepSeek).
                g.messages.push(sanitize_truncated_tool_call_message(&assistant_msg));
                g.messages.push(CanonicalMessageIR::user_text("Your previous tool call was cut off by the output token limit and its arguments are incomplete. Do not execute it. Emit a smaller, complete tool call with valid JSON arguments, or provide a final answer if no tool is needed."));
                return Ok(ReasonStepDecision::Act { thought: String::new(), action_plan: "truncated_tool_call_recovery".into() });
            }
            let diagnostic = if is_en { "The provider exhausted its output limit while emitting a tool call; the incomplete JSON call was not executed. Retry with a smaller complete call." } else { "提供商在输出工具调用时耗尽令牌预算；不完整的 JSON 工具调用未执行。请用更小且完整的调用重试。" };
            g.failed = true;
            g.fatal_failure = Some(("ERR_TRUNCATED_TOOL_CALL".into(), diagnostic.into()));
            g.final_text = diagnostic.into();
            return Ok(ReasonStepDecision::Complete { response: diagnostic.into() });
        }
        if calls.is_empty() {
            let text = assistant_msg.plain_text();
            let ends_with_question = text
                .trim_end()
                .chars()
                .last()
                .is_some_and(|c| c == '?' || c == '？');
            let awaiting_plan_approval = self.session_plan_awaiting_approval(session_id);
            let unfinished_todos: Vec<String> = if !ends_with_question && !awaiting_plan_approval
            {
                self.session_todos(session_id)
                    .into_iter()
                    .filter(|todo| matches!(todo.status, TodoStepStatus::InProgress | TodoStepStatus::Pending))
                    .map(|todo| {
                        let status = match todo.status {
                            TodoStepStatus::InProgress => "in_progress",
                            TodoStepStatus::Pending => "pending",
                            _ => unreachable!(),
                        };
                        format!("[{status}] {}", todo.title)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let stop_gated = self
                .kernel
                .v3
                .reorientation_stop_gate
                .lock()
                .contains(session_id);
            let reorient_allows_todo_nudge = !stop_gated
                && self
                    .kernel
                    .v3
                    .reorientation
                    .lock()
                    .get(session_id)
                    .map(nexus_graph::ReorientationEngine::allow_todo_nudge)
                    .unwrap_or(true);
            let todo_nudge = !unfinished_todos.is_empty()
                && reorient_allows_todo_nudge
                && g.auto_continuations < MAX_AUTO_CONTINUATIONS;
            let narration_nudge = !stop_gated
                && !ends_with_question
                && !awaiting_plan_approval
                && is_narration_only_premature_stop(&text)
                && g.auto_continuations < MAX_AUTO_CONTINUATIONS;
            let empty_tool_calls = matches!(finish_reason, Some(FinishReason::ToolCalls));
            let nudge = if matches!(finish_reason, Some(FinishReason::MaxTokens))
                && g.auto_continuations < MAX_AUTO_CONTINUATIONS
            {
                Some("Your last response hit the output token limit. Continue directly from where you stopped without apologizing or repeating.".to_string())
            } else if empty_tool_calls && g.auto_continuations < MAX_AUTO_CONTINUATIONS {
                Some("The provider reported tool calls but emitted none. Recover by emitting the complete required tool call(s), or finish with a direct answer if no tool is needed.".to_string())
            } else if text.trim().is_empty() && g.auto_continuations < MAX_AUTO_CONTINUATIONS {
                Some("You finished tool calls without outputting a final response. Please continue and either take the next required tool action or provide your complete answer.".to_string())
            } else if todo_nudge {
                Some(format!(
                    "Unfinished todos remain: {}. Finish them or update todo_write (using canonical `status`) before concluding.",
                    unfinished_todos.join(", ")
                ))
            } else if narration_nudge {
                Some("You narrated your next action without emitting any tool call. Do NOT announce intent and stop — immediately invoke the required tool(s) in this step now. Only stop without tool calls when the entire task is finished and you are delivering the complete final report.".to_string())
            } else {
                None
            };
            persist_step_segments(
                actor,
                superstep,
                turn_anchor_rev,
                &reasoning,
                &assistant_text,
                step_started.elapsed().as_millis() as u64,
                nudge.is_none(),
            )
            .await;
            if let Some(nudge) = nudge {
                if !text.trim().is_empty() {
                    append_continuation_text(&mut g.final_text, &text);
                    emit_lane_delta(actor, session_id, turn_anchor_rev, "assistant", "\n\n")
                        .await;
                }
                g.auto_continuations = g.auto_continuations.saturating_add(1);
                g.messages.push(assistant_msg);
                g.messages.push(CanonicalMessageIR::user_text(nudge));
                return Ok(ReasonStepDecision::Act {
                    thought: String::new(),
                    action_plan: "continuation_nudge".to_string(),
                });
            }
            if empty_tool_calls || text.trim().is_empty() || (!unfinished_todos.is_empty() && is_narration_only_premature_stop(&text)) {
                let diagnostic = if empty_tool_calls { "The provider reported tool calls but emitted no executable calls; the turn failed after recovery attempts were exhausted." } else { "The provider returned an empty or unfinished response after recovery attempts were exhausted. No false-success completion was recorded." };
                g.failed = true;
                g.fatal_failure = Some(("ERR_INCOMPLETE_PROVIDER_RESPONSE".into(), diagnostic.into()));
                g.final_text = diagnostic.into();
                return Ok(ReasonStepDecision::Complete { response: diagnostic.into() });
            }
            let response = if g.final_text.is_empty() {
                text.clone()
            } else {
                append_continuation_text(&mut g.final_text, &text);
                g.final_text.clone()
            };
            if g.final_text.is_empty() {
                g.final_text = response.clone();
            }
            return Ok(ReasonStepDecision::Complete { response });
        }
        let plan = calls
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        g.messages.push(assistant_msg);
        g.pending_calls = calls;
        persist_step_segments(
            actor,
            superstep,
            turn_anchor_rev,
            &reasoning,
            &assistant_text,
            step_started.elapsed().as_millis() as u64,
            false,
        )
        .await;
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
        let tool_started = Instant::now();
        let attempt = superstep as u32;
        let calls: Vec<PendingCall> = std::mem::take(&mut ctx.lock().await.pending_calls);
        let total = calls.len();
        if total > 0 {
            ctx.lock().await.turn_had_tool_calls = true;
        }
        let mut results: Vec<Option<(String, bool)>> = (0..total).map(|_| None).collect();
        ctx.lock().await.inflight_calls = calls
            .iter()
            .map(|c| (c.call_id.clone(), c.name.clone()))
            .collect();
        for c in &calls {
            self.note_tool_used(&exec.summary.session_id, &c.name);
        }
        {
            let mut g = ctx.lock().await;
            g.usage.tool_calls_count = g.usage.tool_calls_count.saturating_add(total as u32);
        }
        let repeated = {
            let mut g = ctx.lock().await;
            let mut found = false;
            for c in &calls {
                if matches!(c.name.as_str(), "pty_poll" | "pty_list") {
                    continue;
                }
                let key = format!("{}:{}", c.name, c.arguments_json);
                let n = g.repeated_calls.entry(key).or_default();
                *n += 1;
                found |= *n >= 3;
            }
            if found && !g.observer_notified {
                g.observer_notified = true;
                true
            } else {
                false
            }
        };
        let mut pending_observer_steer: Option<String> = None;
        if repeated {
            pending_observer_steer = Some("[Observer intervention] This tool call has repeated three times. Stop retrying it; inspect the failure and choose a different approach.".into());
            let _ = exec.actor.commit_event(SemanticEventPayload::ObserverIntervention {
                intervention: ObserverInterventionEvent {
                    stuck_class: StuckClass::RepeatedToolCall,
                    action: ObserverAction::InjectSteer,
                    detail: "the same tool call repeated three times; stop retrying and change approach".into(),
                },
            }, None).await;
        }

        // --- kernel-intercepted V3 tools (`propose_plan`, `todo_write`) ---
        for (i, c) in calls.iter().enumerate() {
            if is_v3_kernel_tool(&c.name) {
                results[i] = Some(
                    self.execute_v3_kernel_tool(exec, &c.call_id, &c.name, &c.arguments_json)
                        .await,
                );
                ctx.lock()
                    .await
                    .inflight_calls
                    .retain(|(id, _)| id != &c.call_id);
            }
        }

        // --- tool_fanout: read-only calls run concurrently via `run_parallel_fan_out` ---
        let read_only_idx: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                !is_v3_kernel_tool(&c.name)
                    && classify_tool(&c.name) == ToolMutationClass::ReadOnly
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
                    let ctx_branch = ctx.clone();
                    let call_id = calls[i].call_id.clone();
                    let name = calls[i].name.clone();
                    let args = calls[i].arguments_json.clone();
                    Box::new(move |_cancel: nexus_graph::CancellationToken| {
                        Box::pin(async move {
                            let (content, is_error) =
                                hub.execute_tool_gated(&exec, &call_id, &name, &args).await;
                            ctx_branch
                                .lock()
                                .await
                                .inflight_calls
                                .retain(|(id, _)| id != &call_id);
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
            .filter(|c| {
                !is_v3_kernel_tool(&c.name)
                    && classify_tool(&c.name) == ToolMutationClass::FileWrite
            })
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
            let mut snapshot_failed = false;
            if matches!(classify_tool(&call.name), ToolMutationClass::FileWrite | ToolMutationClass::PatchApply | ToolMutationClass::ShellExec) {
                let needs_snapshot = {
                    let mut state = ctx.lock().await;
                    if state.shadow_manifest_captured { false } else {
                        state.shadow_manifest_captured = true;
                        true
                    }
                };
                if needs_snapshot {
                    let sid = exec.summary.session_id.clone();
                    let root = exec.workspace_root.clone();
                    let data_dir = self.vault.vault_path().parent().unwrap_or(&root).to_path_buf();
                    let storage = self.storage.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        capture_shadow_manifest(&sid, &root, &data_dir, storage.as_ref())
                    })
                    .await;
                    if !matches!(result, Ok(Ok(()))) {
                        let mut state = ctx.lock().await;
                        state.shadow_manifest_captured = false;
                        snapshot_failed = true;
                    }
                }
            }
            let (content, is_error) = if snapshot_failed {
                ("shadow rewind snapshot failed; mutating tool was not run".to_string(), true)
            } else {
                self.execute_tool_gated(exec, &call.call_id, &call.name, &call.arguments_json).await
            };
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
            ctx.lock()
                .await
                .inflight_calls
                .retain(|(id, _)| id != &call.call_id);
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
        let mut successful_mutating_edit = false;
        let mut extracted_images_per_call: Vec<Vec<CanonicalContentPart>> =
            (0..total).map(|_| Vec::new()).collect();
        for (i, call) in calls.iter().enumerate() {
            if let Some((content, _)) = results[i].as_mut() {
                // Extract & strip multimodal image payloads BEFORE 48 KiB text truncation so
                // images > ~18 KiB are never corrupted into truncated Base64 garbage.
                let (stripped, images) = extract_and_strip_multimodal_tool_output(content);
                extracted_images_per_call[i] = images;
                *content = crate::ecosystem::bound_tool_output_for_llm(
                    &call.name,
                    &call.call_id,
                    &stripped,
                );
            }
        }
        let mut g = ctx.lock().await;
        g.inflight_calls.clear();
        if !g.partial_text.trim().is_empty() {
            let step_text = g.partial_text.trim().to_string();
            g.completed_steps_summary.push(step_text);
        }
        for message in &mut g.messages {
            for part in &mut message.parts {
                if let CanonicalContentPart::ToolResult { cache_control, .. } = part {
                    *cache_control = None;
                }
            }
        }
        let mut pending_recovery_steer: Option<String> = None;
        for (i, call) in calls.iter().enumerate() {
            let (mut content, is_error) = results[i].take().unwrap_or_else(|| {
                (
                    json!({"ok": false, "error": "tool not executed"}).to_string(),
                    true,
                )
            });
            if is_error {
                failures += 1;
                if g.breaker_tripped.is_none() {
                    let signature = diagnostic_fingerprint_input(&call.name, &call.arguments_json, &content);
                    if g.last_diagnostic_signature.as_deref() != Some(signature.as_str()) {
                        g.last_diagnostic_signature = Some(signature.clone());
                        g.distinct_failure_count = g.distinct_failure_count.saturating_add(1);
                        g.breaker.reset();
                    }
                    let breaker_result = if g.distinct_failure_count >= 12 {
                        Err(GraphError::CircuitBreakerRepeatedFailure { fingerprint: signature, occurrences: g.distinct_failure_count })
                    } else {
                        g.breaker.record_failure(&signature)
                    };
                    if let Err(e) = breaker_result {
                        if g.loop_recovery_strikes == 0 {
                            g.loop_recovery_strikes = 1;
                            g.breaker.reset();
                            pending_recovery_steer = Some(
                                "[Strategic Re-evaluation] Stop repeating the failing call. Re-read the original goal, inspect which assumption was wrong, and pivot to a genuinely different tool or strategy before continuing."
                                    .to_string(),
                            );
                        } else {
                            g.loop_recovery_strikes = g.loop_recovery_strikes.saturating_add(1);
                            g.breaker_tripped = Some(e.to_string());
                        }
                    }
                }
            } else if classify_tool(&call.name) == ToolMutationClass::FileWrite {
                successful_mutating_edit = true;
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
            let extra_images = std::mem::take(&mut extracted_images_per_call[i]);
            parts.push(CanonicalContentPart::ToolResult {
                call_id: call.call_id.clone(),
                name: Some(call.name.clone()),
                content,
                is_error,
                cache_control: if i + 1 == calls.len() {
                    Some(CacheControl::ephemeral())
                } else {
                    None
                },
            });
            parts.extend(extra_images);
        }
        if !parts.is_empty() && !calls.is_empty() {
            g.messages
                .push(CanonicalMessageIR::new(CanonicalRole::Tool, parts));
        }
        if let Some(steer) = pending_observer_steer {
            g.messages.push(CanonicalMessageIR::user_text(steer));
        }
        if let Some(steer) = pending_recovery_steer {
            g.messages.push(CanonicalMessageIR::user_text(steer));
        }
        if failures == 0 || successful_mutating_edit {
            g.breaker.reset();
            g.breaker_tripped = None;
            g.loop_recovery_strikes = 0;
            g.repeated_calls.clear();
            g.observer_notified = false;
            g.last_diagnostic_signature = None;
            g.distinct_failure_count = 0;
        }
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

        let mut g = ctx.lock().await;
        g.usage.tool_duration_ms = g.usage.tool_duration_ms
            .saturating_add((tool_started.elapsed().as_millis() as u64).max(1));

        Ok(ActStepOutput {
            summary: format!("{total} tool call(s), {failures} failed"),
            succeeded: failures == 0,
            goal_verified: failures == 0 && verify_note.is_none(),
        })
    }
}

pub(crate) fn is_narration_only_premature_stop(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() >= 220 || trimmed.contains("```") || trimmed.contains("|---|") {
        return false;
    }
    let bullet_count = trimmed.lines().filter(|line| {
        let line = line.trim_start();
        line.starts_with("- ") || line.starts_with("* ")
            || (line.chars().take_while(char::is_ascii_digit).count() > 0 && line.contains(". "))
    }).count();
    if bullet_count >= 3 { return false; }
    const ZH: &[&str] = &["我来读取", "我来查", "我来看", "我来检查", "我来核对", "我来运行", "我来执行", "我来分析", "我先", "接下来", "下面我", "现用", "现在我", "立刻", "马上", "继续", "再纠正", "并行发出", "我去", "让我", "正在读取", "正在检查", "正在核查", "先读取", "先查看", "先检查", "这就"];
    const EN: &[&str] = &["let me ", "i'll now ", "i will now ", "i'll check", "i'll read", "i'll run", "next, i", "next i'll", "next i will", "checking ", "reading ", "running ", "retrying ", "fixing ", "going to read", "going to check", "going to run"];
    let lower = trimmed.to_ascii_lowercase();
    ZH.iter().any(|phrase| trimmed.contains(phrase))
        || EN.iter().any(|phrase| lower.contains(phrase))
        || trimmed.ends_with(['：', ':', '…']) || trimmed.ends_with("...")
}

/// Persist a byte-exact snapshot of tracked workspace files without touching the user's `.git`.
#[derive(serde::Serialize, serde::Deserialize)]
struct ShadowManifestEntry { path: String, digest: String, mode: u32 }

pub(crate) fn capture_shadow_manifest(
    session_id: &SessionId,
    root: &Path,
    data_dir: &Path,
    storage: Option<&nexus_storage::SqliteStorage>,
) -> Result<(), String> {
    let output = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root)
        .output();
    let output = output.map_err(|e| e.to_string())?;
    // Non-Git workspaces have no tracked-file set; keep ordinary file edits usable there.
    if !output.status.success() { return Ok(()); }
    let dir = data_dir.join("shadow-rewind").join(session_id.as_str());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    let mut total_bytes = 0usize;
    for p in output.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let Ok(rel) = std::str::from_utf8(p) else { continue; };
        let path = root.join(rel);
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue; };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 2 * 1024 * 1024 { continue; }
        let content = std::fs::read(path).map_err(|e| e.to_string())?;
        if total_bytes.saturating_add(content.len()) > 32 * 1024 * 1024 { continue; }
        total_bytes += content.len();
        let digest = if let Some(st) = storage {
            st.shadow_rewind_put_blob(&content).map_err(|e| e.to_string())?
        } else {
            let digest = blake3::hash(&content).to_hex().to_string();
            let blob = dir.join(format!("{digest}.blob"));
            if !blob.exists() {
                let tmp_blob = dir.join(format!(".{digest}.{}.tmp", ulid::Ulid::new()));
                std::fs::write(&tmp_blob, &content).map_err(|e| e.to_string())?;
                std::fs::rename(tmp_blob, blob).map_err(|e| e.to_string())?;
            }
            digest
        };
        #[cfg(unix)] let mode = { use std::os::unix::fs::PermissionsExt; meta.permissions().mode() };
        #[cfg(not(unix))] let mode = 0;
        files.push(ShadowManifestEntry { path: rel.to_string(), digest, mode });
    }
    let path = dir.join("manifest.json");
    let tmp = dir.join(format!(".{}.{}.tmp", session_id.as_str(), ulid::Ulid::new()));
    let bytes = serde_json::to_vec(&files).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn restore_shadow_manifest(
    session_id: &SessionId,
    root: &Path,
    data_dir: &Path,
    storage: Option<&nexus_storage::SqliteStorage>,
) -> Result<Vec<String>, String> {
    let dir = data_dir
        .join("shadow-rewind")
        .join(session_id.as_str());
    let path = dir.join("manifest.json");
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let files: Vec<ShadowManifestEntry> =
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let mut restored = Vec::new();
    for entry in files {
        let target = nexus_tools::resolve_confined_path(root, &entry.path).map_err(|e| e.to_string())?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let content = match storage.and_then(|st| st.shadow_rewind_get_blob(&entry.digest).ok()) {
            Some(bytes) => bytes,
            None => {
                let blob_path = dir.join(format!("{}.blob", entry.digest));
                std::fs::read(&blob_path).map_err(|e| e.to_string())?
            }
        };
        let actual_digest = blake3::hash(&content).to_hex().to_string();
        if actual_digest != entry.digest {
            return Err(format!("shadow snapshot blob digest mismatch for {}", entry.path));
        }
        let tmp = target.with_file_name(format!(".nexus-rewind-{}.tmp", ulid::Ulid::new()));
        std::fs::write(&tmp, &content).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(entry.mode)) {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        }
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        restored.push(entry.path);
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(restored)
}

pub(crate) fn shadow_manifest_exists(session_id: &SessionId, data_dir: &Path) -> bool {
    data_dir.join("shadow-rewind").join(session_id.as_str()).join("manifest.json").is_file()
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

/// Extracts workspace-relative active file/directory paths from the current user prompt,
/// recent conversation history (text + tool call path arguments), and reorientation touched
/// paths so `MemoryEngine::assemble_proactive_context` recalls path/glob-anchored memories.
pub(crate) fn extract_active_paths(
    prompt: &str,
    history: &[CanonicalMessageIR],
    workspace_root: &Path,
    reorient_touched: &[String],
) -> Vec<String> {
    const MAX_ACTIVE_PATHS: usize = 24;
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let ws_str = workspace_root.to_string_lossy().to_string();
    let ws_canon = std::fs::canonicalize(workspace_root)
        .ok()
        .map(|p| p.to_string_lossy().to_string());

    let mut push_candidate = |raw: &str| {
        if out.len() >= MAX_ACTIVE_PATHS {
            return;
        }
        let cleaned = raw
            .trim()
            .trim_matches(|c: char| {
                matches!(
                    c,
                    '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '<' | '>'
                )
            });
        if cleaned.is_empty()
            || cleaned.starts_with("http://")
            || cleaned.starts_with("https://")
            || cleaned.starts_with("mailto:")
            || cleaned.contains("://")
        {
            return;
        }
        // Strip trailing `:line` / `:line:col` / `#L12` anchors.
        let no_anchor = cleaned
            .split('#')
            .next()
            .unwrap_or(cleaned)
            .split(':')
            .next()
            .unwrap_or(cleaned)
            .trim_end_matches('.');
        if no_anchor.is_empty() {
            return;
        }
        let normalized = if let Some(rel) = no_anchor
            .strip_prefix(&ws_str)
            .or_else(|| ws_canon.as_deref().and_then(|c| no_anchor.strip_prefix(c)))
        {
            rel.trim_start_matches('/')
        } else {
            no_anchor.trim_start_matches("./")
        };
        if normalized.is_empty() || normalized == "." || normalized == "/" {
            return;
        }
        let looks_like_path = normalized.contains('/')
            || [
                ".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".go", ".md", ".toml", ".json",
                ".yaml", ".yml", ".sql", ".sh", ".css", ".html", ".swift", ".c", ".h", ".cpp",
                ".java", ".kt", ".rb", ".txt",
            ]
            .iter()
            .any(|ext| normalized.ends_with(ext));
        if !looks_like_path {
            return;
        }
        if seen.insert(normalized.to_string()) {
            out.push(normalized.to_string());
        }
    };

    for token in prompt.split_whitespace() {
        push_candidate(token);
    }
    for p in reorient_touched {
        push_candidate(p);
    }
    let recent_start = history.len().saturating_sub(6);
    for msg in &history[recent_start..] {
        for part in &msg.parts {
            match part {
                CanonicalContentPart::Text { text, .. } => {
                    for token in text.split_whitespace().take(128) {
                        push_candidate(token);
                    }
                }
                CanonicalContentPart::ToolCall { arguments_json, .. } => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(arguments_json) {
                        for key in ["path", "file_path", "root", "cwd"] {
                            if let Some(s) = v.get(key).and_then(serde_json::Value::as_str) {
                                push_candidate(s);
                            }
                        }
                        if let Some(muts) = v.get("mutations").and_then(serde_json::Value::as_array)
                        {
                            for m in muts {
                                if let Some(s) = m.get("path").and_then(serde_json::Value::as_str) {
                                    push_candidate(s);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{append_continuation_text, is_narration_only_premature_stop, next_with_stall_timeout};
    use std::time::Duration;

    #[test]
    fn max_tokens_continuation_accumulates_without_overwriting() {
        let mut text = String::from("partial-");
        append_continuation_text(&mut text, "continued");
        append_continuation_text(&mut text, "-final");
        assert_eq!(text, "partial-\n\ncontinued\n\n-final");
    }

    #[test]
    fn repair_narration_is_not_treated_as_a_final_answer() {
        assert!(is_narration_only_premature_stop("Fixing the test now."));
        assert!(is_narration_only_premature_stop("Retrying with updated arguments."));
    }

    #[tokio::test]
    async fn stalled_stream_returns_retryable_transport_error() {
        let error = next_with_stall_timeout(std::future::pending::<()>(), Duration::from_millis(5))
            .await
            .unwrap_err();
        assert!(matches!(error, nexus_providers::ProviderError::Transport(message) if message.contains("upstream LLM stream stalled after 5ms")));
    }

    #[test]
    fn truncated_tool_call_recovery_strips_orphaned_tool_calls() {
        use nexus_providers::{CanonicalContentPart, CanonicalMessageIR, CanonicalRole};
        let msg = CanonicalMessageIR::new(
            CanonicalRole::Assistant,
            vec![
                CanonicalContentPart::Text {
                    text: "Editing file".into(),
                    cache_control: None,
                },
                CanonicalContentPart::ToolCall {
                    call_id: "call_trunc".into(),
                    name: "fs_edit".into(),
                    arguments_json: "{\"path\":\"a.rs\",\"content\":\"cut off".into(),
                },
            ],
        );
        let sanitized = super::sanitize_truncated_tool_call_message(&msg);
        assert!(
            !sanitized
                .parts
                .iter()
                .any(|p| matches!(p, CanonicalContentPart::ToolCall { .. })),
            "sanitized recovery message must never contain an unanswered ToolCall"
        );
        assert!(sanitized.plain_text().contains("truncated"));
    }

    #[test]
    fn large_tool_image_over_18kb_is_extracted_losslessly_before_48kb_truncation() {
        use super::{base64_encode, extract_and_strip_multimodal_tool_output};
        use nexus_providers::CanonicalContentPart;
        // Construct a real valid >24 KiB PNG (large enough that 2x base64 JSON exceeds 48 KiB!)
        // Minimal valid 1x1 PNG padded with a valid tEXt ancillary chunk before IEND (~28 KiB raw -> ~74 KiB 2x base64 JSON).
        let base_png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG sig
            0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R', // IHDR
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
            0x15, 0xC4, 0x89,
            0x00, 0x00, 0x00, 0x0D, b'I', b'D', b'A', b'T', // IDAT (valid 1x1 RGBA)
            0x78, 0xDA, 0x63, 0xFC, 0xCF, 0xC0, 0x50, 0x0F, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84,
            0xA9, 0x8C, 0x21,
        ];
        // Build a valid tEXt chunk with 26 KiB of data + valid CRC32
        let mut png = base_png.to_vec();
        let mut text_data = b"Comment\0".to_vec();
        text_data.resize(26 * 1024, b'A');
        png.extend_from_slice(&(text_data.len() as u32).to_be_bytes());
        let crc_start = png.len();
        png.extend_from_slice(b"tEXt");
        png.extend_from_slice(&text_data);
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in &png[crc_start..] {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        crc ^= 0xFFFF_FFFF;
        png.extend_from_slice(&crc.to_be_bytes());
        png.extend_from_slice(&[
            0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ]);

        let b64 = base64_encode(&png);
        let payload = serde_json::json!({
            "kind": "verified_media",
            "mime_type": "image/png",
            "base64_data": b64,
            "__nexus_image_parts": [{
                "media_type": "image/png",
                "base64_or_url": b64,
                "is_url": false
            }]
        })
        .to_string();
        assert!(payload.len() > 64 * 1024, "test payload must exceed 48 KiB truncation limit");

        let (stripped, images) = extract_and_strip_multimodal_tool_output(&payload);
        assert_eq!(images.len(), 1, "image > 18 KiB must be extracted losslessly before truncation");
        assert!(stripped.len() < 1024, "stripped JSON text must omit bulky base64");
        assert!(!stripped.contains("__nexus_image_parts"));
        assert!(matches!(
            &images[0],
            CanonicalContentPart::Image { media_type, base64_or_url, is_url: false }
                if media_type == "image/png" && !base64_or_url.is_empty()
        ));
    }

    #[test]
    fn build_user_message_rejects_corrupt_and_svg_images_and_normalizes_base64() {
        use super::build_user_message;
        use nexus_providers::CanonicalContentPart;
        use nexus_types::PromptAttachment;

        let tmp = tempfile::TempDir::new().unwrap();
        let svg = PromptAttachment {
            kind: "image".into(),
            name: "icon.svg".into(),
            mime_type: "image/svg+xml".into(),
            data_base64: Some(super::base64_encode(b"<svg></svg>")),
            file_path: None,
        };
        let corrupt = PromptAttachment {
            kind: "image".into(),
            name: "broken.png".into(),
            mime_type: "image/png".into(),
            data_base64: Some(super::base64_encode(b"\x89PNG\r\n\x1a\ntruncated")),
            file_path: None,
        };
        let msg = build_user_message("inspect", &[svg, corrupt], tmp.path());
        assert!(
            !msg.parts
                .iter()
                .any(|p| matches!(p, CanonicalContentPart::Image { .. })),
            "SVG and truncated PNG must never be sent as Image parts"
        );
        assert!(msg.plain_text().contains("rejected"));
    }
}

//! V3 transparent context engine for `nexusd`:
//! - layered project instructions (`~/.nexus/AGENTS.md`, workspace `NEXUS.md` / `AGENTS.md` /
//!   `CLAUDE.md`, `.nexus/rules/*.md`) with attribution in `instruction_sources`,
//! - durable weighted `SessionAnnotation`s + `pinned_constraints` injected by priority,
//! - compaction-aware ledger replay (`compacted_through_ledger_seq`, `/undo` rewinds),
//! - 7-bucket `ContextWindowBreakdown` + cumulative `SessionCostSummary`,
//! - 3-stage sliding window (Stage-1 observation masking, Stage-2 rolling compaction via
//!   `CompactSession` / auto-trigger, Stage-3 overflow guard),
//! - safe cross-family `SwitchSessionModel` and the ephemeral `/btw` side question.

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use crate::kernel::bounded_preview;
use nexus_protocol::{ClientRequest, SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_providers::{
    CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole, CanonicalToolSpec,
    ProviderError, StreamAccumulator, TokenUsage, estimate_text_tokens,
};
use nexus_session::SessionManager;
use nexus_storage::SessionDocKind;
use nexus_types::{
    AnnotationId, CallerOrigin, ContextWindowBreakdown, ModelRole, ProjectUsageRow, RewindScope,
    SessionAnnotation, SessionCostSummary, SessionId, SessionSummary, UsageDailyPoint,
    UsageLeaderboardSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) const RUNTIME_MODEL_KEY: &str = "model";
pub(crate) const RUNTIME_COST_KEY: &str = "cost";
pub(crate) const COMPACTION_KEY: &str = "current";
const DEFAULT_SESSION_MODEL: &str = "auto/deepseek-v4-pro";
const DEFAULT_COMPACTION_THRESHOLD_PCT: u8 = 80;
pub(crate) const STAGE1_MASK_THRESHOLD_PCT: f32 = 75.0;
const STAGE1_KEEP_RECENT_TOOL_MESSAGES: usize = 6;
const STAGE1_MIN_MASK_CHARS: usize = 512;
const MAX_INSTRUCTION_FILE_BYTES: usize = 16 * 1024;
const MAX_COMPACTION_TRANSCRIPT_CHARS: usize = 64 * 1024;
const COMPACTION_STREAM_STALL_TIMEOUT: Duration = Duration::from_secs(90);

async fn next_with_stall_timeout<F, T>(next: F, timeout: Duration) -> Result<T, ProviderError>
where
    F: Future<Output = T>,
{
    tokio::time::timeout(timeout, next).await.map_err(|_| {
        ProviderError::Transport(format!("compaction upstream stream stalled after {}s", timeout.as_secs()))
    })
}

/// Durable rolling compaction checkpoint (`session_compactions`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct CompactionState {
    pub epoch: u64,
    pub compacted_through_ledger_seq: u64,
    pub summary: String,
    pub tokens_before: u64,
    pub tokens_after: u64,
    pub updated_at_ms: i64,
}

/// Durable per-session model override (`SwitchSessionModel`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ModelOverride {
    pub model_id: String,
    pub provider_family: String,
    pub context_window_limit: u64,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

/// Rendered system-prompt sections, kept apart for transparent token attribution.
#[derive(Debug, Clone, Default)]
pub(crate) struct PromptSections {
    pub base: String,
    pub instructions: String,
    pub annotations: String,
    pub skills_and_memory: String,
    pub compaction: String,
    pub extra: String,
    pub instruction_sources: Vec<String>,
}

impl PromptSections {
    pub fn render(&self) -> String {
        [
            self.base.as_str(),
            self.instructions.as_str(),
            self.annotations.as_str(),
            self.skills_and_memory.as_str(),
            self.compaction.as_str(),
            self.extra.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
    }
}

// ===========================================================================================
// Model registry helpers
// ===========================================================================================

/// Provider family of a model slot id (`auto/deepseek-v4-pro` → `deepseek`).
pub(crate) fn model_family_of(model_id: &str) -> String {
    let lower = model_id.to_ascii_lowercase();
    let bare = lower.rsplit('/').next().unwrap_or(&lower);
    for fam in [
        "deepseek", "kimi", "glm", "minimax", "qwen", "step", "gpt", "llama", "mistral",
    ] {
        if bare.contains(fam) {
            return fam.to_string();
        }
    }
    bare.split(['-', '.', ':', '['])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

/// Context window registry (`128K` / `200K` / `256K` / `1M`).
pub(crate) fn context_window_for_model(model_id: &str) -> u64 {
    let lower = model_id.to_ascii_lowercase();
    if lower.contains("[1m]") {
        return 1_000_000;
    }
    if lower.starts_with("ollama/") || lower.starts_with("mlx/") {
        return 32_768;
    }
    if lower.contains("gemini-4") || lower.contains("gemini-2.5") {
        return 1_000_000;
    }
    if lower.contains("claude") || lower.contains("gemini") {
        return 200_000;
    }
    match model_family_of(model_id).as_str() {
        "deepseek" => 1_000_000,
        "kimi" => 256_000,
        "glm" => 200_000,
        "minimax" => 1_000_000,
        "gpt" => 400_000,
        _ => 128_000,
    }
}

fn civil_date_from_days(mut days: i64) -> (i64, i64, i64) {
    days += 719_468;
    let era = (if days >= 0 { days } else { days - 146_096 }) / 146_097;
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 { year += 1; }
    (year, month, day)
}

/// Deterministic, compact turn-0 workspace context. This is intentionally a user-message prefix,
/// not part of the static system prompt, so the cacheable system prefix stays byte-stable.
pub(crate) fn build_environment_context(workspace_root: &Path) -> String {
    let today = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| civil_date_from_days((d.as_secs() / 86_400) as i64))
        .unwrap_or((1970, 1, 1));
    let git_path = workspace_root.join(".git");
    let git_repo = if git_path.exists() {
        let head_path = if git_path.is_dir() {
            git_path.join("HEAD")
        } else {
            std::fs::read_to_string(&git_path)
                .ok()
                .and_then(|s| s.strip_prefix("gitdir: ").map(str::trim).map(PathBuf::from))
                .map(|p| if p.is_absolute() { p } else { workspace_root.join(p) })
                .map(|p| p.join("HEAD"))
                .unwrap_or_else(|| git_path.join("HEAD"))
        };
        let branch = std::fs::read_to_string(head_path)
            .ok()
            .and_then(|head| head.trim().strip_prefix("ref: refs/heads/").map(str::to_string))
            .unwrap_or_else(|| "detached/unknown".to_string());
        format!("present, branch={branch}")
    } else {
        "absent".to_string()
    };
    let mut entries = std::fs::read_dir(workspace_root)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| !matches!(name.as_str(), ".git" | "node_modules" | "target"))
        .collect::<Vec<_>>();
    entries.sort();
    entries.truncate(24);
    let mut block = format!(
        "<environment_context>\nworkspace_root: {}\nplatform: {}-{}\ntoday_date: {:04}-{:02}-{:02}\ngit_repo: {}\ntop_level_entries: {}\nruntime_notes: macOS Seatbelt may deny setuid /bin/ps; use process_list for processes and RWI computer.discover for desktop windows.\n</environment_context>",
        workspace_root.display(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        today.0,
        today.1,
        today.2,
        git_repo,
        if entries.is_empty() { "(empty)".to_string() } else { entries.join(", ") },
    );
    if block.len() > 1_500 {
        let suffix = "\n</environment_context>";
        let mut end = 1_500usize.saturating_sub(suffix.len());
        while end > 0 && !block.is_char_boundary(end) { end -= 1; }
        block.truncate(end);
        block.push_str(suffix);
    }
    block
}

/// Safety reserve preventing hard API overflow.
pub(crate) fn reserved_output_headroom(window: u64) -> u64 {
    (window / 10).clamp(4_096, 32_768)
}

/// Rough USD price per 1M tokens: `(input, output, cache_read)`.
pub(super) fn model_price_per_mtok(model_id: &str) -> (f64, f64, f64) {
    let lower = model_id.to_ascii_lowercase();
    if lower.starts_with("ollama/") || lower.starts_with("mlx/") {
        return (0.0, 0.0, 0.0);
    }
    match model_family_of(model_id).as_str() {
        "deepseek" => (0.27, 1.10, 0.07),
        "kimi" => (0.60, 2.50, 0.15),
        "glm" => (0.60, 2.20, 0.11),
        "minimax" => (0.30, 1.20, 0.03),
        "qwen" => (0.40, 1.20, 0.08),
        _ => (1.00, 3.00, 0.10),
    }
}

/// Standard bounded prompt-cache hit ratio: `100.0 * cache_read / (input + cache_read)` in `[0.0, 100.0]`.
pub(crate) fn compute_cache_hit_pct(input_tokens: u64, cache_read_tokens: u64) -> f64 {
    let denom = input_tokens.saturating_add(cache_read_tokens);
    if denom == 0 {
        0.0
    } else {
        ((cache_read_tokens as f64 / denom as f64) * 100.0).clamp(0.0, 100.0)
    }
}

fn utc_date_from_epoch_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn top_model_of(by_model: &BTreeMap<String, u64>) -> Option<String> {
    by_model
        .iter()
        .max_by(|(ka, va), (kb, vb)| va.cmp(vb).then_with(|| kb.cmp(ka)))
        .map(|(k, _)| k.clone())
}

fn estimate_cache_savings(cache_read_tokens: u64, top_model: Option<&str>) -> f64 {
    if cache_read_tokens == 0 {
        return 0.0;
    }
    let (pi, _, pc) = model_price_per_mtok(top_model.unwrap_or("default"));
    (cache_read_tokens as f64 * (pi - pc).max(0.0)) / 1_000_000.0
}

impl NexusEcosystemHub {
    /// Aggregates cross-session SQLite cost documents into a per-project leaderboard & daily trend.
    pub(crate) fn compute_usage_leaderboard(&self, days: Option<u32>) -> UsageLeaderboardSnapshot {
        let window_days = days.unwrap_or(30).clamp(1, 365);
        let now = now_epoch_ms();
        let cutoff_ms = now.saturating_sub(window_days as i64 * 86_400_000);

        let mut daily_map: BTreeMap<String, UsageDailyPoint> = BTreeMap::new();
        let chart_days = window_days.min(90);
        for offset in (0..chart_days).rev() {
            let ts = now.saturating_sub(offset as i64 * 86_400_000);
            let date = utc_date_from_epoch_ms(ts);
            daily_map.entry(date.clone()).or_insert_with(|| UsageDailyPoint {
                date,
                ..UsageDailyPoint::default()
            });
        }

        let Some(storage) = self.storage.as_ref() else {
            return UsageLeaderboardSnapshot {
                window_days,
                daily_trend: daily_map.into_values().collect(),
                ..UsageLeaderboardSnapshot::default()
            };
        };

        let project_meta: HashMap<String, (String, String)> = storage
            .list_workspace_projects()
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.project_id.0, (p.name, p.root_path)))
            .collect();

        let rows = storage
            .list_all_session_docs_for_key(SessionDocKind::RuntimeState, RUNTIME_COST_KEY)
            .unwrap_or_default();

        let mut per_project: HashMap<String, ProjectUsageRow> = HashMap::new();
        let mut total_sessions = 0u64;
        let mut total_input_tokens = 0u64;
        let mut total_output_tokens = 0u64;
        let mut total_cache_read_tokens = 0u64;
        let mut total_cache_creation_tokens = 0u64;
        let mut estimated_cost_usd = 0.0f64;
        let mut estimated_cache_savings_usd = 0.0f64;

        for row in rows {
            if row.session_id.as_str().starts_with("__") {
                continue;
            }
            if row.updated_at_ms > 0 && row.updated_at_ms < cutoff_ms {
                continue;
            }
            let Ok(cost) = serde_json::from_value::<SessionCostSummary>(row.doc) else {
                continue;
            };
            let pid = if row.project_id.as_str().trim().is_empty() {
                "unassigned".to_string()
            } else {
                row.project_id.0
            };
            let (project_name, workspace_path) = project_meta
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| (pid.clone(), String::new()));

            let session_top_model = top_model_of(&cost.by_model_tokens);
            let session_savings =
                estimate_cache_savings(cost.total_cache_read_tokens, session_top_model.as_deref());

            total_sessions += 1;
            total_input_tokens = total_input_tokens.saturating_add(cost.total_input_tokens);
            total_output_tokens = total_output_tokens.saturating_add(cost.total_output_tokens);
            total_cache_read_tokens =
                total_cache_read_tokens.saturating_add(cost.total_cache_read_tokens);
            total_cache_creation_tokens =
                total_cache_creation_tokens.saturating_add(cost.total_cache_creation_tokens);
            estimated_cost_usd += cost.estimated_cost_usd;
            estimated_cache_savings_usd += session_savings;

            let entry = per_project
                .entry(pid.clone())
                .or_insert_with(|| ProjectUsageRow {
                    project_id: pid,
                    project_name,
                    workspace_path,
                    ..ProjectUsageRow::default()
                });
            entry.session_count += 1;
            entry.input_tokens = entry.input_tokens.saturating_add(cost.total_input_tokens);
            entry.output_tokens = entry.output_tokens.saturating_add(cost.total_output_tokens);
            entry.cache_read_tokens = entry
                .cache_read_tokens
                .saturating_add(cost.total_cache_read_tokens);
            entry.cache_creation_tokens = entry
                .cache_creation_tokens
                .saturating_add(cost.total_cache_creation_tokens);
            entry.estimated_cost_usd += cost.estimated_cost_usd;
            entry.estimated_cache_savings_usd += session_savings;
            for (model, toks) in cost.by_model_tokens {
                *entry.by_model_tokens.entry(model).or_default() += toks;
            }

            let ts = if row.updated_at_ms > 0 {
                row.updated_at_ms
            } else {
                now
            };
            let date = utc_date_from_epoch_ms(ts);
            let day = daily_map.entry(date.clone()).or_insert_with(|| UsageDailyPoint {
                date,
                ..UsageDailyPoint::default()
            });
            day.input_tokens = day.input_tokens.saturating_add(cost.total_input_tokens);
            day.output_tokens = day.output_tokens.saturating_add(cost.total_output_tokens);
            day.cache_read_tokens = day
                .cache_read_tokens
                .saturating_add(cost.total_cache_read_tokens);
            day.total_tokens = day.total_tokens.saturating_add(
                cost.total_input_tokens
                    .saturating_add(cost.total_output_tokens)
                    .saturating_add(cost.total_cache_read_tokens),
            );
            day.estimated_cost_usd += cost.estimated_cost_usd;
        }

        let mut projects: Vec<ProjectUsageRow> = per_project
            .into_values()
            .map(|mut row| {
                row.cache_hit_pct = compute_cache_hit_pct(row.input_tokens, row.cache_read_tokens);
                row.top_model = top_model_of(&row.by_model_tokens);
                row
            })
            .collect();
        projects.sort_by(|a, b| {
            b.estimated_cost_usd
                .partial_cmp(&a.estimated_cost_usd)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    (b.input_tokens + b.output_tokens + b.cache_read_tokens)
                        .cmp(&(a.input_tokens + a.output_tokens + a.cache_read_tokens))
                })
                .then_with(|| a.project_id.cmp(&b.project_id))
        });

        UsageLeaderboardSnapshot {
            window_days,
            total_sessions,
            total_input_tokens,
            total_output_tokens,
            total_cache_read_tokens,
            total_cache_creation_tokens,
            cache_hit_pct: compute_cache_hit_pct(total_input_tokens, total_cache_read_tokens),
            estimated_cost_usd,
            estimated_cache_savings_usd,
            projects,
            daily_trend: daily_map.into_values().collect(),
        }
    }
}

fn est(text: &str) -> u64 {
    if text.is_empty() {
        0
    } else {
        estimate_text_tokens(text)
    }
}

/// `(conversation_history_tokens, tool_outputs_tokens)` for non-system messages.
pub(crate) fn estimate_message_buckets(messages: &[CanonicalMessageIR]) -> (u64, u64) {
    let mut history = 0u64;
    let mut tool_out = 0u64;
    for m in messages {
        if m.role == CanonicalRole::System {
            continue;
        }
        for p in &m.parts {
            match p {
                CanonicalContentPart::Text { text, .. } => history += est(text),
                CanonicalContentPart::Reasoning { text, .. } => history += est(text),
                CanonicalContentPart::ToolCall {
                    name,
                    arguments_json,
                    ..
                } => history += est(name) + est(arguments_json),
                CanonicalContentPart::ToolResult { content, .. } => tool_out += est(content),
                CanonicalContentPart::Image { .. } => tool_out += 256,
            }
        }
    }
    (history, tool_out)
}

pub(crate) fn estimate_messages_tokens(messages: &[CanonicalMessageIR]) -> u64 {
    let (h, t) = estimate_message_buckets(messages);
    let sys: u64 = messages
        .iter()
        .filter(|m| m.role == CanonicalRole::System)
        .map(|m| est(&m.plain_text()))
        .sum();
    h + t + sys
}

pub(crate) fn estimate_tools_tokens(tools: &[CanonicalToolSpec]) -> u64 {
    tools
        .iter()
        .map(|t| est(&t.name) + est(&t.description) + est(&t.input_schema.to_string()))
        .sum()
}

/// Removes reasoning blocks whose provider signature belongs to a different model family
/// (cross-family switches must never replay foreign `thought_signature` / `thinking` blocks).
pub(crate) fn strip_foreign_reasoning(
    messages: &mut [CanonicalMessageIR],
    active_family: &str,
) -> usize {
    let mut stripped = 0usize;
    for m in messages.iter_mut() {
        let before = m.parts.len();
        m.parts.retain(|p| match p {
            CanonicalContentPart::Reasoning {
                signature,
                redacted_payload,
                provider_origin,
                ..
            } => match provider_origin {
                Some(origin) => model_family_of(origin).eq_ignore_ascii_case(active_family),
                None => signature.is_none() && redacted_payload.is_none(),
            },
            _ => true,
        });
        stripped += before - m.parts.len();
    }
    stripped
}

/// Stage 1 (zero LLM calls): collapses bulky stale tool outputs outside the recent window into
/// compact anchors while keeping every `tool_use` / `tool_result` pair intact.
pub(crate) fn mask_stale_observations(messages: &mut [CanonicalMessageIR]) -> usize {
    let tool_idx: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == CanonicalRole::Tool)
        .map(|(i, _)| i)
        .collect();
    if tool_idx.len() <= STAGE1_KEEP_RECENT_TOOL_MESSAGES {
        return 0;
    }
    let mut masked = 0usize;
    for &i in &tool_idx[..tool_idx.len() - STAGE1_KEEP_RECENT_TOOL_MESSAGES] {
        for p in messages[i].parts.iter_mut() {
            if let CanonicalContentPart::ToolResult { content, name, .. } = p
                && content.chars().count() > STAGE1_MIN_MASK_CHARS
                && !content.starts_with("[Stage-1 observation mask")
            {
                let n = content.chars().count();
                *content = format!(
                    "[Stage-1 observation mask: {n} chars of `{}` output elided to save context; re-run the tool if the details are needed]",
                    name.as_deref().unwrap_or("tool")
                );
                masked += 1;
            }
        }
    }
    masked
}

/// Stage 3 overflow guard: drops the oldest non-system messages (never orphaning tool results)
/// until the estimate fits `usable_budget`.
pub(crate) fn enforce_overflow_guard(messages: &mut Vec<CanonicalMessageIR>, usable_budget: u64) -> usize {
    let mut dropped = 0usize;
    while estimate_messages_tokens(messages) > usable_budget && messages.len() > 2 {
        let first = messages
            .iter()
            .position(|m| m.role != CanonicalRole::System)
            .unwrap_or(0);
        if first + 1 >= messages.len() {
            break;
        }
        messages.remove(first);
        dropped += 1;
        while first + 1 < messages.len() && messages[first].role == CanonicalRole::Tool {
            messages.remove(first);
            dropped += 1;
        }
    }
    dropped
}

/// Appends synthetic error `ToolResult`s for every `ToolCall` lacking a result so the next
/// provider request never hits an orphaned-`tool_use` HTTP 400.
pub(crate) fn repair_dangling_tool_calls(messages: &mut Vec<CanonicalMessageIR>, note: &str) -> usize {
    let mut answered: HashSet<String> = HashSet::new();
    for m in messages.iter() {
        for p in &m.parts {
            if let CanonicalContentPart::ToolResult { call_id, .. } = p {
                answered.insert(call_id.clone());
            }
        }
    }
    let mut synthetic = Vec::new();
    for m in messages.iter() {
        for p in &m.parts {
            if let CanonicalContentPart::ToolCall { call_id, name, .. } = p
                && !answered.contains(call_id)
            {
                synthetic.push(CanonicalContentPart::ToolResult {
                    call_id: call_id.clone(),
                    name: Some(name.clone()),
                    content: json!({ "ok": false, "error": note }).to_string(),
                    is_error: true,
                    cache_control: None,
                });
            }
        }
    }
    let n = synthetic.len();
    if n > 0 {
        messages.push(CanonicalMessageIR::new(CanonicalRole::Tool, synthetic));
    }
    n
}

/// Compaction- and rewind-aware replay of the semantic ledger into canonical messages.
pub(crate) fn replay_history(
    events: &[SemanticEvent],
    exclude_last_prompt: bool,
) -> Vec<CanonicalMessageIR> {
    let last_prompt_idx = if exclude_last_prompt {
        events
            .iter()
            .rposition(|e| matches!(e.payload, SemanticEventPayload::UserPromptCommitted { .. }))
    } else {
        None
    };
    let mut out: Vec<(u64, CanonicalMessageIR)> = Vec::new();
    for (idx, ev) in events.iter().enumerate() {
        match &ev.payload {
            SemanticEventPayload::UserPromptCommitted { prompt }
                if Some(idx) != last_prompt_idx =>
            {
                out.push((ev.ledger_seq, CanonicalMessageIR::user_text(prompt.clone())));
            }
            SemanticEventPayload::TurnCompleted { summary, .. } => {
                out.push((ev.ledger_seq, CanonicalMessageIR::assistant_text(summary.clone())));
            }
            SemanticEventPayload::ReasoningSegment { .. }
            | SemanticEventPayload::AssistantSegment { .. } => {}
            SemanticEventPayload::TurnCancelled {
                partial_summary, ..
            } => {
                let text = match partial_summary.as_deref().filter(|s| !s.trim().is_empty()) {
                    Some(p) => format!("[Turn interrupted by user] {p}"),
                    None => "[Turn interrupted by user]".to_string(),
                };
                out.push((ev.ledger_seq, CanonicalMessageIR::assistant_text(text)));
            }
            SemanticEventPayload::TurnFailed {
                code,
                message,
                partial_summary,
            } => {
                let text = match partial_summary.as_deref().filter(|s| !s.trim().is_empty()) {
                    Some(p) => format!("[Turn failed: {code}] {message}\n{p}"),
                    None => format!("[Turn failed: {code}] {message}"),
                };
                out.push((ev.ledger_seq, CanonicalMessageIR::assistant_text(text)));
            }
            SemanticEventPayload::TurnSteered { guidance, .. } => {
                let trimmed = guidance.trim();
                if !trimmed.is_empty() {
                    let content = if trimmed.starts_with("[User Annotation]")
                        || trimmed.starts_with("[用户划词批注]")
                        || trimmed.starts_with("[行进间附注]")
                    {
                        trimmed.to_string()
                    } else {
                        format!("[User Annotation] {trimmed}")
                    };
                    out.push((ev.ledger_seq, CanonicalMessageIR::user_text(content)));
                }
            }
            SemanticEventPayload::TurnRewound {
                target_ledger_seq,
                scope,
                ..
            } if *scope != RewindScope::CodeOnly => {
                out.retain(|(seq, _)| seq <= target_ledger_seq);
            }
            _ => {}
        }
    }
    out.into_iter().map(|(_, m)| m).collect()
}

/// Renders priority-ordered pinned constraints + weighted annotations.
pub(crate) fn render_annotations(pinned: &[String], annotations: &[SessionAnnotation]) -> String {
    if pinned.is_empty() && annotations.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        "[Pinned Constraints & Weighted Annotations]".to_string(),
        "Live user annotations ordered by priority weight (highest first). PINNED items are hard constraints that override conflicting instructions.".to_string(),
    ];
    for p in pinned.iter().filter(|p| !p.trim().is_empty()) {
        lines.push(format!("- [PINNED CONSTRAINT] {}", p.trim()));
    }
    for a in annotations {
        lines.push(format!(
            "- [{}weight {:.1}] {}",
            if a.pinned { "PINNED · " } else { "" },
            a.weight,
            a.text.trim()
        ));
    }
    lines.join("\n")
}

/// Sorts annotations by descending weight (pinned first on ties, then oldest first).
pub(crate) fn sort_annotations(annotations: &mut [SessionAnnotation]) {
    annotations.sort_by(|a, b| {
        b.weight
            .partial_cmp(&a.weight)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.pinned.cmp(&a.pinned))
            .then(a.created_at_ms.cmp(&b.created_at_ms))
    });
}

/// Discovers layered instruction files in deterministic precedence order.
pub(crate) fn discover_instruction_files(
    home: Option<&Path>,
    roots: &[PathBuf],
) -> Vec<(PathBuf, String)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(h) = home {
        candidates.push(h.join(".nexus").join("AGENTS.md"));
    }
    for root in roots {
        for name in ["NEXUS.md", "AGENTS.md", "CLAUDE.md"] {
            candidates.push(root.join(name));
        }
        let rules_dir = root.join(".nexus").join("rules");
        if let Ok(rd) = std::fs::read_dir(&rules_dir) {
            let mut rules: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
                .collect();
            rules.sort();
            candidates.extend(rules);
        }
    }
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut seen_hashes: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for c in candidates {
        if !c.is_file() {
            continue;
        }
        let canon = std::fs::canonicalize(&c).unwrap_or_else(|_| c.clone());
        if !seen.insert(canon) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&c) {
            let hash = blake3::hash(&bytes).to_hex().to_string();
            if !seen_hashes.insert(hash) {
                continue;
            }
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            if text.len() > MAX_INSTRUCTION_FILE_BYTES {
                let mut cut = MAX_INSTRUCTION_FILE_BYTES;
                while !text.is_char_boundary(cut) {
                    cut -= 1;
                }
                text.truncate(cut);
                text.push_str("\n…[truncated]");
            }
            if !text.trim().is_empty() {
                out.push((c, text));
            }
        }
    }
    out
}

/// Minimal dependency-free base64 (standard alphabet, padded).
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn err(code: &str, message: impl Into<String>) -> ServerResponse {
    ServerResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

impl NexusEcosystemHub {
    // ---------------------------------------------------------------------------------------
    // Durable doc helpers
    // ---------------------------------------------------------------------------------------

    pub(crate) fn load_doc<T: serde::de::DeserializeOwned>(
        &self,
        kind: SessionDocKind,
        session_id: &SessionId,
        key: &str,
    ) -> Option<T> {
        self.storage
            .as_ref()?
            .get_session_doc(kind, session_id, key)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
    }

    pub(crate) async fn save_doc<T: Serialize>(
        &self,
        kind: SessionDocKind,
        session_id: &SessionId,
        key: &str,
        doc: &T,
    ) -> bool {
        let Some(storage) = self.storage.as_ref() else {
            return false;
        };
        let Ok(v) = serde_json::to_value(doc) else {
            return false;
        };
        storage
            .upsert_session_doc(kind, session_id, key, &v, now_epoch_ms())
            .await
            .is_ok()
    }

    pub(crate) fn compaction_state(&self, session_id: &SessionId) -> CompactionState {
        self.load_doc(SessionDocKind::Compaction, session_id, COMPACTION_KEY)
            .unwrap_or_default()
    }

    pub(crate) fn list_annotations(&self, session_id: &SessionId) -> Vec<SessionAnnotation> {
        let mut out: Vec<SessionAnnotation> = self
            .storage
            .as_ref()
            .and_then(|s| s.list_session_docs(SessionDocKind::Annotation, session_id).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, v)| serde_json::from_value(v).ok())
            .collect();
        sort_annotations(&mut out);
        out
    }

    pub(crate) fn pinned_constraints(&self, session_id: &SessionId) -> Vec<String> {
        self.memory
            .as_ref()
            .and_then(|m| m.get_session_context(session_id).ok().flatten())
            .map(|s| s.pinned_constraints)
            .unwrap_or_default()
    }

    pub(crate) fn model_override(&self, session_id: &SessionId) -> Option<ModelOverride> {
        self.load_doc(SessionDocKind::RuntimeState, session_id, RUNTIME_MODEL_KEY)
    }

    fn compaction_threshold_pct(&self) -> u8 {
        self.vault
            .redacted_config_view()
            .ok()
            .and_then(|v| {
                v.pointer("/context/compaction_threshold_pct")
                    .and_then(Value::as_u64)
            })
            .map(|n| n.clamp(10, 100) as u8)
            .unwrap_or(DEFAULT_COMPACTION_THRESHOLD_PCT)
    }

    /// Effective `(model_id, family, context_window)` for a session.
    pub(crate) fn session_model(&self, session_id: &SessionId) -> (String, String, u64) {
        if let Some(o) = self.model_override(session_id) {
            let window = super::model_catalog::cached_limits(&o.model_id)
                .map(|(w, _)| w)
                .filter(|&w| w > 0)
                .or_else(|| (o.context_window_limit > 0).then_some(o.context_window_limit))
                .unwrap_or_else(|| context_window_for_model(&o.model_id));
            return (o.model_id, o.provider_family, window);
        }
        if let Some((m, fam)) = self.kernel.v3.last_model.lock().get(session_id).cloned() {
            let w = super::model_catalog::cached_limits(&m).map(|(w, _)| w).unwrap_or_else(|| context_window_for_model(&m));
            return (m, fam, w);
        }
        let m = self
            .vault
            .redacted_config_view()
            .ok()
            .and_then(|v| {
                v.pointer("/routing/session_primary")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| DEFAULT_SESSION_MODEL.to_string());
        let fam = model_family_of(&m);
        let w = super::model_catalog::cached_limits(&m).map(|(w, _)| w).unwrap_or_else(|| context_window_for_model(&m));
        (m, fam, w)
    }

    pub(crate) fn note_tool_used(&self, session_id: &SessionId, name: &str) {
        self.kernel
            .v3
            .used_tools
            .lock()
            .entry(session_id.clone())
            .or_default()
            .insert(name.to_string());
    }

    // ---------------------------------------------------------------------------------------
    // Cost ledger
    // ---------------------------------------------------------------------------------------

    fn ensure_cost_loaded(&self, session_id: &SessionId) {
        if self.kernel.v3.costs.lock().contains_key(session_id) {
            return;
        }
        let loaded: SessionCostSummary = self
            .load_doc(SessionDocKind::RuntimeState, session_id, RUNTIME_COST_KEY)
            .unwrap_or_else(|| SessionCostSummary {
                session_id: session_id.clone(),
                ..SessionCostSummary::default()
            });
        self.kernel
            .v3
            .costs
            .lock()
            .entry(session_id.clone())
            .or_insert(loaded);
    }

    pub(crate) fn session_cost(&self, session_id: &SessionId) -> SessionCostSummary {
        self.ensure_cost_loaded(session_id);
        self.kernel
            .v3
            .costs
            .lock()
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Reconciles provider `TokenUsage` into the session cost ledger and records the routed model.
    pub(crate) async fn record_provider_usage(
        &self,
        session_id: &SessionId,
        model_id: &str,
        model_family: &str,
        usage: &TokenUsage,
    ) {
        if !model_id.is_empty() {
            self.kernel.v3.last_model.lock().insert(
                session_id.clone(),
                (
                    model_id.to_string(),
                    if model_family.is_empty() {
                        model_family_of(model_id)
                    } else {
                        model_family.to_string()
                    },
                ),
            );
        }
        if usage.is_zero() {
            return;
        }
        self.ensure_cost_loaded(session_id);
        let (pi, po, pc) = model_price_per_mtok(model_id);
        let snapshot = {
            let mut guard = self.kernel.v3.costs.lock();
            let c = guard.entry(session_id.clone()).or_default();
            c.session_id = session_id.clone();
            c.total_input_tokens += usage.input_tokens;
            c.total_output_tokens += usage.output_tokens;
            c.total_cache_read_tokens += usage.cache_read_tokens;
            c.total_cache_creation_tokens += usage.cache_write_tokens;
            c.estimated_cost_usd += (usage.input_tokens as f64 * pi
                + usage.output_tokens as f64 * po
                + usage.cache_read_tokens as f64 * pc
                + usage.cache_write_tokens as f64 * pi * 1.25)
                / 1_000_000.0;
            *c.by_model_tokens
                .entry(if model_id.is_empty() {
                    "unknown".to_string()
                } else {
                    model_id.to_string()
                })
                .or_default() += usage.input_tokens + usage.output_tokens;
            c.clone()
        };
        self.save_doc(
            SessionDocKind::RuntimeState,
            session_id,
            RUNTIME_COST_KEY,
            &snapshot,
        )
        .await;
    }

    // ---------------------------------------------------------------------------------------
    // Context assembly
    // ---------------------------------------------------------------------------------------

    /// Roots scanned for project instructions.  An unlinked session is intentionally confined to
    /// its own workspace; registered projects are never an implicit instruction source.
    fn instruction_roots(&self, _summary: &SessionSummary, workspace_root: &Path) -> Vec<PathBuf> {
        vec![workspace_root.to_path_buf()]
    }

    /// Builds the instructions / annotations / skills / compaction sections for a session.
    pub(crate) fn build_prompt_sections(
        &self,
        summary: &SessionSummary,
        workspace_root: &Path,
        base: String,
        memory_block: String,
    ) -> PromptSections {
        let session_id = &summary.session_id;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let files =
            discover_instruction_files(home.as_deref(), &self.instruction_roots(summary, workspace_root));
        let instruction_sources: Vec<String> = files
            .iter()
            .map(|(p, _)| p.to_string_lossy().into_owned())
            .collect();
        let instructions = if files.is_empty() {
            String::new()
        } else {
            let mut s = String::from(
                "[Project Instructions]\nLayered instructions (global → workspace → rules); later files refine earlier ones.",
            );
            for (p, text) in &files {
                s.push_str(&format!("\n\n### {}\n{}", p.display(), text.trim()));
            }
            s
        };
        let annotations = render_annotations(
            &self.pinned_constraints(session_id),
            &self.list_annotations(session_id),
        );
        let mut skills_and_memory = String::new();
        if let Some(skill) = self.active_skill_prompt_for_session(session_id)
            && !skill.trim().is_empty()
        {
            skills_and_memory.push_str(skill.trim());
        }
        // Progressive model-visible Skills Catalog (bounded compact metadata index so models can
        // discover & read relevant SKILL.md files on demand without human-only InvokeSkill).
        let catalog_skills = self.list_skills_for_workspace(workspace_root);
        if !catalog_skills.is_empty() {
            let mut lines = vec![
                "[Available Skills (read SKILL.md via `fs_read` when relevant)]".to_string(),
            ];
            for sk in catalog_skills.iter().take(24) {
                let desc: String = sk.description.chars().take(120).collect();
                lines.push(format!("- {} ({}): {}", sk.name, sk.source_path, desc));
            }
            if !skills_and_memory.is_empty() {
                skills_and_memory.push_str("\n\n");
            }
            skills_and_memory.push_str(&lines.join("\n"));
        }
        if !memory_block.trim().is_empty() {
            if !skills_and_memory.is_empty() {
                skills_and_memory.push_str("\n\n");
            }
            skills_and_memory.push_str(memory_block.trim());
        }
        let comp = self.compaction_state(session_id);
        let compaction = if comp.epoch > 0 && !comp.summary.trim().is_empty() {
            format!(
                "[Compacted History Summary]\n(epoch {}, covers ledger ≤ {})\n{}",
                comp.epoch,
                comp.compacted_through_ledger_seq,
                comp.summary.trim()
            )
        } else {
            String::new()
        };
        // Inject truthful per-turn [Sandbox & Boundary Policy] + latest model-visible <progress_checkpoint>.
        let mut extra_blocks = Vec::new();
        let cfg_view = self
            .vault
            .redacted_config_view()
            .unwrap_or_else(|_| serde_json::json!({}));
        let policy = self.session_path_policy(summary, workspace_root, &cfg_view, None);
        let perm_mode = self.session_permission_mode(&summary.session_id, &cfg_view);
        let approval = nexus_policy::ApprovalPolicy::from_permission_mode(perm_mode);
        let allow_loopback = policy.sandbox_mode == nexus_policy::SandboxMode::Unsandboxed;
        extra_blocks.push(policy.render_policy_context(approval, allow_loopback));
        if let Some(cp_text) = self
            .kernel
            .v3
            .reorientation
            .lock()
            .get(session_id)
            .and_then(|eng| eng.ledger.latest_checkpoint.as_ref())
            .map(nexus_graph::PhaseCheckpoint::render_model_visible)
        {
            extra_blocks.push(cp_text);
        }
        PromptSections {
            base,
            instructions,
            annotations,
            skills_and_memory,
            compaction,
            extra: extra_blocks.join("\n\n"),
            instruction_sources,
        }
    }

    /// Replays the ledger after the compaction boundary.
    pub(crate) fn session_history(
        &self,
        session_id: &SessionId,
        exclude_last_prompt: bool,
    ) -> Vec<CanonicalMessageIR> {
        let through = self.compaction_state(session_id).compacted_through_ledger_seq;
        let Some(storage) = self.storage.as_ref() else {
            return Vec::new();
        };
        let events = storage.load_events_after(session_id, through).unwrap_or_default();
        replay_history(&events, exclude_last_prompt)
    }

    /// Exact 7-bucket accounting for a fully assembled request.
    pub(crate) fn compute_breakdown(
        &self,
        session_id: &SessionId,
        sections: &PromptSections,
        tools: &[CanonicalToolSpec],
        messages: &[CanonicalMessageIR],
    ) -> ContextWindowBreakdown {
        let (model_id, _fam, window) = self.session_model(session_id);
        let comp = self.compaction_state(session_id);
        let (history, tool_out) = estimate_message_buckets(messages);
        let system_prompt_tokens =
            est(&sections.base) + est(&sections.instructions) + est(&sections.compaction) + est(&sections.extra);
        let pinned = est(&sections.annotations);
        let skills = est(&sections.skills_and_memory);
        let tools_tokens = estimate_tools_tokens(tools);
        let headroom = reserved_output_headroom(window);
        let total = system_prompt_tokens + pinned + skills + tools_tokens + history + tool_out;
        ContextWindowBreakdown {
            model_id,
            max_context_tokens: window,
            system_prompt_tokens,
            pinned_and_annotations_tokens: pinned,
            skills_and_memory_tokens: skills,
            tools_and_mcp_tokens: tools_tokens,
            conversation_history_tokens: history,
            tool_outputs_tokens: tool_out,
            reserved_output_headroom: headroom,
            total_used_tokens: total,
            utilization_pct: if window == 0 {
                0.0
            } else {
                ((total + headroom) as f64 / window as f64 * 100.0) as f32
            },
            compaction_threshold_pct: self.compaction_threshold_pct(),
            compaction_epoch: comp.epoch,
            compacted_through_ledger_seq: comp.compacted_through_ledger_seq,
            instruction_sources: sections.instruction_sources.clone(),
        }
    }

    /// Fresh breakdown estimate outside a turn (`/context`).
    pub(crate) fn estimate_session_breakdown(
        &self,
        summary: &SessionSummary,
    ) -> ContextWindowBreakdown {
        let workspace_root = self.session_workspace_root(summary);
        let base = format!(
            "You are Nexus, a local-first zero-trust AI engineering runtime.\nActive workspace root: {}",
            workspace_root.display()
        );
        let sections = self.build_prompt_sections(summary, &workspace_root, base, String::new());
        let mut tools = self.active_tools_for_session(&summary.session_id);
        crate::kernel::v3_plan::merge_v3_kernel_tools(&mut tools);
        let mut messages = vec![CanonicalMessageIR::system_text(sections.render())];
        messages.extend(self.session_history(&summary.session_id, false));
        self.compute_breakdown(&summary.session_id, &sections, &tools, &messages)
    }

    pub(crate) fn session_workspace_root(&self, summary: &SessionSummary) -> PathBuf {
        match self.memory.as_ref() {
            Some(m) => crate::ecosystem::resolve_session_workspace_root(summary, m),
            None => crate::ecosystem::safe_default_workspace_root(),
        }
    }

    // ---------------------------------------------------------------------------------------
    // Provider one-shot (btw / compaction)
    // ---------------------------------------------------------------------------------------

    /// Single non-tool provider call returning `(text, model_id)`; records usage into `/cost`.
    pub(crate) async fn one_shot_completion(
        &self,
        session_id: &SessionId,
        project_id: Option<&nexus_types::ProjectId>,
        role: ModelRole,
        messages: Vec<CanonicalMessageIR>,
    ) -> Result<(String, String), String> {
        let cfg_view = self
            .vault
            .redacted_config_view()
            .unwrap_or_else(|_| json!({}));
        let offline = cfg_view
            .pointer("/security/offline_local_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let _ = self.refresh_router_pools(&cfg_view);
        let reasoning_effort = self
            .model_override(session_id)
            .and_then(|o| o.reasoning_effort);
        let req = CanonicalRequest {
            session_id: Some(session_id.clone()),
            project_id: project_id.cloned(),
            role,
            messages,
            tools: Vec::new(),
            max_output_tokens: None,
            temperature: None,
            reasoning_effort,
            service_tier: None,
            verbosity: None,
            thinking_budget_tokens: None,
            offline_local_only: offline,
            primary_model_family: None,
        };
        let router = self.router();
        let mut routed = router.route_stream(req).await.map_err(|e| e.to_string())?;
        let mut acc = StreamAccumulator::new();
        while let Some(chunk) = next_with_stall_timeout(routed.next_chunk(), COMPACTION_STREAM_STALL_TIMEOUT)
            .await
            .map_err(|e| e.to_string())?
        {
            acc.push(chunk.map_err(|e| e.to_string())?);
        }
        let (msg, usage, _) = acc.finish();
        self.record_provider_usage(session_id, &routed.model_id, &routed.model_family, &usage)
            .await;
        Ok((msg.plain_text(), routed.model_id))
    }

    // ---------------------------------------------------------------------------------------
    // Stage 2: rolling compaction
    // ---------------------------------------------------------------------------------------

    /// Summarizes ledger history up to a boundary (keeping `keep_recent_turns` raw turns),
    /// preserving every pinned constraint and high-weight annotation verbatim.
    #[allow(clippy::result_large_err)]
    pub(crate) async fn compact_session(
        &self,
        sessions: &SessionManager,
        session_id: &SessionId,
        focus: Option<&str>,
        keep_recent_turns: usize,
        trigger: &str,
    ) -> Result<CompactionState, ServerResponse> {
        let Some(storage) = self.storage.clone() else {
            return Err(err(
                "ERR_STORAGE_UNAVAILABLE",
                "compaction requires durable SQLite storage",
            ));
        };
        let actor = sessions.get_actor(session_id).map_err(|_| {
            err("SESSION_NOT_FOUND", format!("session not found: {session_id}"))
        })?;
        let summary = actor.summary().await.map_err(|e| e.to_server_error_response())?;
        let prev = self.compaction_state(session_id);
        let events = storage
            .load_events_after(session_id, prev.compacted_through_ledger_seq)
            .map_err(|e| err("ERR_STORAGE", e.to_string()))?;

        let prompt_seqs: Vec<u64> = events
            .iter()
            .filter(|e| matches!(e.payload, SemanticEventPayload::UserPromptCommitted { .. }))
            .map(|e| e.ledger_seq)
            .collect();
        let through = if keep_recent_turns == 0 {
            summary.last_ledger_seq
        } else if prompt_seqs.len() > keep_recent_turns {
            prompt_seqs[prompt_seqs.len() - keep_recent_turns].saturating_sub(1)
        } else {
            prev.compacted_through_ledger_seq
        };
        let compacted: Vec<SemanticEvent> = events
            .iter()
            .filter(|e| e.ledger_seq <= through)
            .cloned()
            .collect();
        let compacted_msgs = replay_history(&compacted, false);
        if through <= prev.compacted_through_ledger_seq || compacted_msgs.is_empty() {
            return Err(err(
                "ERR_NOTHING_TO_COMPACT",
                "no new conversation history beyond the current compaction boundary",
            ));
        }

        let mut transcript = String::new();
        for m in &compacted_msgs {
            let who = match m.role {
                CanonicalRole::User => "User",
                CanonicalRole::Assistant => "Assistant",
                _ => "Note",
            };
            transcript.push_str(&format!("{who}: {}\n\n", m.plain_text().trim()));
        }
        if transcript.len() > MAX_COMPACTION_TRANSCRIPT_CHARS {
            let mut cut = transcript.len() - MAX_COMPACTION_TRANSCRIPT_CHARS;
            while !transcript.is_char_boundary(cut) {
                cut += 1;
            }
            transcript = format!("…[earlier transcript elided]\n{}", &transcript[cut..]);
        }

        let all_before = replay_history(&events, false);
        let tokens_before = est(&prev.summary) + estimate_messages_tokens(&all_before);

        let workspace_root = self.session_workspace_root(&summary);
        let _ = self
            .run_lifecycle_hook(
                session_id,
                &workspace_root,
                "PreCompact",
                json!({
                    "session_id": session_id,
                    "trigger": trigger,
                    "focus": focus,
                    "compact_through_ledger_seq": through,
                }),
            )
            .await;

        let mut preserved: Vec<String> = self
            .pinned_constraints(session_id)
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .collect();
        for a in self.list_annotations(session_id) {
            if a.pinned || a.weight >= 2.0 {
                preserved.push(a.text.trim().to_string());
            }
        }
        for ev in &compacted {
            if let SemanticEventPayload::TurnSteered { guidance, .. } = &ev.payload
                && !guidance.trim().is_empty()
            {
                let trimmed = guidance.trim();
                let formatted = if trimmed.starts_with("[User Annotation]")
                    || trimmed.starts_with("[用户划词批注]")
                    || trimmed.starts_with("[行进间附注]")
                {
                    trimmed.to_string()
                } else {
                    format!("[User Annotation] {trimmed}")
                };
                preserved.push(formatted);
            }
        }

        let mut user = String::new();
        if !prev.summary.trim().is_empty() {
            user.push_str(&format!("[Previous rolling summary]\n{}\n\n", prev.summary.trim()));
        }
        user.push_str(&format!("[Transcript to compact]\n{transcript}\n"));
        if !preserved.is_empty() {
            user.push_str(&format!(
                "[Constraints that MUST be preserved verbatim]\n- {}\n\n",
                preserved.join("\n- ")
            ));
        }
        if let Some(f) = focus.filter(|f| !f.trim().is_empty()) {
            user.push_str(&format!("[Focus instructions]\n{}\n", f.trim()));
        }
        let llm = self
            .one_shot_completion(
                session_id,
                Some(&summary.project_id),
                ModelRole::SessionPrimary,
                vec![
                    CanonicalMessageIR::system_text(
                        "You are the Nexus context compaction engine. Write a dense, factual rolling summary of the conversation so far: decisions, facts, file paths, open tasks and user preferences. Never invent details. Output only the summary.",
                    ),
                    CanonicalMessageIR::user_text(user),
                ],
            )
            .await
            .ok()
            .map(|(t, _)| t)
            .filter(|t| !t.trim().is_empty());
        let mut new_summary = llm.unwrap_or_else(|| deterministic_summary(&prev.summary, &compacted_msgs));
        if !preserved.is_empty() {
            new_summary.push_str("\n\n[Preserved Pinned Constraints]\n- ");
            new_summary.push_str(&preserved.join("\n- "));
        }

        let remaining: Vec<SemanticEvent> =
            events.iter().filter(|e| e.ledger_seq > through).cloned().collect();
        let tokens_after =
            (est(&new_summary) + estimate_messages_tokens(&replay_history(&remaining, false)))
                .min(tokens_before.max(est(&new_summary)));
        let state = CompactionState {
            epoch: prev.epoch + 1,
            compacted_through_ledger_seq: through,
            summary: new_summary,
            tokens_before,
            tokens_after: tokens_after.min(tokens_before),
            updated_at_ms: now_epoch_ms(),
        };
        if !self
            .save_doc(SessionDocKind::Compaction, session_id, COMPACTION_KEY, &state)
            .await
        {
            return Err(err("ERR_STORAGE", "failed to persist compaction checkpoint"));
        }
        let keep: HashSet<String> = self
            .kernel
            .v3
            .used_tools
            .lock()
            .get(session_id)
            .cloned()
            .unwrap_or_default();
        self.advance_compaction_epoch_for_session(session_id, &keep);
        self.kernel.v3.last_breakdown.lock().remove(session_id);
        let _ = actor
            .commit_event(
                SemanticEventPayload::SessionCompacted {
                    epoch: state.epoch,
                    compacted_through_ledger_seq: state.compacted_through_ledger_seq,
                    summary_preview: bounded_preview(&state.summary, 400),
                    tokens_before: state.tokens_before,
                    tokens_after: state.tokens_after,
                },
                None,
            )
            .await;
        Ok(state)
    }

    // ---------------------------------------------------------------------------------------
    // RPC handlers
    // ---------------------------------------------------------------------------------------

    pub(crate) async fn handle_v3_context_request(
        &self,
        sessions: &SessionManager,
        caller_origin: CallerOrigin,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        let resp = match req {
            ClientRequest::AskSideQuestion {
                session_id,
                question,
                ..
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                };
                if question.trim().is_empty() {
                    return Some(err("ERR_INVALID_QUESTION", "question must not be empty"));
                }
                let summary = match actor.summary().await {
                    Ok(s) => s,
                    Err(e) => return Some(e.to_server_error_response()),
                };
                let workspace_root = self.session_workspace_root(&summary);
                let base = format!(
                    "You are Nexus answering an ephemeral side question (/btw) about the active session. Use the session context below, answer concisely, and do NOT call tools. This exchange is never recorded in the session transcript.\nActive workspace root: {}",
                    workspace_root.display()
                );
                let sections =
                    self.build_prompt_sections(&summary, &workspace_root, base, String::new());
                let mut messages = vec![CanonicalMessageIR::system_text(sections.render())];
                messages.extend(self.session_history(session_id, false));
                messages.push(CanonicalMessageIR::user_text(format!(
                    "[Side question — /btw]\n{}",
                    question.trim()
                )));
                match self
                    .one_shot_completion(
                        session_id,
                        Some(&summary.project_id),
                        ModelRole::SessionPrimary,
                        messages,
                    )
                    .await
                {
                    Ok((answer, model_id)) => ServerResponse::SideQuestionAnswer {
                        session_id: session_id.clone(),
                        question: question.clone(),
                        answer,
                        model_id,
                        ledger_mutated: false,
                    },
                    Err(e) => err("ERR_SIDE_QUESTION_FAILED", e),
                }
            }
            ClientRequest::UpsertAnnotation {
                session_id,
                annotation_id,
                text,
                weight,
                pinned,
                scope,
                ..
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                };
                if self.storage.is_none() {
                    return Some(err("ERR_STORAGE_UNAVAILABLE", "annotations require SQLite storage"));
                }
                if text.trim().is_empty() {
                    return Some(err("ERR_INVALID_ANNOTATION", "annotation text must not be empty"));
                }
                if !weight.is_finite() {
                    return Some(err("ERR_INVALID_ANNOTATION", "weight must be finite"));
                }
                let now = now_epoch_ms();
                let existing: Option<SessionAnnotation> = annotation_id.as_ref().and_then(|id| {
                    self.load_doc(SessionDocKind::Annotation, session_id, id.as_str())
                });
                let annotation = SessionAnnotation {
                    annotation_id: annotation_id.clone().unwrap_or_else(AnnotationId::new),
                    session_id: session_id.clone(),
                    text: text.trim().to_string(),
                    weight: weight.clamp(0.1, 5.0),
                    pinned: *pinned,
                    scope: if scope.trim().is_empty() {
                        "session".into()
                    } else {
                        scope.trim().to_string()
                    },
                    created_at_ms: existing.as_ref().map(|e| e.created_at_ms).unwrap_or(now),
                    updated_at_ms: now,
                };
                if !self
                    .save_doc(
                        SessionDocKind::Annotation,
                        session_id,
                        annotation.annotation_id.as_str(),
                        &annotation,
                    )
                    .await
                {
                    return Some(err("ERR_STORAGE", "failed to persist annotation"));
                }
                let new_state_rev = match actor
                    .commit_event(
                        SemanticEventPayload::AnnotationUpdated {
                            annotations: self.list_annotations(session_id),
                        },
                        None,
                    )
                    .await
                {
                    Ok(event) => event.state_rev,
                    Err(_) => return Some(err("ERR_STORAGE", "failed to commit annotation state")),
                };
                ServerResponse::AnnotationUpserted { annotation, new_state_rev }
            }
            ClientRequest::DeleteAnnotation {
                command_id,
                session_id,
                annotation_id,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                };
                let Some(storage) = self.storage.as_ref() else {
                    return Some(err("ERR_STORAGE_UNAVAILABLE", "annotations require SQLite storage"));
                };
                match storage
                    .delete_session_doc(SessionDocKind::Annotation, session_id, annotation_id.as_str())
                    .await
                {
                    Ok(true) => {
                        let rev = actor
                            .commit_event(
                                SemanticEventPayload::AnnotationUpdated {
                                    annotations: self.list_annotations(session_id),
                                },
                                None,
                            )
                            .await
                            .map(|e| e.state_rev)
                            .unwrap_or(0);
                        ServerResponse::CommandApplied {
                            command_id: command_id.clone(),
                            new_state_rev: rev,
                        }
                    }
                    Ok(false) => err(
                        "ERR_ANNOTATION_NOT_FOUND",
                        format!("annotation not found: {annotation_id}"),
                    ),
                    Err(e) => err("ERR_STORAGE", e.to_string()),
                }
            }
            ClientRequest::ListAnnotations { session_id } => {
                if sessions.get_actor(session_id).is_err() {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                }
                ServerResponse::AnnotationList {
                    annotations: self.list_annotations(session_id),
                }
            }
            ClientRequest::GetContextBudget { session_id } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                };
                let cached = self.kernel.v3.last_breakdown.lock().get(session_id).cloned();
                let breakdown = match cached {
                    Some(b) => b,
                    None => match actor.summary().await {
                        Ok(summary) => self.estimate_session_breakdown(&summary),
                        Err(e) => return Some(e.to_server_error_response()),
                    },
                };
                ServerResponse::ContextBudgetReport { breakdown }
            }
            ClientRequest::GetSessionCost { session_id } => {
                if sessions.get_actor(session_id).is_err() {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                }
                ServerResponse::SessionCostReport {
                    cost: self.session_cost(session_id),
                }
            }
            ClientRequest::UsageLeaderboard { days } => ServerResponse::UsageLeaderboardResult {
                leaderboard: self.compute_usage_leaderboard(*days),
            },
            ClientRequest::CompactSession {
                session_id,
                focus_instructions,
                ..
            } => {
                if self.has_active_turn(session_id) {
                    return Some(err(
                        "ERR_TURN_ACTIVE",
                        "cannot compact while a turn is running; cancel or wait for it to finish",
                    ));
                }
                match self
                    .compact_session(sessions, session_id, focus_instructions.as_deref(), 0, "manual")
                    .await
                {
                    Ok(state) => ServerResponse::SessionCompactedReport {
                        epoch: state.epoch,
                        compacted_through_ledger_seq: state.compacted_through_ledger_seq,
                        summary_preview: bounded_preview(&state.summary, 400),
                        tokens_before: state.tokens_before,
                        tokens_after: state.tokens_after,
                    },
                    Err(resp) => resp,
                }
            }
            ClientRequest::SwitchSessionModel {
                session_id,
                model_id,
                reasoning_effort,
                ..
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err("SESSION_NOT_FOUND", format!("session not found: {session_id}")));
                };
                let model = model_id.trim();
                if model.is_empty() {
                    return Some(err("ERR_INVALID_MODEL", "model_id must not be empty"));
                }
                let _ = caller_origin;
                let (previous, _, _) = self.session_model(session_id);
                let catalog_limits = super::model_catalog::cached_limits(model);
                let ov = ModelOverride {
                    model_id: model.to_string(),
                    provider_family: model_family_of(model),
                    context_window_limit: catalog_limits
                        .filter(|(window, output)| *window > 0 && *output > 0)
                        .map_or_else(|| context_window_for_model(model), |(window, _)| window),
                    reasoning_effort: reasoning_effort
                        .clone()
                        .filter(|e| !e.trim().is_empty()),
                };
                if !self
                    .save_doc(SessionDocKind::RuntimeState, session_id, RUNTIME_MODEL_KEY, &ov)
                    .await
                {
                    return Some(err("ERR_STORAGE", "failed to persist model override"));
                }
                self.router().clear_sticky(session_id, ModelRole::SessionPrimary);
                let summary = match actor.summary().await {
                    Ok(s) => s,
                    Err(e) => return Some(e.to_server_error_response()),
                };
                let mut breakdown = self.estimate_session_breakdown(&summary);
                let threshold = f32::from(breakdown.compaction_threshold_pct);
                let mut auto_compacted = false;
                if breakdown.utilization_pct >= threshold && !self.has_active_turn(session_id) {
                    auto_compacted = self
                        .compact_session(sessions, session_id, None, 1, "model_switch_window_shrink")
                        .await
                        .is_ok();
                    if auto_compacted {
                        breakdown = self.estimate_session_breakdown(&summary);
                    }
                }
                self.kernel
                    .v3
                    .last_breakdown
                    .lock()
                    .insert(session_id.clone(), breakdown.clone());
                let _ = actor
                    .commit_event(
                        SemanticEventPayload::SessionModelSwitched {
                            previous_model: Some(previous.clone()),
                            new_model: ov.model_id.clone(),
                            reasoning_effort: ov.reasoning_effort.clone(),
                            auto_compacted,
                        },
                        None,
                    )
                    .await;
                ServerResponse::SessionModelSwitchedReport {
                    previous_model: Some(previous),
                    new_model: ov.model_id,
                    reasoning_effort: ov.reasoning_effort,
                    auto_compacted,
                    breakdown,
                }
            }
            _ => return None,
        };
        Some(resp)
    }
    /// Auto-generates a concise, human-readable title after the first substantive user prompt
    /// whenever the session still holds a generic default title (`新会话 #...`, `New Session`, etc.).
    /// Never overwrites a manually renamed session title.
    pub(crate) async fn maybe_auto_name_session(
        &self,
        actor: &nexus_session::SessionActorHandle,
        summary: &SessionSummary,
        first_prompt: &str,
    ) -> Option<String> {
        if !is_default_session_title(&summary.title) {
            return None;
        }
        let derived = derive_auto_session_title(first_prompt)?;
        if actor.rename(derived.clone()).await.is_ok() {
            Some(derived)
        } else {
            None
        }
    }
}

/// Returns `true` when `title` is an un-edited default placeholder created at session birth.
pub(crate) fn is_default_session_title(title: &str) -> bool {
    let t = title.trim();
    if t.is_empty() {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    t.starts_with("新会话")
        || lower == "new session"
        || lower.starts_with("new session #")
        || lower == "untitled"
        || lower.starts_with("session #")
}

/// Derives a crisp, clean <= 64-char session title from the first substantive user prompt.
pub(crate) fn derive_auto_session_title(prompt: &str) -> Option<String> {
    let cleaned = prompt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```") && !l.starts_with('<'))?
        .trim_start_matches(['#', '-', '*', '>', ' '])
        .trim();
    if cleaned.is_empty() {
        return None;
    }
    let collapsed: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(60).collect();
    if collapsed.chars().count() > 60 {
        out.push('…');
    }
    Some(out)
}

/// Complete file rewind manifest recording tracked AND opted-in untracked files plus deletions
/// so `/undo` and `RewindTurn` restore created, modified, AND deleted files atomically.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CompleteRewindManifest {
    pub workspace_root: String,
    pub captured_at_ms: i64,
    pub files: std::collections::BTreeMap<String, Option<String>>,
    pub tracked_paths: Vec<String>,
}

/// Captures a complete snapshot (tracked + non-ignored untracked files up to 2 MiB each / 32 MiB
/// total) storing file bytes in `shadow_dir` and returning the manifest for transactional restore.
#[allow(dead_code)]
pub(crate) fn capture_complete_rewind_manifest(
    workspace_root: &Path,
    shadow_dir: &Path,
) -> Result<CompleteRewindManifest, String> {
    std::fs::create_dir_all(shadow_dir).map_err(|e| e.to_string())?;
    let out = std::process::Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(workspace_root)
        .output()
        .map_err(|e| format!("git ls-files failed: {e}"))?;
    let mut files = std::collections::BTreeMap::new();
    let mut tracked_paths = Vec::new();
    let mut total_bytes = 0usize;
    const MAX_FILE: usize = 2 * 1024 * 1024;
    const MAX_TOTAL: usize = 32 * 1024 * 1024;

    if out.status.success() {
        for raw in out.stdout.split(|&b| b == 0) {
            if raw.is_empty() {
                continue;
            }
            let Ok(rel) = std::str::from_utf8(raw) else {
                continue;
            };
            let full = workspace_root.join(rel);
            let Ok(meta) = std::fs::symlink_metadata(&full) else {
                files.insert(rel.to_string(), None);
                tracked_paths.push(rel.to_string());
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            if meta.len() as usize > MAX_FILE || total_bytes + (meta.len() as usize) > MAX_TOTAL {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&full) {
                total_bytes += bytes.len();
                let hash = blake3::hash(&bytes).to_hex().to_string();
                let blob_path = shadow_dir.join(&hash);
                if !blob_path.exists() {
                    let _ = nexus_tools::write_file_atomic(&blob_path, &bytes);
                }
                files.insert(rel.to_string(), Some(hash));
                tracked_paths.push(rel.to_string());
            }
        }
    }
    Ok(CompleteRewindManifest {
        workspace_root: workspace_root.display().to_string(),
        captured_at_ms: now_epoch_ms(),
        files,
        tracked_paths,
    })
}

/// Restores a workspace to `manifest`, recreating deleted files, reverting modified files, AND
/// removing newly-created untracked files that did not exist at capture time.
#[allow(dead_code)]
pub(crate) fn restore_complete_rewind_manifest(
    workspace_root: &Path,
    shadow_dir: &Path,
    manifest: &CompleteRewindManifest,
) -> Result<Vec<String>, String> {
    let mut touched = Vec::new();
    // 1. Restore all files present in the manifest
    for (rel, maybe_hash) in &manifest.files {
        let target = workspace_root.join(rel);
        match maybe_hash {
            Some(hash) => {
                let blob = shadow_dir.join(hash);
                let bytes = std::fs::read(&blob)
                    .map_err(|e| format!("missing rewind blob {hash} for '{rel}': {e}"))?;
                nexus_tools::write_file_atomic(&target, &bytes).map_err(|e| e.to_string())?;
                touched.push(format!("restored:{rel}"));
            }
            None => {
                if target.exists() {
                    let _ = std::fs::remove_file(&target);
                    touched.push(format!("removed:{rel}"));
                }
            }
        }
    }
    // 2. Remove any newly created non-ignored untracked files not in the manifest
    if let Ok(out) = std::process::Command::new("git")
        .args(["ls-files", "-z", "--others", "--exclude-standard"])
        .current_dir(workspace_root)
        .output()
        && out.status.success()
    {
        for raw in out.stdout.split(|&b| b == 0) {
            if raw.is_empty() {
                continue;
            }
            if let Ok(rel) = std::str::from_utf8(raw)
                && !manifest.files.contains_key(rel)
            {
                let full = workspace_root.join(rel);
                if full.is_file() && std::fs::remove_file(&full).is_ok() {
                    touched.push(format!("deleted_untracked:{rel}"));
                }
            }
        }
    }
    Ok(touched)
}

/// Offline / provider-failure fallback: structured, bounded digest of the compacted turns.
fn deterministic_summary(previous: &str, msgs: &[CanonicalMessageIR]) -> String {
    let mut out = String::from("Rolling summary (deterministic digest):");
    if !previous.trim().is_empty() {
        out.push_str(&format!("\nEarlier: {}", bounded_preview(previous.trim(), 600)));
    }
    for m in msgs {
        let who = if m.role == CanonicalRole::User {
            "User asked"
        } else {
            "Assistant answered"
        };
        out.push_str(&format!("\n- {who}: {}", bounded_preview(m.plain_text().trim(), 160)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_types::SessionId;

    fn ev(seq: u64, payload: SemanticEventPayload) -> SemanticEvent {
        SemanticEvent {
            session_id: SessionId::new(),
            ledger_seq: seq,
            state_rev: seq,
            payload,
        }
    }

    #[test]
    fn model_registry_families_and_windows() {
        assert_eq!(model_family_of("auto/deepseek-v4-pro"), "deepseek");
        assert_eq!(model_family_of("group/kimi-k3.1-pro"), "kimi");
        assert_eq!(model_family_of("group/glm-5.4[1m]"), "glm");
        assert_eq!(context_window_for_model("group/glm-5.4[1m]"), 1_000_000);
        assert_eq!(context_window_for_model("group/kimi-k3.1-pro"), 256_000);
        assert_eq!(context_window_for_model("ollama/qwen3:8b"), 32_768);
        assert!(reserved_output_headroom(128_000) > 0);
    }

    #[test]
    fn replay_skips_last_prompt_and_honors_rewind() {
        let events = vec![
            ev(1, SemanticEventPayload::UserPromptCommitted { prompt: "p1".into() }),
            ev(2, SemanticEventPayload::TurnCompleted { summary: "a1".into(), usage: None }),
            ev(3, SemanticEventPayload::UserPromptCommitted { prompt: "p2".into() }),
            ev(4, SemanticEventPayload::TurnCompleted { summary: "a2".into(), usage: None }),
            ev(
                5,
                SemanticEventPayload::TurnRewound {
                    target_ledger_seq: 2,
                    scope: RewindScope::CodeAndConversation,
                    restored_files: Vec::new(),
                },
            ),
            ev(6, SemanticEventPayload::UserPromptCommitted { prompt: "p3".into() }),
        ];
        let msgs = replay_history(&events, true);
        let texts: Vec<String> = msgs.iter().map(|m| m.plain_text()).collect();
        assert_eq!(texts, vec!["p1".to_string(), "a1".to_string()]);
    }

    #[test]
    fn foreign_reasoning_is_stripped_on_family_switch() {
        let mut msgs = vec![CanonicalMessageIR::new(
            CanonicalRole::Assistant,
            vec![
                CanonicalContentPart::Reasoning {
                    text: "deepseek chain".into(),
                    signature: Some("sig".into()),
                    redacted_payload: None,
                    provider_origin: Some("deepseek".into()),
                },
                CanonicalContentPart::Reasoning {
                    text: "kimi chain".into(),
                    signature: Some("sig2".into()),
                    redacted_payload: None,
                    provider_origin: Some("group/kimi-k3.1-pro".into()),
                },
                CanonicalContentPart::Text {
                    text: "answer".into(),
                    cache_control: None,
                },
            ],
        )];
        assert_eq!(strip_foreign_reasoning(&mut msgs, "kimi"), 1);
        assert_eq!(msgs[0].parts.len(), 2);
    }

    #[test]
    fn stage1_masks_only_stale_bulky_tool_outputs_and_repair_closes_dangling_calls() {
        let big = "x".repeat(2_000);
        let tool_msg = |id: &str| {
            CanonicalMessageIR::new(
                CanonicalRole::Tool,
                vec![CanonicalContentPart::ToolResult {
                    call_id: id.into(),
                    name: Some("fs_read".into()),
                    content: big.clone(),
                    is_error: false,
                    cache_control: None,
                }],
            )
        };
        let mut msgs = vec![
            tool_msg("a"),
            tool_msg("b"),
            tool_msg("c"),
            tool_msg("d"),
            tool_msg("e"),
            tool_msg("f"),
            tool_msg("g"),
        ];
        assert_eq!(mask_stale_observations(&mut msgs), 1);
        assert!(msgs[0].parts.iter().any(|p| matches!(p, CanonicalContentPart::ToolResult { content, .. } if content.starts_with("[Stage-1"))));

        let mut convo = vec![CanonicalMessageIR::new(
            CanonicalRole::Assistant,
            vec![CanonicalContentPart::ToolCall {
                call_id: "dangling".into(),
                name: "pty_exec".into(),
                arguments_json: "{}".into(),
            }],
        )];
        assert_eq!(repair_dangling_tool_calls(&mut convo, "cancelled by user"), 1);
        assert_eq!(repair_dangling_tool_calls(&mut convo, "cancelled by user"), 0);
    }

    #[test]
    fn annotations_sort_by_weight_and_render_in_order() {
        let mk = |t: &str, w: f32, pinned: bool, ts: i64| SessionAnnotation {
            annotation_id: AnnotationId::new(),
            session_id: SessionId::new(),
            text: t.into(),
            weight: w,
            pinned,
            scope: "session".into(),
            created_at_ms: ts,
            updated_at_ms: ts,
        };
        let mut v = vec![
            mk("LOW_MARKER", 0.5, false, 1),
            mk("HIGH_MARKER", 4.5, true, 2),
            mk("MID_MARKER", 2.0, false, 3),
        ];
        sort_annotations(&mut v);
        let rendered = render_annotations(&["PIN_MARKER".into()], &v);
        let (p, h, m, l) = (
            rendered.find("PIN_MARKER").unwrap(),
            rendered.find("HIGH_MARKER").unwrap(),
            rendered.find("MID_MARKER").unwrap(),
            rendered.find("LOW_MARKER").unwrap(),
        );
        assert!(p < h && h < m && m < l);
    }

    #[test]
    fn instruction_discovery_is_layered_and_deduplicated() {
        let home = tempfile::TempDir::new().unwrap();
        let ws = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(home.path().join(".nexus")).unwrap();
        std::fs::write(home.path().join(".nexus/AGENTS.md"), "GLOBAL").unwrap();
        std::fs::write(ws.path().join("AGENTS.md"), "WS_AGENTS").unwrap();
        std::fs::write(ws.path().join("NEXUS.md"), "WS_NEXUS").unwrap();
        std::fs::create_dir_all(ws.path().join(".nexus/rules")).unwrap();
        std::fs::write(ws.path().join(".nexus/rules/b.md"), "RULE_B").unwrap();
        std::fs::write(ws.path().join(".nexus/rules/a.md"), "RULE_A").unwrap();
        let roots = vec![ws.path().to_path_buf(), ws.path().to_path_buf()];
        let found = discover_instruction_files(Some(home.path()), &roots);
        let texts: Vec<&str> = found.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(texts, vec!["GLOBAL", "WS_NEXUS", "WS_AGENTS", "RULE_A", "RULE_B"]);
    }

    #[test]
    fn unlinked_session_does_not_inherit_registered_project_instructions() {
        let home = tempfile::TempDir::new().unwrap();
        let workspace = tempfile::TempDir::new().unwrap();
        let unrelated_project = tempfile::TempDir::new().unwrap();
        std::fs::write(
            unrelated_project.path().join("AGENTS.md"),
            "UNRELATED_REGISTERED_PROJECT_INSTRUCTION",
        )
        .unwrap();

        let found = discover_instruction_files(
            Some(home.path()),
            &[workspace.path().to_path_buf()],
        );
        assert!(found
            .iter()
            .all(|(path, text)| path != &unrelated_project.path().join("AGENTS.md")
                && !text.contains("UNRELATED_REGISTERED_PROJECT_INSTRUCTION")));
    }

    #[test]
    fn base64_matches_reference_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn overflow_guard_drops_oldest_without_orphaning_tool_results() {
        let mut msgs = vec![
            CanonicalMessageIR::system_text("sys"),
            CanonicalMessageIR::user_text("u1 ".repeat(500)),
            CanonicalMessageIR::new(
                CanonicalRole::Assistant,
                vec![CanonicalContentPart::ToolCall {
                    call_id: "c".into(),
                    name: "fs_read".into(),
                    arguments_json: "{}".into(),
                }],
            ),
            CanonicalMessageIR::new(
                CanonicalRole::Tool,
                vec![CanonicalContentPart::ToolResult {
                    call_id: "c".into(),
                    name: None,
                    content: "r ".repeat(500),
                    is_error: false,
                    cache_control: None,
                }],
            ),
            CanonicalMessageIR::user_text("latest"),
        ];
        let dropped = enforce_overflow_guard(&mut msgs, 50);
        assert!(dropped >= 3);
        assert_eq!(msgs.last().unwrap().plain_text(), "latest");
        assert!(msgs.iter().all(|m| m.role != CanonicalRole::Tool));
    }

    #[test]
    fn replay_history_deduplicates_annotation_prefixes() {
        let sid = nexus_types::SessionId::new();
        let mk = |seq: u64, guidance: &str| SemanticEvent {
            session_id: sid.clone(),
            ledger_seq: seq,
            state_rev: seq,
            payload: SemanticEventPayload::TurnSteered {
                guidance: guidance.into(),
                weight: 1.8,
                steered_by: "user".into(),
            },
        };
        let replayed = replay_history(
            &[
                mk(1, "[User Annotation] Session note: keep it brief"),
                mk(2, "[用户划词批注] 针对当前会话的批注：请保留中文"),
                mk(3, "raw steering guidance"),
            ],
            false,
        );
        assert_eq!(replayed.len(), 3);
        assert_eq!(
            replayed[0].plain_text(),
            "[User Annotation] Session note: keep it brief"
        );
        assert_eq!(
            replayed[1].plain_text(),
            "[用户划词批注] 针对当前会话的批注：请保留中文"
        );
        assert_eq!(
            replayed[2].plain_text(),
            "[User Annotation] raw steering guidance"
        );
    }

    #[test]
    fn w2_auto_session_title_names_defaults_and_preserves_custom_titles() {
        assert!(is_default_session_title("新会话 #53"));
        assert!(is_default_session_title("New Session"));
        assert!(is_default_session_title("New Session #4"));
        assert!(is_default_session_title("   "));
        assert!(!is_default_session_title("Fix OAuth PKCE bug"));

        let title = derive_auto_session_title("```ignore```\n# 修复 Nexus 沙箱逃逸与工具链稳定性\n更多细节")
            .expect("derived title");
        assert_eq!(title, "修复 Nexus 沙箱逃逸与工具链稳定性");
    }

    #[test]
    fn w2_complete_rewind_manifest_restores_modified_deleted_and_removes_created_untracked() {
        let dir = tempfile::TempDir::new().unwrap();
        let repo = dir.path().join("repo");
        let shadow = dir.path().join("shadow");
        std::fs::create_dir_all(&repo).unwrap();
        let run_git = |args: &[&str]| {
            let st = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap();
            assert!(st.success(), "git {args:?} failed");
        };
        run_git(&["init", "-q"]);
        run_git(&["config", "user.email", "test@nexus.local"]);
        run_git(&["config", "user.name", "Nexus Test"]);
        std::fs::write(repo.join("keep.txt"), "original keep\n").unwrap();
        std::fs::write(repo.join("delete_me.txt"), "original delete\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-q", "-m", "init"]);

        let manifest = capture_complete_rewind_manifest(&repo, &shadow).unwrap();

        // Simulate agent turn: modify keep.txt, delete delete_me.txt, create new_untracked.txt
        std::fs::write(repo.join("keep.txt"), "mutated\n").unwrap();
        std::fs::remove_file(repo.join("delete_me.txt")).unwrap();
        std::fs::write(repo.join("new_untracked.txt"), "brand new\n").unwrap();

        let restored = restore_complete_rewind_manifest(&repo, &shadow, &manifest).unwrap();
        assert!(restored.len() >= 2, "expected >=2 restored entries, got {restored:?}");
        assert_eq!(std::fs::read_to_string(repo.join("keep.txt")).unwrap(), "original keep\n");
        assert_eq!(std::fs::read_to_string(repo.join("delete_me.txt")).unwrap(), "original delete\n");
        assert!(!repo.join("new_untracked.txt").exists(), "created untracked file must be removed on rewind");
    }
}

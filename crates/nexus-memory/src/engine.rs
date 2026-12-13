//! Four-tier `MemoryEngine` (`Session` / `Projects` / `ProjectMemory` / `GlobalMemory`),
//! anti-poisoning write quarantine, `O(stat)` evidence anchor decay, and KV-cache-preserving
//! proactive token-budgeted prompt assembly.

use crate::glob::verify_evidence_anchor_exists;
use crate::guard::{MemoryWriteOrigin, evaluate_memory_write, inspect_for_prompt_injection};
use crate::rrf::rank_candidates_rrf;
use crate::{
    MAX_DYNAMIC_RECALL_TOKENS, MAX_GLOBAL_CORE_RULES_TOKENS, MAX_PASSPORT_TOKENS,
    MAX_PROACTIVE_TOTAL_TOKENS, MAX_SUMMARY_CARD_CHARS, TOP_K_DYNAMIC_CARDS, estimate_tokens,
    truncate_chars, truncate_to_token_budget,
};
use nexus_storage::{
    DEFAULT_INLINE_LIMIT, ExternalizedText, ProjectRecord, SqliteStorage, StorageError,
    StoredSession,
};
use nexus_types::{
    MemoryId, MemoryKind, MemoryRecord, MemoryScope, MemoryStatus, ProjectId, SessionId,
    SessionSummary,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use thiserror::Error;
use tracing::warn;

const BM25_CANDIDATE_FETCH_LIMIT: usize = 128;
const MAX_DISPLAY_TITLE_CHARS: usize = 120;

#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),

    #[error("session not found: {0}")]
    SessionNotFound(SessionId),

    #[error("project not found: {0}")]
    ProjectNotFound(ProjectId),

    #[error("memory not found: {0}")]
    MemoryNotFound(MemoryId),

    #[error("invalid memory input: {0}")]
    InvalidInput(String),

    #[error("cannot promote quarantined memory '{memory_id}': {reason}")]
    PromotionRejected { memory_id: MemoryId, reason: String },
}

/// FTS5 BM25 search hit within a single session's `semantic_ledger`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSearchHit {
    pub ledger_seq: u64,
    pub content: String,
    pub bm25_score: f64,
}

/// Input payload for recording a Tier 3 (`Project`) or Tier 4 (`Global`) memory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryWriteRequest {
    pub scope: MemoryScope,
    pub project_id: Option<ProjectId>,
    pub kind: MemoryKind,
    pub title: String,
    pub summary_card: String,
    pub full_body: String,
    pub path_globs: Vec<String>,
    pub evidence_anchor: String,
    pub supersedes_id: Option<MemoryId>,
    pub confidence: f32,
}

/// Deterministically assembled proactive memory bundle split into a KV-cache-stable
/// `static_prefix` (`<= 900` tokens) and per-turn `dynamic_cards_block` (`<= 1,200` tokens),
/// strictly capped at `MAX_PROACTIVE_TOTAL_TOKENS` (`2,100` tokens).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InjectedMemoryBundle {
    pub static_prefix: String,
    pub static_prefix_hash: String,
    pub dynamic_cards_block: String,
    pub selected_ids: Vec<MemoryId>,
    pub demoted_stale_ids: Vec<MemoryId>,
    pub total_tokens: u32,
}

impl InjectedMemoryBundle {
    /// Render the combined prompt block (`static_prefix` + `dynamic_cards_block`).
    pub fn rendered_prompt(&self) -> String {
        match (
            self.static_prefix.is_empty(),
            self.dynamic_cards_block.is_empty(),
        ) {
            (true, true) => String::new(),
            (false, true) => self.static_prefix.clone(),
            (true, false) => self.dynamic_cards_block.clone(),
            (false, false) => format!("{}\n\n{}", self.static_prefix, self.dynamic_cards_block),
        }
    }
}

fn kind_badge(kind: MemoryKind) -> &'static str {
    match kind {
        MemoryKind::CoreRule => "core_rule",
        MemoryKind::Preference => "preference",
        MemoryKind::Architecture => "architecture",
        MemoryKind::Gotcha => "gotcha",
        MemoryKind::Procedure => "procedure",
    }
}

fn sanitize_project_passport(record: &ProjectRecord) -> ProjectRecord {
    let mut sanitized = record.clone();
    sanitized.passport_summary =
        truncate_to_token_budget(record.passport_summary.trim(), MAX_PASSPORT_TOKENS);
    sanitized
}

fn build_memory_record_from_request(
    origin: MemoryWriteOrigin,
    req: MemoryWriteRequest,
    now_ms: i64,
) -> Result<MemoryRecord, MemoryError> {
    let trimmed_title = req.title.trim();
    if trimmed_title.is_empty() {
        return Err(MemoryError::InvalidInput(
            "memory title must not be empty".to_owned(),
        ));
    }

    let normalized_project_id = match req.scope {
        MemoryScope::Global => None,
        MemoryScope::Project => {
            let Some(pid) = req.project_id else {
                return Err(MemoryError::InvalidInput(
                    "project-scoped memory requires project_id".to_owned(),
                ));
            };
            Some(pid)
        }
    };

    // Inspect raw untrimmed/untruncated text FIRST so trailing prompt injections past char 280
    // can never slip past truncation.
    let guard_decision =
        evaluate_memory_write(origin, trimmed_title, &req.summary_card, &req.full_body);

    let memory_id = MemoryId::new();
    if let Some(reason) = &guard_decision.quarantine_reason {
        warn!(
            memory_id = %memory_id,
            origin = ?origin,
            reason = %reason,
            "MemoryGuard quarantined incoming memory write"
        );
    }

    let raw_summary = if req.summary_card.trim().is_empty() {
        req.full_body.trim()
    } else {
        req.summary_card.trim()
    };
    let summary_card = truncate_chars(raw_summary, MAX_SUMMARY_CARD_CHARS);

    let confidence = if req.confidence.is_nan() {
        0.5
    } else {
        req.confidence.clamp(0.0, 1.0)
    };

    let cleaned_globs: Vec<String> = req
        .path_globs
        .into_iter()
        .map(|g| g.trim().to_owned())
        .filter(|g| !g.is_empty())
        .collect();

    Ok(MemoryRecord {
        memory_id,
        scope: req.scope,
        project_id: normalized_project_id,
        kind: req.kind,
        title: trimmed_title.to_owned(),
        summary_card,
        full_body: req.full_body,
        path_globs: cleaned_globs,
        evidence_anchor: req.evidence_anchor.trim().to_owned(),
        supersedes_id: req.supersedes_id,
        confidence,
        status: guard_decision.status,
        created_at_ms: now_ms,
        last_verified_ms: now_ms,
        hit_count: 0,
    })
}

struct PreparedContextPlan {
    bundle: InjectedMemoryBundle,
}

/// Four-tier memory engine backed by `SqliteStorage` and sharded BLAKE3 `CasBlobStore`.
#[derive(Debug, Clone)]
pub struct MemoryEngine {
    storage: SqliteStorage,
}

impl MemoryEngine {
    pub fn new(storage: SqliteStorage) -> Self {
        Self { storage }
    }

    pub fn storage(&self) -> &SqliteStorage {
        &self.storage
    }

    // =========================================================================
    // Tier 1: Session Store (Pinned Constraints, Compaction, >16KiB CAS, FTS5)
    // =========================================================================

    pub async fn save_session_context(
        &self,
        summary: &SessionSummary,
        pinned_constraints: &[String],
        rolling_summary: &str,
    ) -> Result<(), MemoryError> {
        self.storage
            .upsert_session(summary, pinned_constraints, rolling_summary)
            .await?;
        Ok(())
    }

    pub fn save_session_context_blocking(
        &self,
        summary: &SessionSummary,
        pinned_constraints: &[String],
        rolling_summary: &str,
    ) -> Result<(), MemoryError> {
        self.storage
            .upsert_session_blocking(summary, pinned_constraints, rolling_summary)?;
        Ok(())
    }

    pub fn get_session_context(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<StoredSession>, MemoryError> {
        Ok(self.storage.get_session(session_id)?)
    }

    /// Update a session's `rolling_summary` during turn compaction while preserving
    /// `pinned_constraints` 100% untouched (`GT-01` anti-context-rot invariant).
    pub async fn compact_session_turns(
        &self,
        session_id: &SessionId,
        older_turns_summary: &str,
    ) -> Result<StoredSession, MemoryError> {
        let existing = self
            .storage
            .get_session(session_id)?
            .ok_or_else(|| MemoryError::SessionNotFound(session_id.clone()))?;

        let updated = StoredSession {
            summary: existing.summary,
            pinned_constraints: existing.pinned_constraints,
            rolling_summary: older_turns_summary.to_owned(),
        };

        self.storage
            .upsert_session(
                &updated.summary,
                &updated.pinned_constraints,
                &updated.rolling_summary,
            )
            .await?;

        Ok(updated)
    }

    /// Blocking flavor of `compact_session_turns`.
    pub fn compact_session_turns_blocking(
        &self,
        session_id: &SessionId,
        older_turns_summary: &str,
    ) -> Result<StoredSession, MemoryError> {
        let existing = self
            .storage
            .get_session(session_id)?
            .ok_or_else(|| MemoryError::SessionNotFound(session_id.clone()))?;

        let updated = StoredSession {
            summary: existing.summary,
            pinned_constraints: existing.pinned_constraints,
            rolling_summary: older_turns_summary.to_owned(),
        };

        self.storage.upsert_session_blocking(
            &updated.summary,
            &updated.pinned_constraints,
            &updated.rolling_summary,
        )?;

        Ok(updated)
    }

    /// Externalize tool outputs larger than `DEFAULT_INLINE_LIMIT` (`16 KiB`) into the
    /// BLAKE3 CAS blob store while keeping smaller outputs inline.
    pub fn store_tool_output(&self, raw_output: &str) -> Result<ExternalizedText, MemoryError> {
        Ok(self
            .storage
            .cas()
            .externalize_text(raw_output, DEFAULT_INLINE_LIMIT)?)
    }

    /// Reconstruct full UTF-8 tool output from an `ExternalizedText` handle, verifying BLAKE3
    /// integrity when stored in CAS.
    pub fn resolve_tool_output(
        &self,
        externalized: &ExternalizedText,
    ) -> Result<String, MemoryError> {
        Ok(self.storage.cas().resolve_text(externalized)?)
    }

    /// Search a session's indexed semantic ledger turns via SQLite FTS5 BM25.
    pub fn search_session(
        &self,
        session_id: &SessionId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SessionSearchHit>, MemoryError> {
        let rows = self.storage.search_session_fts(session_id, query, limit)?;
        Ok(rows
            .into_iter()
            .map(|(ledger_seq, content, bm25_score)| SessionSearchHit {
                ledger_seq,
                content,
                bm25_score,
            })
            .collect())
    }

    // =========================================================================
    // Tier 2: Projects Store (<= 300-token Project Passport)
    // =========================================================================

    /// Register or update a project, deterministically truncating `passport_summary` to
    /// `<= MAX_PASSPORT_TOKENS` (`300` tokens).
    pub async fn register_project(
        &self,
        record: &ProjectRecord,
    ) -> Result<ProjectRecord, MemoryError> {
        let sanitized = sanitize_project_passport(record);
        self.storage.upsert_project(&sanitized).await?;
        Ok(sanitized)
    }

    /// Blocking flavor of `register_project`.
    pub fn register_project_blocking(
        &self,
        record: &ProjectRecord,
    ) -> Result<ProjectRecord, MemoryError> {
        let sanitized = sanitize_project_passport(record);
        self.storage.upsert_project_blocking(&sanitized)?;
        Ok(sanitized)
    }

    pub fn get_project(
        &self,
        project_id: &ProjectId,
    ) -> Result<Option<ProjectRecord>, MemoryError> {
        Ok(self.storage.get_project(project_id)?)
    }

    pub fn get_project_by_root(
        &self,
        root_path: &str,
    ) -> Result<Option<ProjectRecord>, MemoryError> {
        Ok(self.storage.get_project_by_root(root_path)?)
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRecord>, MemoryError> {
        Ok(self.storage.list_projects()?)
    }

    // =========================================================================
    // Tier 3 & Tier 4: Project & Global Memories + Anti-Poisoning Quarantine
    // =========================================================================

    /// Record a `Project` or `Global` memory after enforcing `summary_card <= 280` chars,
    /// evaluating `MemoryGuard` (`Active` vs `Quarantined`), and superseding `supersedes_id`
    /// only when the newly recorded memory enters `MemoryStatus::Active`.
    pub async fn record_memory(
        &self,
        origin: MemoryWriteOrigin,
        req: MemoryWriteRequest,
        now_ms: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        let record = build_memory_record_from_request(origin, req, now_ms)?;
        self.storage.upsert_memory(&record).await?;

        if record.status == MemoryStatus::Active
            && let Some(old_id) = &record.supersedes_id
            && self.storage.get_memory(old_id)?.is_some()
        {
            self.storage
                .update_memory_status(old_id, MemoryStatus::Superseded, now_ms)
                .await?;
        }

        Ok(record)
    }

    /// Blocking flavor of `record_memory`.
    pub fn record_memory_blocking(
        &self,
        origin: MemoryWriteOrigin,
        req: MemoryWriteRequest,
        now_ms: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        let record = build_memory_record_from_request(origin, req, now_ms)?;
        self.storage.upsert_memory_blocking(&record)?;

        if record.status == MemoryStatus::Active
            && let Some(old_id) = &record.supersedes_id
            && self.storage.get_memory(old_id)?.is_some()
        {
            self.storage
                .update_memory_status_blocking(old_id, MemoryStatus::Superseded, now_ms)?;
        }

        Ok(record)
    }

    /// Promote a `Quarantined` memory to `MemoryStatus::Active` after re-running
    /// `inspect_for_prompt_injection` (rejecting promotion if injection indicators are present).
    pub async fn promote_quarantined_memory(
        &self,
        memory_id: &MemoryId,
        now_ms: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        self.promote_quarantined_memory_with_override(memory_id, false, now_ms)
            .await
    }

    /// Blocking flavor of `promote_quarantined_memory`.
    pub fn promote_quarantined_memory_blocking(
        &self,
        memory_id: &MemoryId,
        now_ms: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        self.promote_quarantined_memory_with_override_blocking(memory_id, false, now_ms)
    }

    /// Promote a `Quarantined` memory to `MemoryStatus::Active`, optionally permitting an
    /// explicit verified-human override when `allow_human_override` is `true`.
    pub async fn promote_quarantined_memory_with_override(
        &self,
        memory_id: &MemoryId,
        allow_human_override: bool,
        now_ms: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        let mut record = self
            .storage
            .get_memory(memory_id)?
            .ok_or_else(|| MemoryError::MemoryNotFound(memory_id.clone()))?;

        if !allow_human_override
            && let Some(reason) =
                inspect_for_prompt_injection(&record.title, &record.summary_card, &record.full_body)
        {
            return Err(MemoryError::PromotionRejected {
                memory_id: memory_id.clone(),
                reason,
            });
        }

        self.storage
            .update_memory_status(memory_id, MemoryStatus::Active, now_ms)
            .await?;

        if let Some(old_id) = &record.supersedes_id
            && self.storage.get_memory(old_id)?.is_some()
        {
            self.storage
                .update_memory_status(old_id, MemoryStatus::Superseded, now_ms)
                .await?;
        }

        record.status = MemoryStatus::Active;
        record.last_verified_ms = now_ms;
        Ok(record)
    }

    /// Blocking flavor of `promote_quarantined_memory_with_override`.
    pub fn promote_quarantined_memory_with_override_blocking(
        &self,
        memory_id: &MemoryId,
        allow_human_override: bool,
        now_ms: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        let mut record = self
            .storage
            .get_memory(memory_id)?
            .ok_or_else(|| MemoryError::MemoryNotFound(memory_id.clone()))?;

        if !allow_human_override
            && let Some(reason) =
                inspect_for_prompt_injection(&record.title, &record.summary_card, &record.full_body)
        {
            return Err(MemoryError::PromotionRejected {
                memory_id: memory_id.clone(),
                reason,
            });
        }

        self.storage
            .update_memory_status_blocking(memory_id, MemoryStatus::Active, now_ms)?;

        if let Some(old_id) = &record.supersedes_id
            && self.storage.get_memory(old_id)?.is_some()
        {
            self.storage
                .update_memory_status_blocking(old_id, MemoryStatus::Superseded, now_ms)?;
        }

        record.status = MemoryStatus::Active;
        record.last_verified_ms = now_ms;
        Ok(record)
    }

    pub fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>, MemoryError> {
        Ok(self.storage.get_memory(memory_id)?)
    }

    pub fn list_memories(
        &self,
        scope: Option<MemoryScope>,
        project_id: Option<&ProjectId>,
        status: Option<MemoryStatus>,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        Ok(self.storage.list_memories(scope, project_id, status)?)
    }

    // =========================================================================
    // Proactive Budgeted Prompt Assembly (KV-Cache Static Prefix + RRF Recall)
    // =========================================================================

    fn compute_proactive_plan(
        &self,
        project_id: Option<&ProjectId>,
        workspace_root: Option<&Path>,
        query: &str,
        active_paths: &[String],
    ) -> Result<PreparedContextPlan, MemoryError> {
        // 1. Load Active Global & Project memories (Quarantined / Stale / Superseded excluded).
        let raw_global = self.storage.list_memories(
            Some(MemoryScope::Global),
            None,
            Some(MemoryStatus::Active),
        )?;
        let raw_project = if let Some(pid) = project_id {
            self.storage.list_memories(
                Some(MemoryScope::Project),
                Some(pid),
                Some(MemoryStatus::Active),
            )?
        } else {
            Vec::new()
        };

        // 2. O(stat) anchor verification on candidate Active memories when `workspace_root` is given.
        let mut demoted_stale_ids: Vec<MemoryId> = Vec::new();
        let mut active_global: Vec<MemoryRecord> = Vec::with_capacity(raw_global.len());
        let mut active_project: Vec<MemoryRecord> = Vec::with_capacity(raw_project.len());

        for mem in raw_global {
            if mem.status != MemoryStatus::Active {
                continue;
            }
            if let Some(root) = workspace_root
                && !verify_evidence_anchor_exists(root, &mem.evidence_anchor)
            {
                demoted_stale_ids.push(mem.memory_id);
                continue;
            }
            active_global.push(mem);
        }

        for mem in raw_project {
            if mem.status != MemoryStatus::Active {
                continue;
            }
            if let Some(root) = workspace_root
                && !verify_evidence_anchor_exists(root, &mem.evidence_anchor)
            {
                demoted_stale_ids.push(mem.memory_id);
                continue;
            }
            active_project.push(mem);
        }

        // 3. Deterministic Static Prefix (`Passport <= 300` + `Global CoreRules <= 600`)
        //    Order is independent of `query`, `active_paths`, `now_ms`, and `hit_count`!
        let passport_section = if let Some(pid) = project_id
            && let Some(project) = self.storage.get_project(pid)?
            && !project.passport_summary.trim().is_empty()
        {
            let formatted = format!(
                "[Project Passport: {}]\n{}",
                truncate_chars(project.name.trim(), MAX_DISPLAY_TITLE_CHARS),
                project.passport_summary.trim()
            );
            truncate_to_token_budget(&formatted, MAX_PASSPORT_TOKENS)
        } else {
            String::new()
        };

        let mut global_core_rules: Vec<&MemoryRecord> = active_global
            .iter()
            .filter(|m| m.kind == MemoryKind::CoreRule)
            .collect();
        global_core_rules.sort_by(|a, b| {
            a.created_at_ms
                .cmp(&b.created_at_ms)
                .then_with(|| a.memory_id.cmp(&b.memory_id))
        });

        let mut static_rule_ids: HashSet<MemoryId> = HashSet::new();
        let mut core_rules_section = String::new();

        for rule in global_core_rules {
            let line = format!(
                "- {}: {}",
                truncate_chars(&rule.title, MAX_DISPLAY_TITLE_CHARS),
                rule.summary_card
            );
            let candidate = if core_rules_section.is_empty() {
                format!("[Global Core Rules]\n{line}")
            } else {
                format!("{core_rules_section}\n{line}")
            };

            if estimate_tokens(&candidate) <= MAX_GLOBAL_CORE_RULES_TOKENS {
                core_rules_section = candidate;
                static_rule_ids.insert(rule.memory_id.clone());
            }
        }

        let max_static_tokens = MAX_PASSPORT_TOKENS + MAX_GLOBAL_CORE_RULES_TOKENS;
        let raw_static_prefix = match (passport_section.is_empty(), core_rules_section.is_empty()) {
            (true, true) => String::new(),
            (false, true) => passport_section,
            (true, false) => core_rules_section,
            (false, false) => format!("{passport_section}\n\n{core_rules_section}"),
        };
        let static_prefix = truncate_to_token_budget(&raw_static_prefix, max_static_tokens);
        let static_prefix_hash = blake3::hash(static_prefix.as_bytes()).to_hex().to_string();
        let static_tokens = estimate_tokens(&static_prefix);

        // 4. Collect remaining Active candidates for dynamic recall
        let mut remaining_candidates: Vec<MemoryRecord> =
            Vec::with_capacity(active_project.len() + active_global.len());
        remaining_candidates.extend(active_project);
        for g in active_global {
            if !static_rule_ids.contains(&g.memory_id) {
                remaining_candidates.push(g);
            }
        }

        // 5. Hybrid Glob + FTS5 BM25 + 256-dim Vector RRF ranking.
        //    When callers pass `&[]`, extract path-like tokens directly from `query` so
        //    path-scoped memories (`path_globs`) always engage automatically on normal turns.
        let effective_paths = extract_active_paths(query, active_paths);
        let fts_input = if effective_paths.is_empty() {
            query.trim().to_owned()
        } else if query.trim().is_empty() {
            effective_paths.join(" ")
        } else {
            format!("{} {}", query.trim(), effective_paths.join(" "))
        };

        let mut bm25_hits: Vec<(MemoryId, f64)> = Vec::new();
        if !remaining_candidates.is_empty() && !fts_input.is_empty() {
            let global_hits = self.storage.search_memories_bm25(
                Some(MemoryScope::Global),
                None,
                &fts_input,
                BM25_CANDIDATE_FETCH_LIMIT,
            )?;
            for (rec, score) in global_hits {
                if rec.status == MemoryStatus::Active {
                    bm25_hits.push((rec.memory_id, score));
                }
            }

            if let Some(pid) = project_id {
                let proj_hits = self.storage.search_memories_bm25(
                    Some(MemoryScope::Project),
                    Some(pid),
                    &fts_input,
                    BM25_CANDIDATE_FETCH_LIMIT,
                )?;
                for (rec, score) in proj_hits {
                    if rec.status == MemoryStatus::Active {
                        bm25_hits.push((rec.memory_id, score));
                    }
                }
            }
        }

        let ranked =
            rank_candidates_rrf(&remaining_candidates, &bm25_hits, query, &effective_paths);

        // 6. Pick up to TOP_K_DYNAMIC_CARDS (5) within MAX_DYNAMIC_RECALL_TOKENS (1,200)
        //    and guarantee total_tokens <= MAX_PROACTIVE_TOTAL_TOKENS (2,100).
        let join_overhead = u32::from(!static_prefix.is_empty());
        let available_for_dynamic = MAX_DYNAMIC_RECALL_TOKENS
            .min(MAX_PROACTIVE_TOTAL_TOKENS.saturating_sub(static_tokens + join_overhead));

        let mut selected_ids: Vec<MemoryId> = Vec::new();
        let mut dynamic_cards_block = String::new();

        if available_for_dynamic > 0 {
            for item in ranked {
                if selected_ids.len() >= TOP_K_DYNAMIC_CARDS {
                    break;
                }
                let card_line = format!(
                    "- [{}] {}: {}",
                    kind_badge(item.record.kind),
                    truncate_chars(&item.record.title, MAX_DISPLAY_TITLE_CHARS),
                    item.record.summary_card
                );
                let next_block = if dynamic_cards_block.is_empty() {
                    format!("[Dynamic Memory Recall]\n{card_line}")
                } else {
                    format!("{dynamic_cards_block}\n{card_line}")
                };

                let dyn_tokens = estimate_tokens(&next_block);
                if dyn_tokens <= available_for_dynamic
                    && static_tokens + dyn_tokens <= MAX_PROACTIVE_TOTAL_TOKENS
                {
                    dynamic_cards_block = next_block;
                    selected_ids.push(item.record.memory_id);
                }
            }
        }

        let dynamic_tokens = estimate_tokens(&dynamic_cards_block);
        let total_tokens = static_tokens + dynamic_tokens;
        debug_assert!(total_tokens <= MAX_PROACTIVE_TOTAL_TOKENS);

        Ok(PreparedContextPlan {
            bundle: InjectedMemoryBundle {
                static_prefix,
                static_prefix_hash,
                dynamic_cards_block,
                selected_ids,
                demoted_stale_ids,
                total_tokens,
            },
        })
    }

    /// Assemble proactive context for an LLM turn:
    /// - Builds a deterministic KV-cache-friendly `static_prefix` (`Passport <= 300` + `Global CoreRules <= 600`)
    ///   with a stable 64-char BLAKE3 `static_prefix_hash`.
    /// - Runs `O(stat)` evidence anchor verification when `workspace_root` is provided, automatically
    ///   demoting memories whose anchored files were deleted to `MemoryStatus::Stale`.
    /// - Excludes all `Quarantined`, `Stale`, and `Superseded` memories.
    /// - Ranks remaining `Active` candidates via Hybrid Glob + FTS5 BM25 + 256-dim Vector RRF,
    ///   selects up to `TOP_K_DYNAMIC_CARDS` (`5`) within `MAX_DYNAMIC_RECALL_TOKENS` (`1,200`),
    ///   increments hit counts, and guarantees `total_tokens <= MAX_PROACTIVE_TOTAL_TOKENS` (`2,100`).
    pub async fn assemble_proactive_context(
        &self,
        project_id: Option<&ProjectId>,
        workspace_root: Option<&Path>,
        query: &str,
        active_paths: &[String],
        now_ms: i64,
    ) -> Result<InjectedMemoryBundle, MemoryError> {
        let plan = self.compute_proactive_plan(project_id, workspace_root, query, active_paths)?;

        for stale_id in &plan.bundle.demoted_stale_ids {
            self.storage
                .update_memory_status(stale_id, MemoryStatus::Stale, now_ms)
                .await?;
        }

        for selected_id in &plan.bundle.selected_ids {
            self.storage.record_memory_hit(selected_id).await?;
        }

        Ok(plan.bundle)
    }

    /// Blocking flavor of `assemble_proactive_context`.
    pub fn assemble_proactive_context_blocking(
        &self,
        project_id: Option<&ProjectId>,
        workspace_root: Option<&Path>,
        query: &str,
        active_paths: &[String],
        now_ms: i64,
    ) -> Result<InjectedMemoryBundle, MemoryError> {
        let plan = self.compute_proactive_plan(project_id, workspace_root, query, active_paths)?;

        for stale_id in &plan.bundle.demoted_stale_ids {
            self.storage
                .update_memory_status_blocking(stale_id, MemoryStatus::Stale, now_ms)?;
        }

        for selected_id in &plan.bundle.selected_ids {
            self.storage.record_memory_hit_blocking(selected_id)?;
        }

        Ok(plan.bundle)
    }
}

/// Extracts normalized workspace-relative file path signals from explicit `active_paths` plus
/// path-like tokens present in `query` (e.g. `crates/nexusd/src/ecosystem.rs`, `src/lib.rs`).
pub fn extract_active_paths(query: &str, active_paths: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw
            .trim()
            .trim_matches(|c: char| matches!(c, '`' | '\'' | '"' | '(' | ')' | '[' | ']' | ',' | ';' | ':' | '.'))
            .trim_start_matches("./");
        if trimmed.is_empty() {
            return;
        }
        // Strip `:line` or `:line-end` suffix if present
        let clean = trimmed
            .split_once(':')
            .and_then(|(path, rest)| {
                rest.chars()
                    .next()
                    .filter(|c| c.is_ascii_digit())
                    .map(|_| path)
            })
            .unwrap_or(trimmed);
        if !clean.is_empty() && !out.iter().any(|p| p == clean) {
            out.push(clean.to_string());
        }
    };

    for p in active_paths {
        push_unique(p);
    }
    for token in query.split_whitespace() {
        let stripped = token.trim_matches(|c: char| {
            matches!(c, '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';')
        });
        if stripped.contains("://") || stripped.len() < 3 || stripped.len() > 240 {
            continue;
        }
        let looks_like_path = stripped.contains('/')
            && !stripped.starts_with('/')
            && stripped
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '@'));
        let looks_like_filename = !stripped.contains('/')
            && stripped.contains('.')
            && matches!(
                stripped.rsplit('.').next(),
                Some("rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "toml" | "json" | "md" | "sql" | "sh" | "css" | "yaml" | "yml")
            );
        if looks_like_path || looks_like_filename {
            push_unique(stripped);
        }
    }
    out.truncate(16);
    out
}

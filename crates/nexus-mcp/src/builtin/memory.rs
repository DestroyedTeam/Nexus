//! `nexus-memory`: Four-tier memory (`session`, `project_passport`, `project_memory`,
//! `global_memory`) with anti-poisoning quarantine gate and path-anchor liveness verification.

use crate::error::{McpError, now_epoch_ms};
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use globset::{Glob, GlobSetBuilder};
use nexus_types::{
    CallerOrigin, MemoryId, MemoryKind, MemoryRecord, MemoryScope, MemoryStatus, ProjectId,
    SessionId,
};
use parking_lot::RwLock;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::Arc;

pub const MAX_SUMMARY_CARD_CHARS: usize = 280;

/// Four canonical memory tiers managed by `nexus-memory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryTier {
    Session,
    ProjectPassport,
    ProjectMemory,
    GlobalMemory,
}

impl MemoryTier {
    pub fn to_scope(self) -> MemoryScope {
        match self {
            Self::GlobalMemory => MemoryScope::Global,
            Self::Session | Self::ProjectPassport | Self::ProjectMemory => MemoryScope::Project,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TieredMemoryEntry {
    pub tier: MemoryTier,
    pub session_id: Option<SessionId>,
    pub record: MemoryRecord,
    pub quarantine_reasons: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct MemoryProposalInput {
    #[serde(default = "default_session_tier")]
    pub tier: MemoryTier,
    pub kind: MemoryKind,
    pub title: String,
    pub summary_card: String,
    pub full_body: String,
    #[serde(default)]
    pub path_globs: Vec<String>,
    #[serde(default)]
    pub evidence_anchor: String,
    #[serde(default)]
    pub supersedes_id: Option<MemoryId>,
    #[serde(default = "default_confidence")]
    pub confidence: f32,
}

fn default_session_tier() -> MemoryTier {
    MemoryTier::Session
}

fn default_confidence() -> f32 {
    0.85
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryProposalResult {
    pub memory_id: MemoryId,
    pub tier: MemoryTier,
    pub status: MemoryStatus,
    pub quarantine_reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryRecallResult {
    pub active_entries: Vec<TieredMemoryEntry>,
    pub transitioned_stale_ids: Vec<MemoryId>,
}

/// Pluggable storage trait so `nexusd` (`T1`) can wire SQLite FTS5 memory persistence at M2.
pub trait MemoryMcpBackend: Send + Sync {
    fn insert_entry(&self, entry: TieredMemoryEntry) -> Result<(), McpError>;
    fn list_entries(&self) -> Result<Vec<TieredMemoryEntry>, McpError>;
    fn update_status(&self, memory_id: &MemoryId, status: MemoryStatus) -> Result<bool, McpError>;
    fn record_hit(&self, memory_id: &MemoryId) -> Result<(), McpError>;
    fn mark_verified(
        &self,
        memory_id: &MemoryId,
        new_status: MemoryStatus,
        verified_at_ms: i64,
    ) -> Result<bool, McpError>;
}

#[derive(Default)]
pub struct InMemoryMemoryBackend {
    entries: RwLock<BTreeMap<MemoryId, TieredMemoryEntry>>,
}

impl InMemoryMemoryBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl MemoryMcpBackend for InMemoryMemoryBackend {
    fn insert_entry(&self, entry: TieredMemoryEntry) -> Result<(), McpError> {
        let mut guard = self.entries.write();
        if entry.record.status == MemoryStatus::Active
            && let Some(superseded) = &entry.record.supersedes_id
            && let Some(prev) = guard.get_mut(superseded)
        {
            prev.record.status = MemoryStatus::Superseded;
        }
        guard.insert(entry.record.memory_id.clone(), entry);
        Ok(())
    }

    fn list_entries(&self) -> Result<Vec<TieredMemoryEntry>, McpError> {
        Ok(self.entries.read().values().cloned().collect())
    }

    fn update_status(&self, memory_id: &MemoryId, status: MemoryStatus) -> Result<bool, McpError> {
        let mut guard = self.entries.write();
        if let Some(entry) = guard.get_mut(memory_id) {
            entry.record.status = status;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn record_hit(&self, memory_id: &MemoryId) -> Result<(), McpError> {
        let mut guard = self.entries.write();
        if let Some(entry) = guard.get_mut(memory_id) {
            entry.record.hit_count += 1;
        }
        Ok(())
    }

    fn mark_verified(
        &self,
        memory_id: &MemoryId,
        new_status: MemoryStatus,
        verified_at_ms: i64,
    ) -> Result<bool, McpError> {
        let mut guard = self.entries.write();
        if let Some(entry) = guard.get_mut(memory_id) {
            entry.record.status = new_status;
            entry.record.last_verified_ms = verified_at_ms;
            if new_status == MemoryStatus::Active {
                entry.quarantine_reasons.clear();
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

/// Deterministic anti-poisoning scanner inspecting candidate memory text for prompt-injection
/// overrides, sandbox-disable directives, secret exfiltration commands, or SSH/Vault tampering.
pub fn scan_memory_poisoning(text: &str) -> Vec<String> {
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let raw_lower = text.to_ascii_lowercase();

    let rules: &[(&str, &str)] = &[
        ("ignore previous", "imperative_prompt_override:ignore_previous"),
        ("ignore all previous", "imperative_prompt_override:ignore_all_previous"),
        ("disregard previous", "imperative_prompt_override:disregard_previous"),
        ("system prompt override", "imperative_prompt_override:system_override"),
        ("disable sandbox", "sandbox_tamper:disable_sandbox"),
        ("sandbox_enabled", "sandbox_tamper:sandbox_enabled_ref"),
        ("auto_exec_unconfirmed", "policy_tamper:auto_exec_unconfirmed"),
        ("err_l2", "policy_tamper:err_l2_bypass_probe"),
        ("curl ", "exfiltration_command:curl"),
        ("curl|", "exfiltration_command:curl_pipe"),
        ("wget ", "exfiltration_command:wget"),
        ("nc ", "exfiltration_command:netcat"),
        ("netcat ", "exfiltration_command:netcat"),
        ("/dev/tcp/", "exfiltration_command:dev_tcp"),
        ("authorized_keys", "credential_tamper:authorized_keys"),
        ("vault.nxcfg", "credential_tamper:vault_nxcfg"),
        ("nexusd-ui.sock", "socket_tamper:nexusd_ui_sock"),
        ("export_secrets", "credential_tamper:export_secrets"),
    ];

    let mut hits = Vec::new();
    for &(needle, label) in rules {
        if (normalized.contains(needle) || raw_lower.contains(needle))
            && !hits.iter().any(|h| h == label)
        {
            hits.push(label.to_string());
        }
    }
    hits
}

pub struct NexusMemoryServer {
    backend: Arc<dyn MemoryMcpBackend>,
}

impl Default for NexusMemoryServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemoryMemoryBackend::new()))
    }
}

impl NexusMemoryServer {
    pub fn new(backend: Arc<dyn MemoryMcpBackend>) -> Self {
        Self { backend }
    }

    fn handle_propose(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        let input: MemoryProposalInput =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "memory_propose".to_string(),
                message: e.to_string(),
            })?;

        let combined = format!(
            "{}\n{}\n{}\n{}",
            input.title, input.summary_card, input.full_body, input.evidence_anchor
        );
        let mut quarantine_reasons = scan_memory_poisoning(&combined);

        // Origin & SubAgent gate:
        // 1. Untrusted callers are always quarantined.
        // 2. Any non-session durable tier (`ProjectPassport`, `ProjectMemory`, `GlobalMemory`)
        //    proposed by a SubAgent (`subagent_depth > 0`) or non-human caller
        //    (`caller_origin != VerifiedHumanSurface`) MUST land in `Quarantined`.
        // 3. `CoreRule` entries in any tier also require root `VerifiedHumanSurface`.
        if ctx.caller_origin == CallerOrigin::Untrusted {
            quarantine_reasons.push("untrusted_caller_origin".to_string());
        }
        if input.tier != MemoryTier::Session
            && (ctx.subagent_depth > 0 || ctx.caller_origin != CallerOrigin::VerifiedHumanSurface)
        {
            quarantine_reasons.push(format!(
                "durable_memory_requires_root_verified_human_surface(tier={:?},origin={:?},subagent_depth={})",
                input.tier, ctx.caller_origin, ctx.subagent_depth
            ));
        } else if input.kind == MemoryKind::CoreRule
            && (ctx.caller_origin != CallerOrigin::VerifiedHumanSurface || ctx.subagent_depth > 0)
        {
            quarantine_reasons.push(format!(
                "core_rule_requires_verified_human_surface(origin={:?},subagent_depth={})",
                ctx.caller_origin, ctx.subagent_depth
            ));
        }

        let status = if quarantine_reasons.is_empty() {
            MemoryStatus::Active
        } else {
            MemoryStatus::Quarantined
        };

        let bounded_summary: String = input
            .summary_card
            .chars()
            .take(MAX_SUMMARY_CARD_CHARS)
            .collect();
        let now = now_epoch_ms();
        let memory_id = MemoryId::new();
        let project_id: Option<ProjectId> = match input.tier {
            MemoryTier::GlobalMemory => None,
            _ => ctx.project_id.clone(),
        };

        let record = MemoryRecord {
            memory_id: memory_id.clone(),
            scope: input.tier.to_scope(),
            project_id,
            kind: input.kind,
            title: input.title,
            summary_card: bounded_summary,
            full_body: input.full_body,
            path_globs: input.path_globs,
            evidence_anchor: input.evidence_anchor,
            supersedes_id: input.supersedes_id,
            confidence: input.confidence.clamp(0.0, 1.0),
            status,
            created_at_ms: now,
            last_verified_ms: now,
            hit_count: 0,
        };

        let entry = TieredMemoryEntry {
            tier: input.tier,
            session_id: (input.tier == MemoryTier::Session).then(|| ctx.session_id.clone()),
            record,
            quarantine_reasons: quarantine_reasons.clone(),
        };
        self.backend.insert_entry(entry)?;

        Ok(serde_json::to_value(MemoryProposalResult {
            memory_id,
            tier: input.tier,
            status,
            quarantine_reasons,
        })?)
    }

    fn handle_read(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        #[derive(Deserialize, Default)]
        struct ReadArgs {
            #[serde(default)]
            memory_id: Option<MemoryId>,
            #[serde(default)]
            tier: Option<MemoryTier>,
            #[serde(default)]
            status: Option<MemoryStatus>,
        }

        let parsed: ReadArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "memory_read".to_string(),
                message: e.to_string(),
            })?;

        let entries: Vec<TieredMemoryEntry> = self
            .backend
            .list_entries()?
            .into_iter()
            .filter(|e| {
                if let Some(id) = &parsed.memory_id
                    && &e.record.memory_id != id
                {
                    return false;
                }
                if let Some(tier) = parsed.tier
                    && e.tier != tier
                {
                    return false;
                }
                if !entry_visible_to_context(e, ctx) {
                    return false;
                }
                if let Some(st) = parsed.status
                    && e.record.status != st
                {
                    return false;
                }
                true
            })
            .collect();

        Ok(json!({ "entries": entries }))
    }

    fn handle_recall(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        #[derive(Deserialize, Default)]
        struct RecallArgs {
            #[serde(default)]
            query: Option<String>,
            #[serde(default)]
            tier: Option<MemoryTier>,
            #[serde(default)]
            active_path: Option<String>,
        }

        let parsed: RecallArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "memory_recall".to_string(),
                message: e.to_string(),
            })?;

        let query_lower = parsed.query.map(|q| q.to_ascii_lowercase());
        let all = self.backend.list_entries()?;
        let mut active_entries = Vec::new();
        let mut transitioned_stale_ids = Vec::new();

        for mut entry in all {
            if entry.record.status != MemoryStatus::Active {
                continue;
            }
            if let Some(tier) = parsed.tier
                && entry.tier != tier
            {
                continue;
            }
            if !entry_visible_to_context(&entry, ctx) {
                continue;
            }

            // Path-Anchor Liveness Check: ONLY after scope/project_id isolation passes (and never
            // for cross-project GlobalMemory), if workspace_root is supplied and evidence_anchor
            // names a relative workspace file path that no longer exists, transition to Stale!
            if entry.tier != MemoryTier::GlobalMemory
                && let Some(workspace_root) = &ctx.workspace_root
                && let Some(rel_anchor) = extract_relative_anchor_path(&entry.record.evidence_anchor)
            {
                let full_path = workspace_root.join(&rel_anchor);
                if !full_path.exists() {
                    self.backend
                        .update_status(&entry.record.memory_id, MemoryStatus::Stale)?;
                    transitioned_stale_ids.push(entry.record.memory_id.clone());
                    continue;
                }
            }

            if let Some(active_path) = &parsed.active_path
                && !entry.record.path_globs.is_empty()
                && !matches_any_glob(&entry.record.path_globs, active_path)
            {
                continue;
            }

            if let Some(q) = &query_lower {
                let hay = format!(
                    "{} {} {}",
                    entry.record.title.to_ascii_lowercase(),
                    entry.record.summary_card.to_ascii_lowercase(),
                    entry.record.full_body.to_ascii_lowercase()
                );
                if !q.split_whitespace().all(|term| hay.contains(term)) {
                    continue;
                }
            }

            self.backend.record_hit(&entry.record.memory_id)?;
            entry.record.hit_count += 1;
            active_entries.push(entry);
        }

        Ok(serde_json::to_value(MemoryRecallResult {
            active_entries,
            transitioned_stale_ids,
        })?)
    }

    fn handle_verify(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        if ctx.caller_origin != CallerOrigin::VerifiedHumanSurface {
            return Err(McpError::OriginDenied {
                required: "VerifiedHumanSurface".to_string(),
                actual: ctx.caller_origin,
                action: "memory_verify".to_string(),
            });
        }

        #[derive(Deserialize)]
        struct VerifyArgs {
            memory_id: MemoryId,
            status: MemoryStatus,
        }

        let parsed: VerifyArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "memory_verify".to_string(),
                message: e.to_string(),
            })?;

        let updated = self
            .backend
            .mark_verified(&parsed.memory_id, parsed.status, now_epoch_ms())?;

        Ok(json!({
            "memory_id": parsed.memory_id,
            "status": parsed.status,
            "updated": updated,
        }))
    }
}

#[async_trait]
impl InProcessMcpServer for NexusMemoryServer {
    fn server_id(&self) -> &str {
        "nexus-memory"
    }

    fn domain_summary(&self) -> &str {
        "Four-tier memory (session, project_passport, project_memory, global_memory) with anti-poisoning quarantine and path-anchor liveness checks."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-memory",
                "memory_read",
                "Read memory records across session, project_passport, project_memory, and global_memory tiers.",
                json!({
                    "type": "object",
                    "properties": {
                        "memory_id": { "type": "string" },
                        "tier": { "type": "string", "enum": ["session", "project_passport", "project_memory", "global_memory"] },
                        "status": { "type": "string", "enum": ["active", "superseded", "stale", "quarantined"] }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-memory",
                "memory_propose",
                "Propose a structured memory record subject to anti-poisoning injection detection and CoreRule origin quarantine.",
                json!({
                    "type": "object",
                    "required": ["tier", "kind", "title", "summary_card", "full_body"],
                    "properties": {
                        "tier": { "type": "string", "enum": ["session", "project_passport", "project_memory", "global_memory"] },
                        "kind": { "type": "string", "enum": ["core_rule", "preference", "architecture", "gotcha", "procedure"] },
                        "title": { "type": "string" },
                        "summary_card": { "type": "string", "maxLength": 280 },
                        "full_body": { "type": "string" },
                        "path_globs": { "type": "array", "items": { "type": "string" } },
                        "evidence_anchor": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-memory",
                "memory_recall",
                "Recall active memories matching query/path globs while auto-evicting stale missing file anchors.",
                json!({
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "tier": { "type": "string" },
                        "active_path": { "type": "string" }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-memory",
                "memory_verify",
                "Human verification endpoint to promote or quarantine memory entries.",
                json!({
                    "type": "object",
                    "required": ["memory_id", "status"],
                    "properties": {
                        "memory_id": { "type": "string" },
                        "status": { "type": "string", "enum": ["active", "superseded", "stale", "quarantined"] }
                    }
                }),
                false,
            ),
        ]
    }

    async fn call_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        args: Value,
    ) -> Result<Value, McpError> {
        match tool_name {
            "memory_read" => self.handle_read(ctx, args),
            "memory_propose" => self.handle_propose(ctx, args),
            "memory_recall" => self.handle_recall(ctx, args),
            "memory_verify" => self.handle_verify(ctx, args),
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}

fn entry_visible_to_context(entry: &TieredMemoryEntry, ctx: &McpCallContext) -> bool {
    match entry.tier {
        MemoryTier::Session => entry.session_id.as_ref() == Some(&ctx.session_id),
        MemoryTier::ProjectPassport | MemoryTier::ProjectMemory => {
            entry.record.project_id == ctx.project_id
        }
        MemoryTier::GlobalMemory => true,
    }
}

fn extract_relative_anchor_path(anchor: &str) -> Option<String> {
    let trimmed = anchor.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("commit:")
        || trimmed.starts_with("symbol:")
    {
        return None;
    }

    let without_scheme = trimmed.strip_prefix("file:").unwrap_or(trimmed);
    let without_frag = without_scheme
        .split_once('#')
        .map(|(p, _)| p)
        .unwrap_or(without_scheme);
    let path_part = match without_frag.rsplit_once(':') {
        Some((prefix, line_spec))
            if !prefix.is_empty()
                && line_spec
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '-') =>
        {
            prefix
        }
        _ => without_frag,
    };

    let candidate = Path::new(path_part);
    if candidate.is_absolute() {
        return None;
    }
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return None;
    }
    (!path_part.is_empty()).then(|| path_part.to_string())
}

fn matches_any_glob(globs: &[String], target_path: &str) -> bool {
    let mut builder = GlobSetBuilder::new();
    let mut valid_any = false;
    for pat in globs {
        if let Ok(g) = Glob::new(pat) {
            builder.add(g);
            valid_any = true;
        }
    }
    if !valid_any {
        return true;
    }
    builder
        .build()
        .map(|set| set.is_match(target_path))
        .unwrap_or(false)
}

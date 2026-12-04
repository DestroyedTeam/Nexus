//! Frozen canonical domain types shared across `nexusd`, `nexus-cli`, `nexus-desktop`,
//! built-in MCP servers, and the benchmark harness (`GT-01` .. `GT-07`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use ulid::Ulid;

pub const APP_NAMESPACE: &str = "dev.nexus.harness";
pub const PROTOCOL_VERSION: u32 = 1;

macro_rules! define_id {
    ($name:ident, $prefix:literal) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new() -> Self {
                Self(format!("{}_{}", $prefix, Ulid::new()))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

define_id!(SessionId, "ses");
define_id!(ProjectId, "prj");
define_id!(SubAgentRunId, "sub");
define_id!(MemoryId, "mem");
define_id!(CommandId, "cmd");
define_id!(ApprovalId, "apr");
define_id!(EffectId, "eff");
define_id!(MailboxMessageId, "mbx");

/// Caller trust origin resolved by `nexusd` using macOS `LOCAL_PEERTOKEN` (`audit_token_t`),
/// process ancestry tracing, and controlling TTY device inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CallerOrigin {
    /// Verified human-operated CLI terminal or signed `Nexus.app` Desktop window.
    VerifiedHumanSurface,
    /// Process descended from an Agent `pty_exec` / external MCP subtree or `nexus-pty-shim` TTY.
    AgentSubprocess,
    /// Dedicated E2E harness presenting an ephemeral `NEXUS_E2E_SESSION_TOKEN`.
    VerifiedE2eHarness,
    /// Unauthenticated or suspicious peer rejected from privileged actions.
    Untrusted,
}

/// Three-tier non-bypassable configuration & mutation risk classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigRiskLevel {
    /// Safe settings: auto-applied after schema check with versioned instant rollback.
    L0Safe,
    /// Sensitive settings: pauses StateGraph and opens native human Approval Card.
    L1Sensitive,
    /// Forbidden to AI/MCP: hard-rejected at MCP boundary; requires Touch ID / system password in Desktop.
    L2Forbidden,
}

/// DSH-inspired explainable metadata attached to every configuration field (bilingual zh-CN + en-US).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigFieldMeta {
    pub path: Vec<String>,
    pub title: String,
    #[serde(default)]
    pub title_en: String,
    pub description_zh: String,
    #[serde(default)]
    pub description_en: String,
    pub risk_level: ConfigRiskLevel,
    pub is_secret: bool,
    pub volatile_hot_reload: bool,
}

/// Redacted write-only credential sidecar summary exposed over UDS (`SealSecret` / `ListSecretSidecars`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecretSidecarSummary {
    pub cred_id: String,
    pub provider_scope: String,
    pub created_by: String,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub fingerprint_prefix: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ConfigPatchOp {
    Set {
        path: Vec<String>,
        value: serde_json::Value,
    },
    Unset {
        path: Vec<String>,
    },
}

/// Five semantic model routing roles (role-based model pool).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    SessionPrimary,
    SubagentExplore,
    SubagentImplement,
    SubagentReview,
    BackgroundUtility,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Idle,
    Running,
    InterruptedAwaitingApproval,
    Paused,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSummary {
    pub session_id: SessionId,
    pub project_id: ProjectId,
    pub title: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub status: SessionStatus,
    pub state_rev: u64,
    pub last_ledger_seq: u64,
    pub last_stream_seq: u64,
    pub updated_at_ms: i64,
}

/// Strictly bounded minimal context slice passed to a Clean-Room SubAgent.
/// Enforces zero implicit parent transcript inheritance to prevent Context Rot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContextSlice {
    pub objective: String,
    pub explicit_facts: Vec<String>,
    pub file_refs: Vec<FileSpanRef>,
    pub memory_snippets: Vec<String>,
    pub max_input_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileSpanRef {
    pub path: String,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubAgentRequest {
    pub run_id: SubAgentRunId,
    pub parent_session_id: SessionId,
    pub role: ModelRole,
    pub context_slice: ContextSlice,
    pub allowed_tools: Vec<String>,
    /// Disjoint file write whitelist; empty means strictly read-only.
    pub write_paths: Vec<String>,
    pub token_budget: u32,
    pub timeout_ms: u64,
    pub output_schema: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubAgentResult {
    pub run_id: SubAgentRunId,
    pub succeeded: bool,
    pub structured_output: serde_json::Value,
    pub artifact_blobs: Vec<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_ms: u64,
}

/// Four-tier memory classification (`Session` / `Projects` / `ProjectMemory` / `GlobalMemory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    Global,
    Project,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    CoreRule,
    Preference,
    Architecture,
    Gotcha,
    Procedure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Active,
    Superseded,
    Stale,
    Quarantined,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryRecord {
    pub memory_id: MemoryId,
    pub scope: MemoryScope,
    pub project_id: Option<ProjectId>,
    pub kind: MemoryKind,
    pub title: String,
    /// <= 280 chars concise card used for bounded proactive injection.
    pub summary_card: String,
    pub full_body: String,
    pub path_globs: Vec<String>,
    pub evidence_anchor: String,
    pub supersedes_id: Option<MemoryId>,
    pub confidence: f32,
    pub status: MemoryStatus,
    pub created_at_ms: i64,
    pub last_verified_ms: i64,
    pub hit_count: u64,
}

/// Two-phase write-ahead side-effect intent recorded BEFORE executing mutating tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectIntent {
    pub effect_id: EffectId,
    pub session_id: SessionId,
    pub superstep: u64,
    pub tool_name: String,
    pub idempotency_key: String,
    pub pre_file_hashes: BTreeMap<String, String>,
    pub payload_summary: String,
    pub recorded_at_ms: i64,
}

/// Post-execution commit paired with an `EffectIntent` plus independent `goal_verified` evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectCommit {
    pub effect_id: EffectId,
    pub succeeded: bool,
    pub goal_verified: bool,
    pub post_file_hashes: BTreeMap<String, String>,
    pub outcome_blob_hash: Option<String>,
    pub completed_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphNodeStatus {
    Pending,
    Running,
    Interrupted,
    Completed,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApprovalRequest {
    pub approval_id: ApprovalId,
    pub session_id: SessionId,
    pub expected_state_rev: u64,
    pub risk_level: ConfigRiskLevel,
    pub title: String,
    pub summary: String,
    pub diff_preview: Option<String>,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    ApproveOnce,
    ApproveForSession,
    Deny,
}

/// Built-in telemetry fields frozen from Phase 0 to drive `GT-01` .. `GT-08` benchmark reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BenchmarkMetrics {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub checkpoint_restore_us: u64,
    pub idempotency_hit_count: u64,
    pub policy_intercept_l1_count: u64,
    pub policy_intercept_l2_count: u64,
    pub ipc_catchup_ms: u64,
}

/// Ordered configuration revision summary returned by `nexusd` (`ConfigHistory`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigRevisionSummary {
    pub revision: u64,
    pub generation: u64,
    pub risk_level: ConfigRiskLevel,
    pub author_surface: String,
    pub summary: String,
}

/// Runtime status descriptor for built-in and external MCP servers returned by `nexusd`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpServerStatusSummary {
    pub name: String,
    pub transport: String,
    pub lazy_tier: String,
    pub status: String,
    pub tool_count: usize,
    pub summary: String,
}

/// Plugin / skill / registry package summary returned by `nexusd`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluginStatusSummary {
    pub id: String,
    pub format: String,
    pub installed: bool,
    pub hooks_count: u8,
    pub description: String,
}

/// Health, discovery, lease, and policy telemetry for Nexus's Native Computer Use (RWI) substrate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ComputerUseSubstrateStatus {
    pub enabled: bool,
    pub preferred_substrate: String,
    pub rwi_binary_path: String,
    pub rwi_profile_path: String,
    pub rwi_binary_found: bool,
    pub rwi_profile_found: bool,
    pub rwi_agent_running: bool,
    pub rwi_version: Option<String>,
    pub tool_count: usize,
    pub paired_devices: Vec<String>,
    pub active_leases: Vec<String>,
    pub self_tamper_lock: bool,
    pub live_hud_default: bool,
    pub notes: Vec<String>,
}

/// Deterministic routing decision asserting RWI as default primary Computer Use substrate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ComputerUseRouteDecision {
    pub computer_use_required: bool,
    pub preferred_substrate: String,
    pub server_id: String,
    pub matched_signals: Vec<String>,
    pub recommended_tools: Vec<String>,
    pub deprioritized_fallbacks: Vec<String>,
    pub policy_summary: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_carry_expected_prefixes() {
        assert!(SessionId::new().as_str().starts_with("ses_"));
        assert!(ProjectId::new().as_str().starts_with("prj_"));
        assert!(SubAgentRunId::new().as_str().starts_with("sub_"));
        assert!(ApprovalId::new().as_str().starts_with("apr_"));
    }

    #[test]
    fn risk_levels_order_strictly() {
        assert!(ConfigRiskLevel::L0Safe < ConfigRiskLevel::L1Sensitive);
        assert!(ConfigRiskLevel::L1Sensitive < ConfigRiskLevel::L2Forbidden);
    }
}

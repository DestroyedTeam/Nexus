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
define_id!(SectionId, "sec");
define_id!(QuestionId, "qst");
define_id!(ArtifactId, "art");
define_id!(PermissionRuleId, "prm");
define_id!(DiffBatchId, "dfb");
define_id!(QueuedPromptId, "que");
define_id!(AnnotationId, "ann");
define_id!(PlanId, "pln");
define_id!(GoalId, "gol");
define_id!(BgTaskId, "bgt");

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

/// Whether a configuration key takes effect immediately via hot reload or requires restarting `nexusd`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigApplyMode {
    HotReload,
    RestartRequired,
}

impl ConfigApplyMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HotReload => "hot_reload",
            Self::RestartRequired => "restart_required",
        }
    }
}

pub fn default_hot_reload_mode() -> ConfigApplyMode {
    ConfigApplyMode::HotReload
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
    #[serde(default = "default_hot_reload_mode")]
    pub apply_mode: ConfigApplyMode,
    #[serde(default)]
    pub category: String,
}

/// One-click performance / appearance / SubAgent governance preset profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsPresetSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub apply_mode: ConfigApplyMode,
    pub patches: Vec<(String, serde_json::Value)>,
    pub subagent_governance: SubAgentGovernanceConfig,
}

/// Runtime status of `restart_required` configuration keys waiting for a `nexusd` restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DaemonRestartStatus {
    pub restart_required: bool,
    pub pending_keys: Vec<String>,
    pub daemon_boot_id: String,
}

/// Canonical three-tier game-style settings presets shared by `nexusd`, CLI, and Desktop.
pub fn builtin_settings_presets() -> Vec<SettingsPresetSummary> {
    vec![
        SettingsPresetSummary {
            id: "eco_battery".to_string(),
            name: "轻量省电 (Eco Battery)".to_string(),
            description: "降低 GPU 动效与背景渲染开销，优先紧凑排版与轻量 SubAgent 配额，适合续航与低噪办公。".to_string(),
            apply_mode: ConfigApplyMode::HotReload,
            patches: vec![
                ("ui.material".to_string(), serde_json::json!("neural-console")),
                ("ui.reduce_motion".to_string(), serde_json::json!(true)),
                ("ui.gpu_budget".to_string(), serde_json::json!("low")),
                ("ui.performance_profile".to_string(), serde_json::json!("eco_battery")),
                ("ui.composer_density".to_string(), serde_json::json!("compact")),
                ("context.compaction_threshold_pct".to_string(), serde_json::json!(75)),
            ],
            subagent_governance: SubAgentGovernanceConfig {
                max_depth: 2,
                max_concurrent_per_session: 2,
                max_total_per_session: 8,
            },
        },
        SettingsPresetSummary {
            id: "balanced_flagship".to_string(),
            name: "均衡旗舰 (Balanced Flagship)".to_string(),
            description: "Liquid Glass 材质、流畅过渡动效与均衡多代理并发配额，兼顾观感与工程吞吐。".to_string(),
            apply_mode: ConfigApplyMode::HotReload,
            patches: vec![
                ("ui.material".to_string(), serde_json::json!("liquid-glass")),
                ("ui.reduce_motion".to_string(), serde_json::json!(false)),
                ("ui.gpu_budget".to_string(), serde_json::json!("balanced")),
                ("ui.performance_profile".to_string(), serde_json::json!("balanced_flagship")),
                ("ui.composer_density".to_string(), serde_json::json!("comfortable")),
                ("context.compaction_threshold_pct".to_string(), serde_json::json!(82)),
            ],
            subagent_governance: SubAgentGovernanceConfig {
                max_depth: 3,
                max_concurrent_per_session: 6,
                max_total_per_session: 24,
            },
        },
        SettingsPresetSummary {
            id: "geek_max".to_string(),
            name: "极客全开 (Geek Max)".to_string(),
            description: "满血视觉预算、高密度信息流与最高 5 层 / 10 并发 SubAgent 调度配额，面向复杂多仓库攻坚。".to_string(),
            apply_mode: ConfigApplyMode::HotReload,
            patches: vec![
                ("ui.material".to_string(), serde_json::json!("liquid-glass")),
                ("ui.reduce_motion".to_string(), serde_json::json!(false)),
                ("ui.gpu_budget".to_string(), serde_json::json!("high")),
                ("ui.performance_profile".to_string(), serde_json::json!("geek_max")),
                ("ui.composer_density".to_string(), serde_json::json!("compact")),
                ("context.compaction_threshold_pct".to_string(), serde_json::json!(90)),
            ],
            subagent_governance: SubAgentGovernanceConfig {
                max_depth: 5,
                max_concurrent_per_session: 10,
                max_total_per_session: 48,
            },
        },
    ]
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


/// Four-tier runtime permission posture selectable per session in CLI & Desktop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Strictly read-only research & planning; file edits and mutating commands are blocked.
    Plan,
    /// Default balanced mode: prompts human approval for mutating edits, shell, and L1 RWI.
    #[default]
    Ask,
    /// Auto-applies 2PC CAS workspace file edits while still gating destructive shell & L1 RWI.
    AutoEdit,
    /// Autonomous execution within immutable L2 macOS Seatbelt & self-tamper safety baselines.
    FullAccess,
}

impl PermissionMode {
    #[allow(non_upper_case_globals)] pub const PlanReadOnly: Self = Self::Plan;
    #[allow(non_upper_case_globals)] pub const AutoAcceptEdits: Self = Self::AutoEdit;
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TurnUsageSummary {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub estimated_cost_usd: f64,
    pub model_id: String,
    pub ttft_ms: u64,
    pub llm_duration_ms: u64,
    pub tool_duration_ms: u64,
    pub tool_calls_count: u32,
    pub supersteps: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePressureLevel { Normal, Warning60, Paused80, Killed95 }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResourceGuardConfig { pub max_tree_rss_bytes: u64, pub sample_interval_ms: u64, pub max_open_fds: u32, pub max_child_procs: u32, pub reap_detached_sessions: bool }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResourcePressureEvent { pub pid: u32, pub pgid: u32, pub tree_rss_bytes: u64, pub slope_bytes_per_sec: f64, pub level: ResourcePressureLevel, pub culprit_pid: Option<u32>, pub culprit_cmd: Option<String> }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StuckClass { RepeatedToolCall, AlternatingLoop, IdleMonologue, PersistentError, NoProgress }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObserverAction { Continue, InjectSteer, EscalateOracle, PauseForHuman, AbortTurn }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ObserverInterventionEvent { pub stuck_class: StuckClass, pub action: ObserverAction, pub detail: String }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SseStallPolicy { pub idle_timeout_ms: u64, pub max_retries: u32 }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelOptionSchema {
    pub model_id: String, pub provider: String, pub context_window: u64, pub max_output_tokens: u64,
    pub reasoning_efforts: Vec<String>, pub service_tiers: Vec<String>, pub verbosities: Vec<String>,
    pub supports_thinking_budget: bool, pub supports_vision: bool, pub supports_pdf: bool, pub supports_prompt_caching: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub owned_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub modalities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub supports_reasoning: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub supports_tool_call: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub pricing_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub pricing_completion: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub pricing_cache_read: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub catalog_source: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelRuntimeOptions { pub reasoning_effort: Option<String>, pub service_tier: Option<String>, pub verbosity: Option<String>, pub thinking_budget_tokens: Option<u32>, pub temperature: Option<f32> }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CacheTelemetryWarning { pub message: String, pub model_id: Option<String> }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputDisclosureLevel { Compact, Balanced, Verbose }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolIconKind { Lucide, Emoji, AssetPath }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolIconSpec { pub kind: ToolIconKind, pub value: String, pub accent_color: Option<String> }

/// Automatic provenance of a resolved tool icon (MCP service, Skill metadata, RWI dynamic app, or built-in semantic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolIconSource {
    RwiDynamicApp,
    McpService,
    SkillMetadata,
    BuiltinSemantic,
}

/// Automatically resolved runtime icon metadata for a tool call (never manually configured by users).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolIconRuntimeMeta {
    pub tool_name: String,
    pub source: ToolIconSource,
    /// Optional `data:` URI or HTTPS icon URL extracted from RWI target app, MCP manifest, or Skill assets.
    #[serde(default)]
    pub icon_url: Option<String>,
    /// Semantic Lucide icon name fallback (e.g. `"terminal"`, `"file-code"`, `"globe"`, `"plug"`, `"sparkles"`).
    pub semantic_icon: String,
    /// Optional target app, MCP server, or skill display label (e.g. `"Safari"`, `"Xcode"`, `"nexus-rag"`).
    #[serde(default)]
    pub target_label: Option<String>,
    /// Optional accent hex color for subtle semantic tinting.
    #[serde(default)]
    pub accent_color: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptXRaySegment { pub layer: String, pub text: String, pub token_count: u64, pub truncated: bool }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptXRayReport { pub segments: Vec<PromptXRaySegment>, pub truncation_warnings: Vec<String> }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HtmlCardSpec { pub title: String, pub html: String, pub height_px: u32, pub sandbox_policy: String }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleTrigger { Interval { every_ms: u64 }, Cron { expr: String }, Once { run_at_ms: i64 }, FileEvent { glob: String } }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduledTaskRecord { pub task_id: String, pub title: String, pub trigger: ScheduleTrigger, pub enabled: bool }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarketplaceSearchQuery { pub query: String, pub limit: Option<u32> }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SupplyChainAuditReport { pub passed: bool, pub risk_score: f32, pub findings: Vec<String>, pub unicode_tag_injection_stripped: bool, pub sha256: String }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffHunkDecision { Accept, Reject }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApplyDiffHunkDecision { pub session_id: SessionId, pub batch_id: DiffBatchId, pub file_path: String, pub hunk_index: u32, pub decision: DiffHunkDecision, pub persist_to_disk: bool }
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionBudget { pub max_tokens: Option<u64>, pub max_cost_usd: Option<f64> }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Allow,
    Ask,
    Deny,
}

/// Persistent granular allow/ask/deny tool permission rule (e.g. `pty_exec` + `cargo test*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolPermissionRule {
    pub rule_id: PermissionRuleId,
    pub tool_pattern: String,
    pub argument_pattern: Option<String>,
    pub decision: PermissionDecision,
    /// `"global"` or a specific `project_id` / `session_id`.
    pub scope: String,
    pub note: String,
    pub created_at_ms: i64,
}

/// Workspace project descriptor for Projects -> Sections -> Sessions hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRecord {
    pub project_id: ProjectId,
    pub name: String,
    pub root_path: String,
    pub git_branch: Option<String>,
    pub updated_at_ms: i64,
}

/// User-defined collapsible sidebar folder/section grouping sessions inside a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SectionRecord {
    pub section_id: SectionId,
    pub project_id: ProjectId,
    pub name: String,
    pub sort_order: i32,
    pub collapsed: bool,
    pub updated_at_ms: i64,
}

/// Extended V2 session metadata kept alongside `SessionSummary` to preserve wire compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionOrganizationMeta {
    pub session_id: SessionId,
    pub section_id: Option<SectionId>,
    pub parent_session_id: Option<SessionId>,
    pub forked_from_ledger_seq: Option<u64>,
    pub permission_mode: PermissionMode,
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    pub active_subagents: Vec<SubAgentRunId>,
}

/// Local Git branch descriptor returned inside `GitWorkspaceStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitBranchInfo {
    pub name: String,
    pub is_current: bool,
    #[serde(default)]
    pub upstream: Option<String>,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
}

/// Active Git worktree entry returned inside `GitWorkspaceStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitWorktreeEntry {
    pub path: String,
    #[serde(default)]
    pub branch: Option<String>,
    pub head: String,
    pub is_main: bool,
    pub is_detached: bool,
}

/// Single changed working-tree / staged file entry returned inside `GitWorkspaceStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitChangedFile {
    pub path: String,
    pub status: String,
    pub staged: bool,
}

/// Aggregated workspace Git status, branch list, worktree list, and changed files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitWorkspaceStatus {
    pub workspace_root: String,
    pub is_git_repo: bool,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub head_short: Option<String>,
    pub is_dirty: bool,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub untracked_count: usize,
    #[serde(default)]
    pub branches: Vec<GitBranchInfo>,
    #[serde(default)]
    pub worktrees: Vec<GitWorktreeEntry>,
    #[serde(default)]
    pub changed_files: Vec<GitChangedFile>,
}

/// Single option in an interactive `AskUserQuestion` clarification prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UserQuestionOption {
    pub label: String,
    pub description: String,
}

/// One question card inside an `AskUserQuestion` turn pause.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UserQuestionItem {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<UserQuestionOption>,
    pub multi_select: bool,
}

/// Structured clarification request emitted by the agent to both CLI TUI and macOS Desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UserQuestionRequest {
    pub question_id: QuestionId,
    pub session_id: SessionId,
    pub title: String,
    pub questions: Vec<UserQuestionItem>,
    pub created_at_ms: i64,
}

/// User response to one item in a `UserQuestionRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UserQuestionAnswer {
    pub question_item_id: String,
    pub selected_labels: Vec<String>,
    pub freeform_text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Denied,
}

/// Structured inline tool execution card emitted to CLI & Desktop streams.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolCallTrace {
    pub call_id: String,
    pub tool_name: String,
    pub summary: String,
    pub arguments_preview: Option<String>,
    pub output_preview: Option<String>,
    pub status: ToolCallStatus,
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superstep: Option<u32>,
}

/// Per-file unified diff & CAS hash pair inside a 2PC `StagedDiffBatchSummary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StagedFileDiff {
    pub path: String,
    pub before_sha256: Option<String>,
    pub after_sha256: Option<String>,
    pub unified_diff: String,
    pub added_lines: usize,
    pub removed_lines: usize,
}

/// Atomic 2PC edit batch summary enabling one-click diff inspection and instant rollback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StagedDiffBatchSummary {
    pub batch_id: DiffBatchId,
    pub session_id: SessionId,
    pub label: String,
    pub files: Vec<StagedFileDiff>,
    pub rollback_available: bool,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Markdown,
    Html,
    Mermaid,
    Code,
    Image,
    Diff,
}

/// First-class persistent session artifact rendered in the Desktop Artifacts & Preview workbench.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactRecord {
    pub artifact_id: ArtifactId,
    pub session_id: SessionId,
    pub title: String,
    pub kind: ArtifactKind,
    pub language: Option<String>,
    pub content: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Live circuit-breaker, cooldown, retry, and token/billing health snapshot per model slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderHealthEntry {
    pub provider_id: String,
    pub model_id: String,
    pub role: ModelRole,
    pub healthy: bool,
    pub in_cooldown: bool,
    pub cooldown_remaining_ms: u64,
    pub consecutive_failures: u32,
    pub total_requests: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub last_error: Option<String>,
}

/// Hybrid BM25 + Vector + Rerank RAG search hit returned by `nexus-rag`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RagHitSummary {
    pub chunk_id: String,
    pub source_path: String,
    pub heading: Option<String>,
    pub snippet: String,
    pub score: f32,
    pub bm25_rank: Option<usize>,
    pub vector_rank: Option<usize>,
    pub rerank_score: Option<f32>,
}

/// Knowledge-base index statistics for `nexus-rag`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RagIndexStats {
    pub total_documents: usize,
    pub total_chunks: usize,
    pub embedding_provider: String,
    pub embedding_dimensions: usize,
    pub last_indexed_at_ms: i64,
}

/// Structured citation entry returned by `nexus-web` `web_search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WebSearchResultItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub source: String,
}


/// Multimodal or file attachment submitted alongside a user prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptAttachment {
    /// `"image"` or `"file"`
    pub kind: String,
    pub name: String,
    pub mime_type: String,
    /// Optional base64-encoded bytes (validated before forwarding to provider).
    #[serde(default)]
    pub data_base64: Option<String>,
    /// Optional workspace-relative or absolute file path.
    #[serde(default)]
    pub file_path: Option<String>,
}

/// Queued follow-up prompt waiting in FIFO order behind an active running turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QueuedPromptRecord {
    pub queue_id: QueuedPromptId,
    pub session_id: SessionId,
    pub prompt: String,
    #[serde(default)]
    pub attachments: Vec<PromptAttachment>,
    pub position: usize,
    pub created_at_ms: i64,
}

/// Real-time weighted annotation / pinned constraint shaping active turn context priority.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionAnnotation {
    pub annotation_id: AnnotationId,
    pub session_id: SessionId,
    pub text: String,
    /// Priority multiplier (`0.1..=5.0`; higher weight sorts earlier and survives compaction).
    pub weight: f32,
    pub pinned: bool,
    /// `"session"` or `"project"`
    pub scope: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Transparent 7-bucket context window accounting (Claude Code `/context` + OpenCode parity).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContextWindowBreakdown {
    pub model_id: String,
    pub max_context_tokens: u64,
    pub system_prompt_tokens: u64,
    pub pinned_and_annotations_tokens: u64,
    pub skills_and_memory_tokens: u64,
    pub tools_and_mcp_tokens: u64,
    pub conversation_history_tokens: u64,
    pub tool_outputs_tokens: u64,
    pub reserved_output_headroom: u64,
    pub total_used_tokens: u64,
    pub utilization_pct: f32,
    pub compaction_threshold_pct: u8,
    pub compaction_epoch: u64,
    pub compacted_through_ledger_seq: u64,
    #[serde(default)]
    pub instruction_sources: Vec<String>,
}

/// Transparent cumulative token & cost accounting for a session (`/cost`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionCostSummary {
    pub session_id: SessionId,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_cache_creation_tokens: u64,
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub by_model_tokens: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TodoStepStatus {
    Pending,
    InProgress,
    Completed,
    Skipped,
    Failed,
}

/// Live task checklist entry emitted by `todo_write` / `update_steps`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TodoStepItem {
    pub id: String,
    pub title: String,
    pub status: TodoStepStatus,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Draft,
    AwaitingApproval,
    Approved,
    Rejected,
    Executing,
    Completed,
}

/// Structured Plan artifact proposed in Plan mode for human approval before execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanDraftRecord {
    pub plan_id: PlanId,
    pub session_id: SessionId,
    pub title: String,
    pub markdown: String,
    #[serde(default)]
    pub steps: Vec<TodoStepItem>,
    pub target_execution_mode: PermissionMode,
    pub status: PlanStatus,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Autonomous `/goal` verification loop contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalSpec {
    pub goal_id: GoalId,
    pub session_id: SessionId,
    pub objective: String,
    #[serde(default)]
    pub verification_command: Option<String>,
    pub max_iterations: u32,
    pub current_iteration: u32,
    pub active: bool,
    pub achieved: bool,
    #[serde(default)]
    pub last_evidence: Option<String>,
}

/// Rewind scope for `/undo` / `UndoLastTurn`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RewindScope {
    #[default]
    CodeAndConversation,
    CodeOnly,
    ConversationOnly,
}

/// Discoverable executable `SKILL.md` descriptor returned by `ListSkills`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkillSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source_format: String,
    pub source_path: String,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    pub enabled: bool,
}

/// External MCP 2025-03-26 server transport configuration (`stdio` or Streamable HTTP/SSE).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExternalMcpTransport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

/// User-configured external MCP server persisted across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExternalMcpServerConfig {
    pub server_id: String,
    pub transport: ExternalMcpTransport,
    pub enabled: bool,
    pub auto_start: bool,
    #[serde(default)]
    pub description: String,
}

/// MCP 2025-03-26 Resource descriptor (`resources/list`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpResourceDescriptor {
    pub server_id: String,
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

/// MCP 2025-03-26 Prompt template descriptor (`prompts/list`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpPromptDescriptor {
    pub server_id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub arguments: Vec<String>,
}

/// Active or recently exited background PTY task descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackgroundTaskSummary {
    pub task_id: String,
    #[serde(default)]
    pub session_id: Option<SessionId>,
    pub command: String,
    pub running: bool,
    #[serde(default)]
    pub exit_code: Option<i32>,
    pub started_at_ms: i64,
    #[serde(default)]
    pub output_tail: String,
}

/// Live or completed Clean-Room SubAgent descriptor for `ListSubAgents`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubAgentRunSummary {
    pub run_id: SubAgentRunId,
    pub parent_session_id: SessionId,
    pub role: ModelRole,
    pub objective: String,
    pub status: String,
    #[serde(default)]
    pub write_paths: Vec<String>,
    pub started_at_ms: i64,
    #[serde(default)]
    pub finished_at_ms: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
}

/// Configurable recursive SubAgent governance bounds (depth, concurrency, and per-session total).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SubAgentGovernanceConfig {
    pub max_depth: u8,
    pub max_concurrent_per_session: u16,
    pub max_total_per_session: u16,
}

impl Default for SubAgentGovernanceConfig {
    fn default() -> Self {
        Self {
            max_depth: 3,
            max_concurrent_per_session: 6,
            max_total_per_session: 24,
        }
    }
}

/// Recursive SubAgent tree node returned by `ListSubAgentTree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SubAgentTreeNode {
    pub run_id: SubAgentRunId,
    pub parent_run_id: Option<SubAgentRunId>,
    pub session_id: SessionId,
    pub depth: u8,
    pub role: ModelRole,
    pub status: String,
    pub summary: Option<String>,
    pub token_usage_in: u64,
    pub token_usage_out: u64,
    pub created_at_ms: i64,
    pub finished_at_ms: Option<i64>,
    pub children: Vec<SubAgentRunId>,
    #[serde(default)]
    pub output_log: Option<String>,
}

impl Default for SubAgentTreeNode {
    fn default() -> Self {
        Self {
            run_id: SubAgentRunId::default(),
            parent_run_id: None,
            session_id: SessionId::default(),
            depth: 1,
            role: ModelRole::SubagentExplore,
            status: "running".to_string(),
            summary: None,
            token_usage_in: 0,
            token_usage_out: 0,
            created_at_ms: 0,
            finished_at_ms: None,
            children: Vec::new(),
            output_log: None,
        }
    }
}

/// Three-source workspace project initialization mode for `InitWorkspaceProject`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectInitKind {
    CloneGit,
    AttachLocal,
    InitBlank,
}

/// Full-text SQLite FTS5 session search hit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSearchHit {
    pub session_id: SessionId,
    pub title: String,
    pub ledger_seq: u64,
    pub snippet: String,
    pub score: f32,
}

/// Companion durable metadata for a scheduled task (keeps frozen `ScheduledTaskRecord` untouched).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduledTaskMeta {
    pub task_id: String,
    pub prompt: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    pub updated_at_ms: i64,
}

/// Enriched scheduled task view combining frozen `ScheduledTaskRecord`, metadata, and live runtime state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduledTaskEnriched {
    pub record: ScheduledTaskRecord,
    pub prompt: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub next_run_at_ms: Option<i64>,
    #[serde(default)]
    pub last_run_at_ms: Option<i64>,
    pub last_run_status: String,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_session_id: Option<String>,
    pub run_count: u64,
}

/// Durable per-project workspace policy persisted by `InitWorkspaceProject`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectWorkspaceConfig {
    pub project_id: String,
    pub worktree_by_default: bool,
    #[serde(default)]
    pub init_script: Option<String>,
    pub updated_at_ms: i64,
}

/// Pull Request summary returned by `PrList` / `PrCreate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PullRequestSummary {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub url: String,
    pub author: String,
    pub head_branch: String,
    pub base_branch: String,
    pub is_draft: bool,
    #[serde(default)]
    pub review_decision: Option<String>,
    #[serde(default)]
    pub checks_summary: Option<String>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub linked_session_id: Option<String>,
}

/// Single CI check status entry inside `PullRequestDetail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PullRequestCheckItem {
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub details_url: Option<String>,
}

/// Review or issue comment entry inside `PullRequestDetail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PullRequestReviewComment {
    pub author: String,
    pub body: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub state: Option<String>,
}

/// Rich Pull Request detail returned by `PrDetail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PullRequestDetail {
    pub summary: PullRequestSummary,
    pub body: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    #[serde(default)]
    pub changed_files: u64,
    #[serde(default)]
    pub mergeable: Option<String>,
    #[serde(default)]
    pub checks: Vec<PullRequestCheckItem>,
    #[serde(default)]
    pub comments: Vec<PullRequestReviewComment>,
    #[serde(default)]
    pub diff_preview: Option<String>,
}

/// Isolated PR checkout worktree & optional linked review session returned by `PrCheckoutWorktree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrCheckoutWorktreeInfo {
    pub pr_number: u64,
    pub branch: String,
    pub worktree_path: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub pr_url: Option<String>,
    #[serde(default)]
    pub pr_title: Option<String>,
}

/// Comment entry on a GitHub Issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitHubIssueComment {
    pub author: String,
    pub body: String,
    #[serde(default)]
    pub created_at: String,
}

/// GitHub Issue summary returned by `IssueList` / `IssueCreate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitHubIssueSummary {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub url: String,
    pub author: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub assignees: Vec<String>,
    #[serde(default)]
    pub comments_count: u64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub linked_session_id: Option<String>,
}

/// Isolated worktree + Nexus session created for a GitHub Issue (`IssueOpenWorktreeSession`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IssueWorktreeSessionInfo {
    pub issue_number: u64,
    pub branch: String,
    pub worktree_path: String,
    pub session_id: String,
    pub project_id: String,
    pub title: String,
}

/// Per-project aggregated token, cache-hit, and cost row in `UsageLeaderboardSnapshot`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectUsageRow {
    pub project_id: String,
    pub project_name: String,
    pub workspace_path: String,
    pub session_count: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_hit_pct: f64,
    pub estimated_cost_usd: f64,
    pub estimated_cache_savings_usd: f64,
    #[serde(default)]
    pub top_model: Option<String>,
    #[serde(default)]
    pub by_model_tokens: BTreeMap<String, u64>,
}

/// Daily token and cost aggregation point for the usage trend chart.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageDailyPoint {
    pub date: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
}

/// Global + per-project ranked token/cost/cache leaderboard returned by `UsageLeaderboard`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageLeaderboardSnapshot {
    pub window_days: u32,
    pub total_sessions: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_cache_creation_tokens: u64,
    pub cache_hit_pct: f64,
    pub estimated_cost_usd: f64,
    pub estimated_cache_savings_usd: f64,
    pub projects: Vec<ProjectUsageRow>,
    pub daily_trend: Vec<UsageDailyPoint>,
}

/// Redacted diagnostic bundle for About & automatic Feedback / crash reporting (`CollectDiagnostics`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiagnosticBundle {
    pub app_version: String,
    pub daemon_version: String,
    pub protocol_version: String,
    pub os: String,
    pub arch: String,
    pub daemon_boot_id: String,
    pub active_sessions: usize,
    pub pending_restart_keys: Vec<String>,
    pub github_repo: String,
    pub auto_prompt_on_crash: bool,
    pub recent_errors: Vec<String>,
    pub generated_at_ms: i64,
    pub markdown_summary: String,
}

/// Result of submitting (or dry-run previewing) a redacted GitHub Feedback Issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FeedbackIssueResult {
    pub submitted: bool,
    pub method: String,
    pub repo_slug: String,
    pub issue_url: String,
    #[serde(default)]
    pub issue_number: Option<u64>,
    pub fallback_url: String,
    pub redacted_body: String,
    pub message: String,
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

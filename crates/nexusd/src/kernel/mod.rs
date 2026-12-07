//! Track V2-A Core Harness Kernel for `nexusd`:
//! - `router`: persistent Magpie-first `RoleModelRouter` (retry/backoff/failover/circuit breaker)
//! - `rpc`: Projects / Sections / Session meta / Fork / Permissions / Artifacts / Rollback /
//!   AskUserQuestion / ProviderHealth / SubAgent RPCs
//! - `turn`: real `nexus-graph` `run_fast_loop_observed` agent turn with `GraphNodeTransition`s
//! - `tools`: four-mode permission gate, approvals + `ApproveForSession` cache, staged 2PC diff
//!   batches, `ask_user_question`, and `ToolCallObserved` traces
//! - `subagent`: `CleanRoomSubAgentScheduler` executor backed by the persistent router
//! - `v3_control`: V3 active-turn registry (`CancelTurn`), steering inbox, durable FIFO prompt
//!   queue, `SubmitPromptRich`
//! - `v3_context`: layered instructions, weighted annotations, 7-bucket context budget, cost,
//!   3-stage sliding window / compaction, cross-family model switch, `/btw`
//! - `v3_plan`: Plan mode, `todo_write`, `/goal` loop contract, `/undo`, `output_schema`
//! - `v3_session`: FTS5 session search / rename / export and async SubAgent management

pub(crate) mod router;
pub(crate) mod rpc;
pub(crate) mod subagent;
pub(crate) mod tools;
pub(crate) mod turn;
pub(crate) mod v3_context;
pub(crate) mod v3_control;
pub(crate) mod v3_plan;
pub(crate) mod v3_session;
pub(crate) mod v4_control_plane;
pub(crate) mod model_catalog;
pub(crate) mod v4_github;
pub(crate) mod v4_lsp;
pub(crate) mod v4_marketplace;
pub(crate) mod v4_scheduler;

use nexus_graph::CleanRoomSubAgentScheduler;
use nexus_policy::SessionApprovalCache;
use nexus_providers::{BillingLedger, RoleModelRouter, RouterConfig};
use nexus_types::{QuestionId, SessionId, SubAgentRunId, UserQuestionAnswer};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::oneshot;

/// In-flight `ask_user_question` card awaiting `ClientRequest::AnswerUserQuestion`.
pub(crate) struct PendingQuestion {
    pub session_id: SessionId,
    pub reply: oneshot::Sender<Vec<UserQuestionAnswer>>,
}

/// Persistent kernel state shared by every clone of `NexusEcosystemHub`.
pub(crate) struct KernelRuntime {
    /// Never rebuilt per turn: `SinkState` cooldowns, health counters, sticky cache and the
    /// `BillingLedger` survive across turns. Only role pools are refreshed on config change.
    pub router: Arc<RoleModelRouter>,
    /// Fingerprint of the vault/env inputs the current role pools were built from.
    pub pool_fingerprint: Mutex<Option<String>>,
    /// When set, role pools were installed programmatically and vault refresh is skipped.
    pub manual_pools: AtomicBool,
    pub subagents: CleanRoomSubAgentScheduler,
    pub pending_questions: Mutex<HashMap<QuestionId, PendingQuestion>>,
    pub approval_grants: Mutex<HashMap<SessionId, SessionApprovalCache>>,
    /// Live SubAgent runs per parent session (surfaced via `SessionOrganizationMeta`).
    pub active_subagents: Mutex<HashMap<SessionId, Vec<SubAgentRunId>>>,
    /// V3 mid-turn control, prompt queue, context accounting and tracked SubAgent state.
    pub v3: v3_control::V3Runtime,
    /// Resident real external LSP subprocess pool keyed by `(workspace_root, language)`.
    pub lsp: v4_lsp::LspPool,
}

impl KernelRuntime {
    pub fn new() -> Self {
        Self {
            router: Arc::new(RoleModelRouter::new(
                RouterConfig::default(),
                Arc::new(BillingLedger::new()),
            )),
            pool_fingerprint: Mutex::new(None),
            manual_pools: AtomicBool::new(false),
            subagents: CleanRoomSubAgentScheduler::new(),
            pending_questions: Mutex::new(HashMap::new()),
            approval_grants: Mutex::new(HashMap::new()),
            active_subagents: Mutex::new(HashMap::new()),
            v3: v3_control::V3Runtime::default(),
            lsp: v4_lsp::LspPool::default(),
        }
    }
}

/// Truncates `text` to at most `max_chars` characters (UTF-8 safe), appending `…` when cut.
pub(crate) fn bounded_preview(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// Lowercase hex SHA-256 of `bytes`.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Human-operated surfaces (CLI / Desktop / signed E2E harness) allowed to answer questions,
/// change permission posture, and edit permission rules. Agent subprocesses never are.
pub(crate) fn is_human_origin(origin: nexus_types::CallerOrigin) -> bool {
    matches!(
        origin,
        nexus_types::CallerOrigin::VerifiedHumanSurface
            | nexus_types::CallerOrigin::VerifiedE2eHarness
    )
}

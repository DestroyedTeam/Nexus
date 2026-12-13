//! V3 mid-turn runtime control for `nexusd`:
//! - per-session active-turn registry with a cooperative `CancellationToken` (`CancelTurn`),
//! - per-session turn lock guaranteeing `max_concurrent_turns == 1`,
//! - live steering inbox drained at the start of every superstep (`SteerTurn`),
//! - durable serialized FIFO prompt queue (`QueuePrompt` + list / edit / reorder / cancel /
//!   promote-to-steer) auto-drained by a per-session watcher whenever a turn ends,
//! - `SubmitPromptRich` (multimodal attachments + structured `output_schema`).

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use nexus_graph::CancellationToken;
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_session::{SessionActorHandle, SessionManager};
use nexus_storage::SessionDocKind;
use nexus_types::{
    CallerOrigin, CommandId, ContextWindowBreakdown, PermissionMode, PromptAttachment,
    QueuedPromptId, QueuedPromptRecord, SessionBudget, SessionCostSummary, SessionId,
    SessionStatus, SseStallPolicy, SubAgentGovernanceConfig, SubAgentRequest, SubAgentRunId,
    SubAgentRunSummary, SubAgentTreeNode,
};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const QUEUE_DOC_KEY: &str = "current";
pub(crate) const REORIENTATION_LEDGER_KEY: &str = "reorientation_ledger";

/// One live agent turn registered for cooperative cancellation.
pub(crate) struct ActiveTurn {
    pub turn_seq: u64,
    pub token: CancellationToken,
    pub cancel_reason: Mutex<Option<String>>,
    #[allow(dead_code)]
    pub started_at_ms: i64,
}

/// Live steering guidance waiting to be injected before the next LLM superstep.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct SteerItem {
    pub guidance: String,
    pub weight: f32,
    pub steered_by: String,
}

/// Rich per-turn options (`SubmitPromptRich` / queued attachments) consumed by the next turn
/// whose prompt matches.
#[derive(Debug, Clone, Default)]
pub(crate) struct TurnOptions {
    pub prompt: String,
    pub attachments: Vec<PromptAttachment>,
    pub output_schema: Option<Value>,
}

/// Per-run SubAgent model/effort/budget overrides carried from dispatch to `CanonicalRequest`.
#[derive(Debug, Clone, Default)]
pub(crate) struct SubAgentRunOptions {
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub service_tier: Option<String>,
    pub verbosity: Option<String>,
    pub thinking_budget_tokens: Option<u32>,
    pub max_steps: Option<usize>,
}

/// Tracked SubAgent run (`ListSubAgents` / `MessageSubAgent` / `KillSubAgent` / `ListSubAgentTree`).
pub(crate) struct SubAgentRunEntry {
    pub summary: SubAgentRunSummary,
    pub parent_run_id: Option<SubAgentRunId>,
    pub depth: u8,
    pub token_usage_in: u64,
    pub token_usage_out: u64,
    pub output_log: Option<String>,
    pub children: Vec<SubAgentRunId>,
    pub token: CancellationToken,
    pub inbox: Vec<String>,
}

/// V3 runtime state shared by every clone of `NexusEcosystemHub` (lives in `KernelRuntime`).
#[derive(Default)]
pub(crate) struct V3Runtime {
    turn_seq: AtomicU64,
    pub active_turns: Mutex<HashMap<SessionId, Arc<ActiveTurn>>>,
    turn_locks: Mutex<HashMap<SessionId, Arc<tokio::sync::Mutex<()>>>>,
    kick_locks: Mutex<HashMap<SessionId, Arc<tokio::sync::Mutex<()>>>>,
    pub plan_decisions: tokio::sync::Mutex<()>,
    pub steer_inbox: Mutex<HashMap<SessionId, Vec<SteerItem>>>,
    /// Loaded lazily from SQLite (`session_prompt_queue`) on first access per session.
    pub queues: Mutex<HashMap<SessionId, Vec<QueuedPromptRecord>>>,
    pub queued_schemas: Mutex<HashMap<QueuedPromptId, Value>>,
    queue_watchers: Mutex<HashSet<SessionId>>,
    pub turn_options: Mutex<HashMap<SessionId, VecDeque<TurnOptions>>>,
    pub last_breakdown: Mutex<HashMap<SessionId, ContextWindowBreakdown>>,
    /// Last routed `(model_id, model_family)` per session.
    pub last_model: Mutex<HashMap<SessionId, (String, String)>>,
    /// Cumulative cost ledger per session (mirrored into `session_runtime_state`).
    pub costs: Mutex<HashMap<SessionId, SessionCostSummary>>,
    /// Tool names used per session (kept hot across compaction epochs).
    pub used_tools: Mutex<HashMap<SessionId, HashSet<String>>>,
    pub sse_policies: Mutex<HashMap<SessionId, SseStallPolicy>>,
    pub budgets: Mutex<HashMap<SessionId, SessionBudget>>,
    pub permission_modes: Mutex<HashMap<SessionId, PermissionMode>>,
    pub subagent_runs: Mutex<HashMap<SubAgentRunId, SubAgentRunEntry>>,
    /// Idempotent emission gate guaranteeing `SubAgentCompleted` is committed at most once per
    /// `SubAgentRunId`, even under concurrent natural completion + cancellation/kill races.
    pub subagent_completed_emitted: Mutex<HashSet<SubAgentRunId>>,
    /// Cached recursive SubAgent governance bounds (persisted to `v4-subagent-governance.json`).
    pub subagent_governance: Mutex<Option<SubAgentGovernanceConfig>>,
    /// Monotonic per-session count of dispatched SubAgents (survives finished-run pruning).
    pub subagent_session_totals: Mutex<HashMap<SessionId, usize>>,
    /// Per-run model/effort/thinking/step overrides for SubAgent execution.
    pub subagent_options: Mutex<HashMap<SubAgentRunId, SubAgentRunOptions>>,
    /// Server-side observed file version ledger (eliminates LLM BLAKE3 bookkeeping tax).
    pub observation_ledger: nexus_tools::SessionObservationLedger,
    /// Optional per-session orthogonal `SandboxMode` override.
    pub session_sandbox_overrides: Mutex<HashMap<SessionId, nexus_policy::SandboxMode>>,
    /// Per-session runtime `/add-dir` allowed path grants.
    pub session_allowed_paths: Mutex<HashMap<SessionId, Vec<PathBuf>>>,
    /// Per-session server-tracked working directory (defaults to workspace_root).
    pub session_working_dirs: Mutex<HashMap<SessionId, PathBuf>>,
    /// Sessions currently executing in headless/scheduled mode (no interactive `ask_user_question`).
    pub headless_sessions: Mutex<HashSet<SessionId>>,
    /// Per-session DSH + Gemini CLI reorientation & periodic checkpoint engine.
    pub reorientation: Mutex<HashMap<SessionId, nexus_graph::ReorientationEngine>>,
    /// Pending model-visible `<progress_checkpoint>` / `<course_correction>` guidance produced
    /// by `ReorientationEngine::observe_action`, drained before the next superstep.
    pub pending_reorientation_guidance: Mutex<HashMap<SessionId, Vec<String>>>,
    /// Per-session hard stop gate set when `ReorientationEngine::observe_action` returns
    /// `DriftAction::StopAndAskUser`: halts further autonomous tool admission in the current turn
    /// until the human operator responds or starts a new turn.
    pub reorientation_stop_gate: Mutex<HashSet<SessionId>>,
}

impl V3Runtime {
    pub fn next_turn_seq(&self) -> u64 {
        self.turn_seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Atomically marks `run_id` as having emitted `SemanticEventPayload::SubAgentCompleted`.
    /// Returns `true` strictly once per `SubAgentRunId` (idempotent across concurrent callers).
    pub fn try_mark_subagent_completed_emitted(&self, run_id: &SubAgentRunId) -> bool {
        let mut emitted = self.subagent_completed_emitted.lock();
        emitted.insert(run_id.clone())
    }

    pub fn budget_exceeded(&self, session_id: &SessionId, prompt: &str) -> bool {
        let Some(budget) = self.budgets.lock().get(session_id).cloned() else { return false; };
        let spent_tokens = self.costs.lock().get(session_id).map(|c| c.total_input_tokens + c.total_output_tokens + c.total_cache_read_tokens + c.total_cache_creation_tokens).unwrap_or(0);
        let estimate = (prompt.chars().count() as u64 / 3).saturating_add(32);
        let spent_usd = self.costs.lock().get(session_id).map(|c| c.estimated_cost_usd).unwrap_or(0.0);
        budget.max_tokens.is_some_and(|limit| spent_tokens.saturating_add(estimate) > limit)
            || budget.max_cost_usd.is_some_and(|limit| spent_usd + estimate as f64 * 0.00001 > limit)
    }
}

enum KickOutcome {
    QueueEmpty,
    Busy,
    Dispatched,
}

fn err(code: &str, message: impl Into<String>) -> ServerResponse {
    ServerResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

fn session_not_found(session_id: &SessionId) -> ServerResponse {
    err(
        "SESSION_NOT_FOUND",
        format!("session not found: {session_id}"),
    )
}

impl NexusEcosystemHub {
    // ---------------------------------------------------------------------------------------
    // Active-turn registry & per-session serialization
    // ---------------------------------------------------------------------------------------

    /// Returns `true` while an agent turn is executing for `session_id`.
    pub(crate) fn has_active_turn(&self, session_id: &SessionId) -> bool {
        self.kernel.v3.active_turns.lock().contains_key(session_id)
    }

    /// Waits for the per-session turn lock (strict `max_concurrent_turns == 1`) and registers a
    /// fresh cancellable `ActiveTurn`.
    pub(crate) async fn acquire_turn_slot(
        &self,
        session_id: &SessionId,
    ) -> (tokio::sync::OwnedMutexGuard<()>, Arc<ActiveTurn>) {
        let lock = self
            .kernel
            .v3
            .turn_locks
            .lock()
            .entry(session_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone();
        let guard = lock.lock_owned().await;
        let active = Arc::new(ActiveTurn {
            turn_seq: self.kernel.v3.next_turn_seq(),
            token: CancellationToken::new(),
            cancel_reason: Mutex::new(None),
            started_at_ms: now_epoch_ms(),
        });
        self.kernel
            .v3
            .active_turns
            .lock()
            .insert(session_id.clone(), active.clone());
        (guard, active)
    }

    /// Deregisters the active turn (only if it is still the same turn).
    pub(crate) fn finish_turn_slot(&self, session_id: &SessionId, turn_seq: u64) {
        let mut guard = self.kernel.v3.active_turns.lock();
        if guard
            .get(session_id)
            .is_some_and(|t| t.turn_seq == turn_seq)
        {
            guard.remove(session_id);
        }
    }

    /// Drains every pending steering item for the session (FIFO).
    pub(crate) fn drain_steers(&self, session_id: &SessionId) -> Vec<SteerItem> {
        let mut inbox = self.kernel.v3.steer_inbox.lock();
        let items = inbox.entry(session_id.clone()).or_insert_with(|| self.load_steers(session_id));
        if items.is_empty() { return Vec::new(); }
        if let Err(e) = self.save_steers(session_id, &[]) {
            tracing::warn!(%e, "cannot acknowledge pending steering");
            return Vec::new();
        }
        std::mem::take(items)
    }

    fn load_steers(&self, session_id: &SessionId) -> Vec<SteerItem> {
        self.storage.as_ref().and_then(|storage| {
            storage.get_session_doc(SessionDocKind::RuntimeState, session_id, "pending_steers").ok().flatten()
        }).and_then(|doc| serde_json::from_value(doc).ok()).unwrap_or_default()
    }

    fn save_steers(&self, session_id: &SessionId, items: &[SteerItem]) -> Result<(), String> {
        if let Some(storage) = &self.storage {
            storage.upsert_session_doc_blocking(SessionDocKind::RuntimeState, session_id,
                "pending_steers", &serde_json::json!(items), now_epoch_ms()).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn push_steer(&self, session_id: &SessionId, item: SteerItem) -> Result<(), String> {
        let mut inbox = self.kernel.v3.steer_inbox.lock();
        let items = inbox.entry(session_id.clone()).or_insert_with(|| self.load_steers(session_id));
        items.push(item);
        if let Err(e) = self.save_steers(session_id, items) {
            items.pop();
            return Err(e);
        }
        Ok(())
    }

    /// Pops the rich options registered for the turn whose prompt equals `prompt`.
    pub(crate) fn take_turn_options(&self, session_id: &SessionId, prompt: &str) -> TurnOptions {
        let mut guard = self.kernel.v3.turn_options.lock();
        if let Some(q) = guard.get_mut(session_id)
            && let Some(pos) = q.iter().position(|o| o.prompt == prompt)
        {
            let opts = q.remove(pos).unwrap_or_default();
            if q.is_empty() {
                guard.remove(session_id);
            }
            return opts;
        }
        TurnOptions {
            prompt: prompt.to_string(),
            ..TurnOptions::default()
        }
    }

    fn push_turn_options(&self, session_id: &SessionId, opts: TurnOptions) {
        self.kernel
            .v3
            .turn_options
            .lock()
            .entry(session_id.clone())
            .or_default()
            .push_back(opts);
    }

    // ---------------------------------------------------------------------------------------
    // Durable FIFO prompt queue
    // ---------------------------------------------------------------------------------------

    fn ensure_queue_loaded(&self, session_id: &SessionId) {
        if self.kernel.v3.queues.lock().contains_key(session_id) {
            return;
        }
        let doc = self
            .storage
            .as_ref()
            .and_then(|s| {
                s.get_session_doc(SessionDocKind::PromptQueue, session_id, QUEUE_DOC_KEY)
                    .ok()
                    .flatten()
            })
            .unwrap_or_default();
        let mut queues = self.kernel.v3.queues.lock();
        queues.entry(session_id.clone()).or_insert_with(|| {
            let (items, schemas) = decode_queue(doc);
            self.kernel.v3.queued_schemas.lock().extend(schemas);
            items
        });
    }

    pub(crate) fn queue_snapshot(&self, session_id: &SessionId) -> Vec<QueuedPromptRecord> {
        self.ensure_queue_loaded(session_id);
        self.kernel
            .v3
            .queues
            .lock()
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Applies `f` to the session queue, renumbers positions, and returns the new snapshot.
    fn mutate_queue<R>(
        &self,
        session_id: &SessionId,
        f: impl FnOnce(&mut Vec<QueuedPromptRecord>) -> R,
    ) -> (R, Vec<QueuedPromptRecord>) {
        self.ensure_queue_loaded(session_id);
        let mut guard = self.kernel.v3.queues.lock();
        let q = guard.entry(session_id.clone()).or_default();
        let r = f(q);
        for (i, item) in q.iter_mut().enumerate() {
            item.position = i;
        }
        (r, q.clone())
    }

    /// Persists the queue snapshot to SQLite and broadcasts `QueueUpdated`.
    async fn persist_queue(
        &self,
        actor: &SessionActorHandle,
        session_id: &SessionId,
        snapshot: Vec<QueuedPromptRecord>,
    ) -> u64 {
        if let Some(storage) = self.storage.as_ref() {
            let doc = encode_queue(&snapshot, &self.kernel.v3.queued_schemas.lock());
            let _ = storage
                .upsert_session_doc(
                    SessionDocKind::PromptQueue,
                    session_id,
                    QUEUE_DOC_KEY,
                    &doc,
                    now_epoch_ms(),
                )
                .await;
        }
        match actor
            .commit_event(
                SemanticEventPayload::QueueUpdated { queued: snapshot },
                None,
            )
            .await
        {
            Ok(ev) => ev.state_rev,
            Err(_) => actor.summary().await.map(|s| s.state_rev).unwrap_or(0),
        }
    }

    fn kick_lock(&self, session_id: &SessionId) -> Arc<tokio::sync::Mutex<()>> {
        self.kernel
            .v3
            .kick_locks
            .lock()
            .entry(session_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Dispatches the queue head as a new sequential turn when the session is idle.
    async fn kick_queue(
        &self,
        sessions: &SessionManager,
        actor: &SessionActorHandle,
        session_id: &SessionId,
    ) -> KickOutcome {
        let lock = self.kick_lock(session_id);
        let _kick = lock.lock().await;
        self.ensure_queue_loaded(session_id);

        let busy = self.has_active_turn(session_id)
            || actor.summary().await.is_ok_and(|s| {
                matches!(
                    s.status,
                    SessionStatus::Running | SessionStatus::InterruptedAwaitingApproval
                )
            });
        let head = {
            let mut queues = self.kernel.v3.queues.lock();
            let q = queues.entry(session_id.clone()).or_default();
            if q.is_empty() {
                // Removal happens under the queue mutex: a concurrent `QueuePrompt` either sees
                // the watcher gone (and spawns a new one) or lands before this emptiness check.
                self.kernel.v3.queue_watchers.lock().remove(session_id);
                return KickOutcome::QueueEmpty;
            }
            if busy || self.memory.is_none() {
                return KickOutcome::Busy;
            }
            let head = q.remove(0);
            for (i, item) in q.iter_mut().enumerate() {
                item.position = i;
            }
            (head, q.clone())
        };
        let (item, snapshot) = head;

        let Some(memory) = self.memory.clone() else {
            return KickOutcome::Busy;
        };
        let rev = actor.summary().await.map(|s| s.state_rev).unwrap_or(0);
        match actor
            .submit_prompt(
                CallerOrigin::VerifiedHumanSurface,
                CommandId::new(),
                rev,
                item.prompt.clone(),
            )
            .await
        {
            Ok(ServerResponse::CommandApplied { .. }) => {
                let schema = self.kernel.v3.queued_schemas.lock().remove(&item.queue_id);
                self.persist_queue(actor, session_id, snapshot).await;
                self.push_turn_options(
                    session_id,
                    TurnOptions {
                        prompt: item.prompt.clone(),
                        attachments: item.attachments.clone(),
                        output_schema: schema,
                    },
                );
                self.spawn_turn_execution(
                    sessions.clone(),
                    memory,
                    session_id.clone(),
                    item.prompt,
                );
                KickOutcome::Dispatched
            }
            _ => {
                // Could not commit: put the item back at the head (never silently dropped).
                let (_, snap) = self.mutate_queue(session_id, |q| q.insert(0, item));
                self.persist_queue(actor, session_id, snap).await;
                KickOutcome::Busy
            }
        }
    }

    /// Ensures exactly one watcher drains the session queue sequentially as turns end.
    pub(crate) fn ensure_queue_watcher(&self, sessions: &SessionManager, session_id: &SessionId) {
        if !self
            .kernel
            .v3
            .queue_watchers
            .lock()
            .insert(session_id.clone())
        {
            return;
        }
        let hub = self.clone();
        let sessions = sessions.clone();
        let sid = session_id.clone();
        tokio::spawn(async move {
            let Ok(actor) = sessions.get_actor(&sid) else {
                hub.kernel.v3.queue_watchers.lock().remove(&sid);
                return;
            };
            let mut rx = actor.subscribe_semantic();
            loop {
                if let KickOutcome::QueueEmpty = hub.kick_queue(&sessions, &actor, &sid).await {
                    return;
                }
                loop {
                    match rx.recv().await {
                        Ok(ev)
                            if matches!(
                                ev.payload,
                                SemanticEventPayload::TurnCompleted { .. }
                                    | SemanticEventPayload::TurnFailed { .. }
                                    | SemanticEventPayload::TurnCancelled { .. }
                            ) =>
                        {
                            break;
                        }
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            hub.kernel.v3.queue_watchers.lock().remove(&sid);
                            return;
                        }
                    }
                }
            }
        });
    }

    pub(super) async fn enqueue_prompt(
        &self,
        sessions: &SessionManager,
        actor: &SessionActorHandle,
        session_id: &SessionId,
        prompt: String,
        attachments: Vec<PromptAttachment>,
        output_schema: Option<Value>,
    ) -> (QueuedPromptId, u64) {
        let queue_id = QueuedPromptId::new();
        if let Some(schema) = output_schema {
            self.kernel
                .v3
                .queued_schemas
                .lock()
                .insert(queue_id.clone(), schema);
        }
        let record = QueuedPromptRecord {
            queue_id: queue_id.clone(),
            session_id: session_id.clone(),
            prompt,
            attachments,
            position: 0,
            created_at_ms: now_epoch_ms(),
        };
        let (_, snapshot) = self.mutate_queue(session_id, |q| q.push(record));
        let rev = self.persist_queue(actor, session_id, snapshot).await;
        self.ensure_queue_watcher(sessions, session_id);
        (queue_id, rev)
    }

    // ---------------------------------------------------------------------------------------
    // SubAgent recursive tree & governance (`max_depth` / concurrency / total / cascade kill)
    // ---------------------------------------------------------------------------------------

    fn subagent_governance_path(&self) -> PathBuf {
        self.vault
            .vault_path()
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("v4-subagent-governance.json")
    }

    pub(crate) fn load_subagent_governance(&self) -> SubAgentGovernanceConfig {
        let mut cache = self.kernel.v3.subagent_governance.lock();
        if let Some(cfg) = cache.as_ref() {
            return cfg.clone();
        }
        let path = self.subagent_governance_path();
        let loaded = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<SubAgentGovernanceConfig>(&bytes).ok())
            .filter(|c| validate_subagent_governance(c).is_ok())
            .unwrap_or_default();
        *cache = Some(loaded.clone());
        loaded
    }

    pub(crate) fn save_subagent_governance(
        &self,
        config: SubAgentGovernanceConfig,
    ) -> Result<SubAgentGovernanceConfig, Box<ServerResponse>> {
        if let Err(msg) = validate_subagent_governance(&config) {
            return Err(Box::new(err("ERR_INVALID_SUBAGENT_GOVERNANCE", msg)));
        }
        let path = self.subagent_governance_path();
        let bytes = serde_json::to_vec_pretty(&config)
            .map_err(|e| Box::new(err("ERR_SUBAGENT_GOVERNANCE_STORAGE", e.to_string())))?;
        super::v4_control_plane::durable_write(&path, &bytes)
            .map_err(|e| Box::new(err("ERR_SUBAGENT_GOVERNANCE_STORAGE", e)))?;
        *self.kernel.v3.subagent_governance.lock() = Some(config.clone());
        Ok(config)
    }

    /// Validates depth, active concurrency, and per-session total limits without mutating state.
    pub(crate) fn check_subagent_governance(
        &self,
        session_id: &SessionId,
        parent_run_id: Option<&SubAgentRunId>,
    ) -> Result<u8, Box<ServerResponse>> {
        let cfg = self.load_subagent_governance();
        let runs = self.kernel.v3.subagent_runs.lock();
        let totals = self.kernel.v3.subagent_session_totals.lock();
        evaluate_subagent_admission(&cfg, &runs, &totals, session_id, parent_run_id)
    }

    /// Atomically enforces SubAgent governance (`max_depth`, `max_concurrent_per_session`,
    /// `max_total_per_session`), registers the run with parent-child tree linkage, and returns
    /// its cooperative `CancellationToken`.
    pub(crate) fn reserve_subagent_tree_slot(
        &self,
        req: &SubAgentRequest,
        parent_run_id: Option<SubAgentRunId>,
    ) -> Result<(u8, CancellationToken), Box<ServerResponse>> {
        let cfg = self.load_subagent_governance();
        let session_parent_token = self
            .kernel
            .v3
            .active_turns
            .lock()
            .get(&req.parent_session_id)
            .map(|t| t.token.clone());
        let mut runs = self.kernel.v3.subagent_runs.lock();
        let mut totals = self.kernel.v3.subagent_session_totals.lock();
        let depth = evaluate_subagent_admission(
            &cfg,
            &runs,
            &totals,
            &req.parent_session_id,
            parent_run_id.as_ref(),
        )?;

        let token = parent_run_id
            .as_ref()
            .and_then(|pid| runs.get(pid))
            .map(|parent| parent.token.child_token())
            .or_else(|| session_parent_token.as_ref().map(CancellationToken::child_token))
            .unwrap_or_default();
        if let Some(pid) = &parent_run_id
            && let Some(parent) = runs.get_mut(pid)
            && !parent.children.contains(&req.run_id)
        {
            parent.children.push(req.run_id.clone());
        }
        runs.insert(
            req.run_id.clone(),
            SubAgentRunEntry {
                summary: SubAgentRunSummary {
                    run_id: req.run_id.clone(),
                    parent_session_id: req.parent_session_id.clone(),
                    role: req.role,
                    objective: crate::kernel::bounded_preview(&req.context_slice.objective, 400),
                    status: "running".into(),
                    write_paths: req.write_paths.clone(),
                    started_at_ms: now_epoch_ms(),
                    finished_at_ms: None,
                    summary: None,
                },
                parent_run_id,
                depth,
                token_usage_in: 0,
                token_usage_out: 0,
                output_log: None,
                children: Vec::new(),
                token: token.clone(),
                inbox: Vec::new(),
            },
        );
        let counter = totals.entry(req.parent_session_id.clone()).or_insert(0);
        *counter = (*counter).saturating_add(1);
        Ok((depth, token))
    }

    /// Builds a sorted snapshot of the session's SubAgent tree and governance telemetry.
    pub(crate) fn list_subagent_tree_snapshot(&self, session_id: &SessionId) -> ServerResponse {
        let governance = self.load_subagent_governance();
        let runs = self.kernel.v3.subagent_runs.lock();
        let totals = self.kernel.v3.subagent_session_totals.lock();
        let mut nodes: Vec<SubAgentTreeNode> = runs
            .values()
            .filter(|e| &e.summary.parent_session_id == session_id)
            .map(|e| SubAgentTreeNode {
                run_id: e.summary.run_id.clone(),
                parent_run_id: e.parent_run_id.clone(),
                session_id: e.summary.parent_session_id.clone(),
                depth: e.depth,
                role: e.summary.role,
                status: e.summary.status.clone(),
                summary: e.summary.summary.clone().or_else(|| Some(e.summary.objective.clone())),
                token_usage_in: e.token_usage_in,
                token_usage_out: e.token_usage_out,
                created_at_ms: e.summary.started_at_ms,
                finished_at_ms: e.summary.finished_at_ms,
                children: e.children.clone(),
                output_log: e.output_log.clone(),
            })
            .collect();
        nodes.sort_by(|a, b| {
            a.depth
                .cmp(&b.depth)
                .then(a.created_at_ms.cmp(&b.created_at_ms))
                .then(a.run_id.as_str().cmp(b.run_id.as_str()))
        });
        let active_count = nodes.iter().filter(|n| n.finished_at_ms.is_none()).count();
        let total_count = totals
            .get(session_id)
            .copied()
            .unwrap_or(0)
            .max(nodes.len());
        ServerResponse::SubAgentTree {
            nodes,
            governance,
            active_count,
            total_count,
        }
    }

    /// Cancels `run_id` and (when `cascade == true`) recursively terminates every descendant node.
    pub(crate) fn kill_subagent_tree_runs(
        &self,
        session_id: &SessionId,
        run_id: &SubAgentRunId,
        cascade: bool,
    ) -> Result<Vec<SubAgentRunId>, Box<ServerResponse>> {
        let now = now_epoch_ms();
        let killed = {
            let mut runs = self.kernel.v3.subagent_runs.lock();
            let Some(root) = runs.get(run_id) else {
                return Err(Box::new(err(
                    "ERR_SUBAGENT_NOT_FOUND",
                    format!("SubAgent not found: {run_id}"),
                )));
            };
            if &root.summary.parent_session_id != session_id {
                return Err(Box::new(err(
                    "ERR_SUBAGENT_SESSION_MISMATCH",
                    format!("SubAgent {run_id} belongs to a different session"),
                )));
            }
            let targets = collect_subtree_ids(&runs, run_id, cascade);
            let mut killed = Vec::new();
            for target_id in targets {
                if let Some(entry) = runs.get_mut(&target_id)
                    && entry.summary.finished_at_ms.is_none()
                {
                    entry.token.cancel();
                    entry.summary.status = "cancelled".into();
                    entry.summary.finished_at_ms = Some(now);
                    entry.summary.summary = Some(if target_id == *run_id {
                        "killed by KillSubAgentTree".into()
                    } else {
                        format!("cascade killed from ancestor {run_id}")
                    });
                    killed.push(target_id);
                }
            }
            killed
        };
        if !killed.is_empty() {
            let mut active = self.kernel.active_subagents.lock();
            if let Some(list) = active.get_mut(session_id) {
                list.retain(|id| !killed.contains(id));
                if list.is_empty() {
                    active.remove(session_id);
                }
            }
        }
        Ok(killed)
    }

    /// Atomically marks `run_id` as having emitted `SemanticEventPayload::SubAgentCompleted`.
    /// Returns `true` strictly once per `SubAgentRunId`, preventing duplicate completion events
    /// under concurrent natural completion + `KillSubAgentTree` / `CancelTurn` races.
    pub(crate) fn try_mark_subagent_completed_emitted(&self, run_id: &SubAgentRunId) -> bool {
        self.kernel.v3.try_mark_subagent_completed_emitted(run_id)
    }

    /// Commits `SubAgentCompleted` (succeeded = false) ledger events for every run cancelled by
    /// `kill_subagent_tree_runs` so the parent timeline reflects subagent termination cleanly.
    pub(crate) async fn emit_cancelled_subagent_events(
        &self,
        actor: &SessionActorHandle,
        killed_run_ids: &[SubAgentRunId],
    ) {
        let records: Vec<(SubAgentRunId, String, u64)> = {
            let runs = self.kernel.v3.subagent_runs.lock();
            killed_run_ids
                .iter()
                .map(|id| {
                    let (summary, duration_ms) = runs
                        .get(id)
                        .map(|e| {
                            let s = e
                                .summary
                                .summary
                                .clone()
                                .unwrap_or_else(|| "SubAgent cancelled".into());
                            let end = e.summary.finished_at_ms.unwrap_or_else(now_epoch_ms);
                            let dur = end.saturating_sub(e.summary.started_at_ms).max(0) as u64;
                            (s, dur)
                        })
                        .unwrap_or_else(|| ("SubAgent cancelled".into(), 0));
                    (id.clone(), summary, duration_ms)
                })
                .collect()
        };
        for (run_id, summary, duration_ms) in records {
            if !self.try_mark_subagent_completed_emitted(&run_id) {
                continue;
            }
            let _ = actor
                .commit_event(
                    SemanticEventPayload::SubAgentCompleted {
                        run_id,
                        succeeded: false,
                        summary,
                        duration_ms,
                    },
                    None,
                )
                .await;
        }
    }

    // ---------------------------------------------------------------------------------------
    // RPC handlers
    // ---------------------------------------------------------------------------------------

    /// Serves V3 mid-turn control RPCs. `None` → not a control RPC.
    pub(crate) async fn handle_v3_control_request(
        &self,
        sessions: &SessionManager,
        caller_origin: CallerOrigin,
        client_label: &str,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        let resp = match req {
            ClientRequest::SubmitPrompt {
                session_id, prompt, ..
            } => {
                if self.kernel.v3.budget_exceeded(session_id, prompt) {
                    return Some(err("ERR_SESSION_BUDGET_EXCEEDED", "estimated input exceeds the cumulative session budget; provider dispatch was not started"));
                }
                return None;
            }
            ClientRequest::CancelTurn {
                command_id,
                session_id,
                reason,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                let active = self.kernel.v3.active_turns.lock().get(session_id).cloned();
                let cancelled = match active {
                    Some(turn) => {
                        *turn.cancel_reason.lock() = Some(
                            reason
                                .clone()
                                .filter(|r| !r.trim().is_empty())
                                .unwrap_or_else(|| "user_interrupt".into()),
                        );
                        turn.token.cancel();
                        true
                    }
                    None => false,
                };
                let rev = actor.summary().await.map(|s| s.state_rev).unwrap_or(0);
                ServerResponse::TurnCancelAck {
                    command_id: command_id.clone(),
                    cancelled,
                    new_state_rev: rev,
                }
            }
            ClientRequest::SteerTurn {
                command_id,
                session_id,
                guidance,
                weight,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                if guidance.trim().is_empty() {
                    return Some(err("ERR_INVALID_STEER", "guidance must not be empty"));
                }
                if let Err(e) = self.push_steer(
                    session_id,
                    SteerItem {
                        guidance: guidance.trim().to_string(),
                        weight: weight.unwrap_or(1.0).clamp(0.1, 5.0),
                        steered_by: client_label.to_string(),
                    },
                ) { return Some(err("ERR_STORAGE", e)); }
                let rev = actor.summary().await.map(|s| s.state_rev).unwrap_or(0);
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            ClientRequest::QueuePrompt {
                command_id,
                session_id,
                prompt,
                attachments,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                if prompt.trim().is_empty() && attachments.is_empty() {
                    return Some(err("ERR_INVALID_PROMPT", "queued prompt must not be empty"));
                }
                let (_, rev) = self
                    .enqueue_prompt(
                        sessions,
                        &actor,
                        session_id,
                        prompt.clone(),
                        attachments.clone(),
                        None,
                    )
                    .await;
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            ClientRequest::ListQueuedPrompts { session_id } => {
                if sessions.get_actor(session_id).is_err() {
                    return Some(session_not_found(session_id));
                }
                ServerResponse::QueuedPromptList {
                    items: self.queue_snapshot(session_id),
                }
            }
            ClientRequest::EditQueuedPrompt {
                command_id,
                session_id,
                queue_id,
                prompt,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                if prompt.trim().is_empty() {
                    return Some(err("ERR_INVALID_PROMPT", "queued prompt must not be empty"));
                }
                let (found, snap) = self.mutate_queue(session_id, |q| {
                    q.iter_mut()
                        .find(|i| &i.queue_id == queue_id)
                        .map(|i| i.prompt = prompt.clone())
                        .is_some()
                });
                if !found {
                    return Some(queue_item_missing(queue_id));
                }
                let rev = self.persist_queue(&actor, session_id, snap).await;
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            ClientRequest::CancelQueuedPrompt {
                command_id,
                session_id,
                queue_id,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                let (found, snap) = self.mutate_queue(session_id, |q| {
                    let before = q.len();
                    q.retain(|i| &i.queue_id != queue_id);
                    before != q.len()
                });
                if !found {
                    return Some(queue_item_missing(queue_id));
                }
                self.kernel.v3.queued_schemas.lock().remove(queue_id);
                let rev = self.persist_queue(&actor, session_id, snap).await;
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            ClientRequest::ReorderQueuedPrompt {
                command_id,
                session_id,
                queue_id,
                before_queue_id,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                let (res, snap) = self.mutate_queue(session_id, |q| {
                    reorder_queue(q, queue_id, before_queue_id.as_ref())
                });
                if let Err(missing) = res {
                    return Some(queue_item_missing(&missing));
                }
                let rev = self.persist_queue(&actor, session_id, snap).await;
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            ClientRequest::PromoteQueuedToSteer {
                command_id,
                session_id,
                queue_id,
            } => {
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                let (removed, snap) = self.mutate_queue(session_id, |q| {
                    q.iter()
                        .position(|i| &i.queue_id == queue_id)
                        .map(|pos| q.remove(pos))
                });
                let Some(item) = removed else {
                    return Some(queue_item_missing(queue_id));
                };
                self.kernel.v3.queued_schemas.lock().remove(queue_id);
                if let Err(e) = self.push_steer(
                    session_id,
                    SteerItem {
                        guidance: item.prompt,
                        weight: 1.0,
                        steered_by: client_label.to_string(),
                    },
                ) { return Some(err("ERR_STORAGE", e)); }
                let rev = self.persist_queue(&actor, session_id, snap).await;
                ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: rev,
                }
            }
            ClientRequest::SubmitPromptRich {
                command_id,
                session_id,
                expected_state_rev,
                prompt,
                attachments,
                output_schema,
            } => {
                if self.kernel.v3.budget_exceeded(session_id, prompt) {
                    return Some(err("ERR_SESSION_BUDGET_EXCEEDED", "estimated input exceeds the cumulative session budget; provider dispatch was not started"));
                }
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(session_not_found(session_id));
                };
                if caller_origin == CallerOrigin::Untrusted {
                    return Some(err(
                        nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
                        "submit_prompt_rich requires a trusted caller",
                    ));
                }
                if let Some(schema) = output_schema
                    && !schema.is_object()
                {
                    return Some(err(
                        "ERR_INVALID_OUTPUT_SCHEMA",
                        "output_schema must be a JSON Schema object",
                    ));
                }
                if let Some(bad) = attachments.iter().find(|a| {
                    a.data_base64.as_deref().is_none_or(str::is_empty)
                        && a.file_path.as_deref().is_none_or(str::is_empty)
                }) {
                    return Some(err(
                        "ERR_INVALID_ATTACHMENT",
                        format!(
                            "attachment `{}` carries neither data nor a file path",
                            bad.name
                        ),
                    ));
                }
                if self.has_active_turn(session_id) {
                    // Never run concurrently: serialize behind the active turn.
                    let (_, rev) = self
                        .enqueue_prompt(
                            sessions,
                            &actor,
                            session_id,
                            prompt.clone(),
                            attachments.clone(),
                            output_schema.clone(),
                        )
                        .await;
                    return Some(ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: rev,
                    });
                }
                let Some(memory) = self.memory.clone() else {
                    return Some(err(
                        "ERR_STORAGE_UNAVAILABLE",
                        "SubmitPromptRich requires the nexusd memory engine",
                    ));
                };
                match actor
                    .submit_prompt(
                        caller_origin,
                        command_id.clone(),
                        *expected_state_rev,
                        prompt.clone(),
                    )
                    .await
                {
                    Ok(ServerResponse::CommandApplied {
                        command_id: applied_cmd,
                        new_state_rev,
                    }) => {
                        let mut rev = new_state_rev;
                        if let Ok(summary) = actor.summary().await
                            && let Some((_, renamed_rev)) =
                                self.maybe_auto_name_session(&actor, &summary, prompt).await
                        {
                            rev = renamed_rev;
                        }
                        self.push_turn_options(
                            session_id,
                            TurnOptions {
                                prompt: prompt.clone(),
                                attachments: attachments.clone(),
                                output_schema: output_schema.clone(),
                            },
                        );
                        self.spawn_turn_execution(
                            sessions.clone(),
                            memory,
                            session_id.clone(),
                            prompt.clone(),
                        );
                        ServerResponse::CommandApplied {
                            command_id: applied_cmd,
                            new_state_rev: rev,
                        }
                    }
                    Ok(other) => other,
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::GetSubAgentGovernance => ServerResponse::SubAgentGovernance {
                config: self.load_subagent_governance(),
            },
            ClientRequest::SetSubAgentGovernance { config, .. } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "set_subagent_governance requires a verified human surface",
                    ));
                }
                match self.save_subagent_governance(config.clone()) {
                    Ok(saved) => ServerResponse::SubAgentGovernance { config: saved },
                    Err(e) => *e,
                }
            }
            ClientRequest::ListSubAgentTree { session_id } => {
                self.list_subagent_tree_snapshot(session_id)
            }
            ClientRequest::KillSubAgentTree {
                session_id,
                run_id,
                cascade,
                ..
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(err(
                        "ERR_ORIGIN_FORBIDDEN",
                        "kill_subagent_tree requires a verified human surface",
                    ));
                }
                match self.kill_subagent_tree_runs(session_id, run_id, *cascade) {
                    Ok(killed_run_ids) => {
                        if !killed_run_ids.is_empty()
                            && let Ok(actor) = sessions.get_actor(session_id)
                        {
                            self.emit_cancelled_subagent_events(&actor, &killed_run_ids)
                                .await;
                        }
                        ServerResponse::SubAgentTreeKilled { killed_run_ids }
                    }
                    Err(e) => *e,
                }
            }
            _ => return None,
        };
        Some(resp)
    }

    /// Loads a persisted `ObjectiveLedger` snapshot from SQLite `RuntimeState`
    /// (`key = "reorientation_ledger"`), if present, so daemon restarts preserve progress.
    pub(crate) fn load_persisted_reorientation_ledger(
        &self,
        session_id: &SessionId,
    ) -> Option<nexus_graph::ObjectiveLedger> {
        let storage = self.storage.as_ref()?;
        let val = storage
            .get_session_doc(
                SessionDocKind::RuntimeState,
                session_id,
                REORIENTATION_LEDGER_KEY,
            )
            .ok()
            .flatten()?;
        serde_json::from_value(val).ok()
    }

    /// Durably persists the session's `ObjectiveLedger` snapshot to SQLite `RuntimeState`
    /// (`key = "reorientation_ledger"`).
    pub(crate) async fn persist_reorientation_ledger(
        &self,
        session_id: &SessionId,
        ledger: &nexus_graph::ObjectiveLedger,
    ) {
        let Some(storage) = self.storage.as_ref() else {
            return;
        };
        if let Ok(val) = serde_json::to_value(ledger) {
            let _ = storage
                .upsert_session_doc(
                    SessionDocKind::RuntimeState,
                    session_id,
                    REORIENTATION_LEDGER_KEY,
                    &val,
                    now_epoch_ms(),
                )
                .await;
        }
    }

    /// Server-side guard for plain `SubmitPrompt`: while a turn is active the prompt is
    /// serialized into the FIFO queue instead of racing a second concurrent `execute_turn`.
    pub(crate) async fn auto_queue_submit_if_busy(
        &self,
        sessions: &SessionManager,
        session_id: &SessionId,
        command_id: &CommandId,
        prompt: &str,
    ) -> Option<ServerResponse> {
        if !self.has_active_turn(session_id) {
            return None;
        }
        let actor = sessions.get_actor(session_id).ok()?;
        if let Ok(summary) = actor.summary().await {
            let _ = self.maybe_auto_name_session(&actor, &summary, prompt).await;
        }
        let (_, rev) = self
            .enqueue_prompt(
                sessions,
                &actor,
                session_id,
                prompt.to_string(),
                Vec::new(),
                None,
            )
            .await;
        Some(ServerResponse::CommandApplied {
            command_id: command_id.clone(),
            new_state_rev: rev,
        })
    }
}

fn validate_subagent_governance(config: &SubAgentGovernanceConfig) -> Result<(), String> {
    if config.max_depth == 0 || config.max_depth > nexus_graph::MAX_DYNAMIC_SUBAGENT_DEPTH {
        return Err(format!(
            "max_depth must be between 1 and {}, got {}",
            nexus_graph::MAX_DYNAMIC_SUBAGENT_DEPTH,
            config.max_depth
        ));
    }
    if config.max_concurrent_per_session == 0 || config.max_concurrent_per_session > 256 {
        return Err(format!(
            "max_concurrent_per_session must be between 1 and 256, got {}",
            config.max_concurrent_per_session
        ));
    }
    if config.max_total_per_session == 0 || config.max_total_per_session > 1024 {
        return Err(format!(
            "max_total_per_session must be between 1 and 1024, got {}",
            config.max_total_per_session
        ));
    }
    Ok(())
}

fn evaluate_subagent_admission(
    cfg: &SubAgentGovernanceConfig,
    runs: &HashMap<SubAgentRunId, SubAgentRunEntry>,
    totals: &HashMap<SessionId, usize>,
    session_id: &SessionId,
    parent_run_id: Option<&SubAgentRunId>,
) -> Result<u8, Box<ServerResponse>> {
    let depth = match parent_run_id {
        None => 1u8,
        Some(pid) => match runs.get(pid) {
            Some(parent) if &parent.summary.parent_session_id == session_id => {
                parent.depth.saturating_add(1)
            }
            Some(_) => {
                return Err(Box::new(err(
                    "ERR_SUBAGENT_SESSION_MISMATCH",
                    format!("parent SubAgent {pid} belongs to a different session"),
                )));
            }
            None => {
                return Err(Box::new(err(
                    "ERR_SUBAGENT_PARENT_NOT_FOUND",
                    format!("parent SubAgent not found: {pid}"),
                )));
            }
        },
    };
    if depth > cfg.max_depth {
        return Err(Box::new(err(
            "ERR_SUBAGENT_DEPTH_LIMIT",
            format!(
                "SubAgent depth {depth} exceeds configured max_depth {}",
                cfg.max_depth
            ),
        )));
    }
    let active_count = runs
        .values()
        .filter(|e| {
            &e.summary.parent_session_id == session_id && e.summary.finished_at_ms.is_none()
        })
        .count();
    if active_count >= cfg.max_concurrent_per_session as usize {
        return Err(Box::new(err(
            "ERR_SUBAGENT_CONCURRENCY_LIMIT",
            format!(
                "session {session_id} already has {active_count} active SubAgents (max_concurrent_per_session={})",
                cfg.max_concurrent_per_session
            ),
        )));
    }
    let observed_for_session = runs
        .values()
        .filter(|e| &e.summary.parent_session_id == session_id)
        .count();
    let total_count = totals
        .get(session_id)
        .copied()
        .unwrap_or(0)
        .max(observed_for_session);
    if total_count >= cfg.max_total_per_session as usize {
        return Err(Box::new(err(
            "ERR_SUBAGENT_TOTAL_LIMIT",
            format!(
                "session {session_id} reached total SubAgent cap {total_count} (max_total_per_session={})",
                cfg.max_total_per_session
            ),
        )));
    }
    Ok(depth)
}

fn collect_subtree_ids(
    runs: &HashMap<SubAgentRunId, SubAgentRunEntry>,
    root_id: &SubAgentRunId,
    cascade: bool,
) -> Vec<SubAgentRunId> {
    let mut visited = HashSet::new();
    let mut ordered = Vec::new();
    let mut queue = VecDeque::new();
    visited.insert(root_id.clone());
    queue.push_back(root_id.clone());
    while let Some(cur) = queue.pop_front() {
        ordered.push(cur.clone());
        if cascade
            && let Some(entry) = runs.get(&cur)
        {
            for child in &entry.children {
                if visited.insert(child.clone()) {
                    queue.push_back(child.clone());
                }
            }
        }
    }
    ordered
}

// Persist optional schemas beside each record, keeping the old array format and wire type.
fn encode_queue(items: &[QueuedPromptRecord], schemas: &HashMap<QueuedPromptId, Value>) -> Value {
    Value::Array(items.iter().map(|item| {
        let mut row = serde_json::json!(item);
        if let Some(schema) = schemas.get(&item.queue_id) { row["output_schema"] = schema.clone(); }
        row
    }).collect())
}

fn decode_queue(doc: Value) -> (Vec<QueuedPromptRecord>, HashMap<QueuedPromptId, Value>) {
    let mut schemas = HashMap::new();
    let mut items = Vec::new();
    if let Value::Array(rows) = doc {
        for mut row in rows {
            let schema = row.as_object_mut().and_then(|map| map.remove("output_schema"));
            if let Ok(item) = serde_json::from_value::<QueuedPromptRecord>(row) {
                if let Some(s) = schema { schemas.insert(item.queue_id.clone(), s); }
                items.push(item);
            }
        }
    }
    (items, schemas)
}

fn queue_item_missing(queue_id: &QueuedPromptId) -> ServerResponse {
    err(
        "ERR_QUEUE_ITEM_NOT_FOUND",
        format!("queued prompt not found (already dispatched or cancelled): {queue_id}"),
    )
}

/// Moves `queue_id` before `before` (or to the end when `None`).
pub(crate) fn reorder_queue(
    q: &mut Vec<QueuedPromptRecord>,
    queue_id: &QueuedPromptId,
    before: Option<&QueuedPromptId>,
) -> Result<(), QueuedPromptId> {
    let Some(from) = q.iter().position(|i| &i.queue_id == queue_id) else {
        return Err(queue_id.clone());
    };
    if let Some(b) = before
        && !q.iter().any(|i| &i.queue_id == b)
    {
        return Err(b.clone());
    }
    let item = q.remove(from);
    match before {
        Some(b) if b != queue_id => {
            let to = q.iter().position(|i| &i.queue_id == b).unwrap_or(q.len());
            q.insert(to, item);
        }
        Some(_) => q.insert(from, item),
        None => q.push(item),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_schema_survives_reload_and_legacy_rows() {
        let items = vec![rec("old"), rec("new")];
        let schemas = HashMap::from([(items[1].queue_id.clone(), serde_json::json!({"type":"string"}))]);
        let (loaded, restored) = decode_queue(encode_queue(&items, &schemas));
        assert_eq!(loaded, items);
        assert_eq!(restored, schemas);
    }

    fn rec(p: &str) -> QueuedPromptRecord {
        QueuedPromptRecord {
            queue_id: QueuedPromptId::new(),
            session_id: SessionId::new(),
            prompt: p.into(),
            attachments: Vec::new(),
            position: 0,
            created_at_ms: 0,
        }
    }

    #[test]
    fn reorder_moves_before_target_or_to_end() {
        let mut q = vec![rec("a"), rec("b"), rec("c")];
        let (a, b, c) = (
            q[0].queue_id.clone(),
            q[1].queue_id.clone(),
            q[2].queue_id.clone(),
        );
        reorder_queue(&mut q, &c, Some(&a)).unwrap();
        assert_eq!(
            q.iter().map(|i| i.prompt.as_str()).collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
        reorder_queue(&mut q, &c, None).unwrap();
        assert_eq!(
            q.iter().map(|i| i.prompt.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        reorder_queue(&mut q, &b, Some(&b)).unwrap();
        assert_eq!(q[1].queue_id, b);
        assert!(reorder_queue(&mut q, &QueuedPromptId::new(), None).is_err());
        assert!(reorder_queue(&mut q, &a, Some(&QueuedPromptId::new())).is_err());
        assert_eq!(q.len(), 3);
    }

    fn make_entry(
        run_id: &SubAgentRunId,
        session_id: &SessionId,
        parent_run_id: Option<SubAgentRunId>,
        depth: u8,
        finished: bool,
    ) -> SubAgentRunEntry {
        SubAgentRunEntry {
            summary: SubAgentRunSummary {
                run_id: run_id.clone(),
                parent_session_id: session_id.clone(),
                role: nexus_types::ModelRole::SubagentExplore,
                objective: "unit test".into(),
                status: if finished { "completed" } else { "running" }.into(),
                write_paths: Vec::new(),
                started_at_ms: 100,
                finished_at_ms: if finished { Some(200) } else { None },
                summary: None,
            },
            parent_run_id,
            depth,
            token_usage_in: 0,
            token_usage_out: 0,
            output_log: None,
            children: Vec::new(),
            token: CancellationToken::new(),
            inbox: Vec::new(),
        }
    }

    #[test]
    fn subagent_governance_enforces_depth_concurrency_and_total_limits() {
        let sid = SessionId::new();
        let mut runs: HashMap<SubAgentRunId, SubAgentRunEntry> = HashMap::new();
        let mut totals: HashMap<SessionId, usize> = HashMap::new();
        let cfg = SubAgentGovernanceConfig {
            max_depth: 2,
            max_concurrent_per_session: 2,
            max_total_per_session: 3,
        };

        // Depth 1 root allowed
        let root_id = SubAgentRunId::new();
        let d1 = evaluate_subagent_admission(&cfg, &runs, &totals, &sid, None).unwrap();
        assert_eq!(d1, 1);
        runs.insert(root_id.clone(), make_entry(&root_id, &sid, None, d1, false));
        totals.insert(sid.clone(), 1);

        // Depth 2 child allowed
        let child_id = SubAgentRunId::new();
        let d2 =
            evaluate_subagent_admission(&cfg, &runs, &totals, &sid, Some(&root_id)).unwrap();
        assert_eq!(d2, 2);
        runs.get_mut(&root_id).unwrap().children.push(child_id.clone());
        runs.insert(
            child_id.clone(),
            make_entry(&child_id, &sid, Some(root_id.clone()), d2, false),
        );
        totals.insert(sid.clone(), 2);

        // Depth 3 grandchild rejected with ERR_SUBAGENT_DEPTH_LIMIT
        let depth_err =
            *evaluate_subagent_admission(&cfg, &runs, &totals, &sid, Some(&child_id)).unwrap_err();
        assert!(matches!(
            depth_err,
            ServerResponse::Error { ref code, .. } if code == "ERR_SUBAGENT_DEPTH_LIMIT"
        ));

        // 3rd concurrent run at depth 1 rejected with ERR_SUBAGENT_CONCURRENCY_LIMIT
        let conc_err = *evaluate_subagent_admission(&cfg, &runs, &totals, &sid, None).unwrap_err();
        assert!(matches!(
            conc_err,
            ServerResponse::Error { ref code, .. } if code == "ERR_SUBAGENT_CONCURRENCY_LIMIT"
        ));

        // Complete one run so concurrency drops to 1; 3rd total run allowed
        runs.get_mut(&child_id).unwrap().summary.finished_at_ms = Some(300);
        let third_id = SubAgentRunId::new();
        assert_eq!(
            evaluate_subagent_admission(&cfg, &runs, &totals, &sid, None).unwrap(),
            1
        );
        runs.insert(third_id.clone(), make_entry(&third_id, &sid, None, 1, true));
        totals.insert(sid.clone(), 3);

        // 4th total run rejected with ERR_SUBAGENT_TOTAL_LIMIT even though active < 2
        let total_err =
            *evaluate_subagent_admission(&cfg, &runs, &totals, &sid, None).unwrap_err();
        assert!(matches!(
            total_err,
            ServerResponse::Error { ref code, .. } if code == "ERR_SUBAGENT_TOTAL_LIMIT"
        ));
    }

    #[test]
    fn subagent_tree_cascade_kill_collects_and_cancels_all_descendants() {
        let sid = SessionId::new();
        let root_id = SubAgentRunId::new();
        let child_a = SubAgentRunId::new();
        let child_b = SubAgentRunId::new();
        let grandchild = SubAgentRunId::new();

        let mut runs: HashMap<SubAgentRunId, SubAgentRunEntry> = HashMap::new();
        let mut root_entry = make_entry(&root_id, &sid, None, 1, false);
        root_entry.children = vec![child_a.clone(), child_b.clone()];
        let mut child_a_entry = make_entry(&child_a, &sid, Some(root_id.clone()), 2, false);
        child_a_entry.children = vec![grandchild.clone()];
        let child_b_entry = make_entry(&child_b, &sid, Some(root_id.clone()), 2, false);
        let grandchild_entry = make_entry(&grandchild, &sid, Some(child_a.clone()), 3, false);

        runs.insert(root_id.clone(), root_entry);
        runs.insert(child_a.clone(), child_a_entry);
        runs.insert(child_b.clone(), child_b_entry);
        runs.insert(grandchild.clone(), grandchild_entry);

        // Non-cascade targets only root
        let single = collect_subtree_ids(&runs, &root_id, false);
        assert_eq!(single, vec![root_id.clone()]);

        // Cascade targets root + both children + grandchild
        let cascade = collect_subtree_ids(&runs, &root_id, true);
        assert_eq!(cascade.len(), 4);
        assert_eq!(cascade[0], root_id);
        assert!(cascade.contains(&child_a));
        assert!(cascade.contains(&child_b));
        assert!(cascade.contains(&grandchild));

        for id in &cascade {
            let entry = runs.get_mut(id).unwrap();
            entry.token.cancel();
            assert!(entry.token.is_cancelled());
        }
    }

    #[tokio::test]
    async fn r1_3_subagent_completed_emission_gate_is_strictly_at_most_once() {
        let v3 = Arc::new(V3Runtime::default());
        let run_id = SubAgentRunId::new();
        let mut tasks = Vec::new();
        for _ in 0..16 {
            let v3_clone = Arc::clone(&v3);
            let id_clone = run_id.clone();
            tasks.push(tokio::spawn(async move {
                v3_clone.try_mark_subagent_completed_emitted(&id_clone)
            }));
        }
        let mut winners = 0usize;
        for t in tasks {
            if t.await.unwrap() {
                winners += 1;
            }
        }
        assert_eq!(
            winners, 1,
            "concurrent SubAgentCompleted emission gate must allow strictly 1 winner"
        );
        assert!(
            !v3.try_mark_subagent_completed_emitted(&run_id),
            "subsequent calls for the same run_id must always return false"
        );
    }
}

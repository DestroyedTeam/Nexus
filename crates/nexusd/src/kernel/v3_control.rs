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
    CallerOrigin, CommandId, ContextWindowBreakdown, PromptAttachment, QueuedPromptId,
    QueuedPromptRecord, PermissionMode, SessionBudget, SessionCostSummary, SessionId, SessionStatus,
    SseStallPolicy, SubAgentRunId, SubAgentRunSummary,
};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const QUEUE_DOC_KEY: &str = "current";

/// One live agent turn registered for cooperative cancellation.
pub(crate) struct ActiveTurn {
    pub turn_seq: u64,
    pub token: CancellationToken,
    pub cancel_reason: Mutex<Option<String>>,
    #[allow(dead_code)]
    pub started_at_ms: i64,
}

/// Live steering guidance waiting to be injected before the next LLM superstep.
#[derive(Debug, Clone)]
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

/// Tracked SubAgent run (`ListSubAgents` / `MessageSubAgent` / `KillSubAgent`).
pub(crate) struct SubAgentRunEntry {
    pub summary: SubAgentRunSummary,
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
}

impl V3Runtime {
    pub fn next_turn_seq(&self) -> u64 {
        self.turn_seq.fetch_add(1, Ordering::SeqCst) + 1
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
        self.kernel
            .v3
            .steer_inbox
            .lock()
            .remove(session_id)
            .unwrap_or_default()
    }

    fn push_steer(&self, session_id: &SessionId, item: SteerItem) {
        self.kernel
            .v3
            .steer_inbox
            .lock()
            .entry(session_id.clone())
            .or_default()
            .push(item);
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
        let loaded: Vec<QueuedPromptRecord> = self
            .storage
            .as_ref()
            .and_then(|s| {
                s.get_session_doc(SessionDocKind::PromptQueue, session_id, QUEUE_DOC_KEY)
                    .ok()
                    .flatten()
            })
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        self.kernel
            .v3
            .queues
            .lock()
            .entry(session_id.clone())
            .or_insert(loaded);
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
            let _ = storage
                .upsert_session_doc(
                    SessionDocKind::PromptQueue,
                    session_id,
                    QUEUE_DOC_KEY,
                    &serde_json::to_value(&snapshot).unwrap_or(Value::Null),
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
            if busy {
                return KickOutcome::Busy;
            }
            let head = q.remove(0);
            for (i, item) in q.iter_mut().enumerate() {
                item.position = i;
            }
            (head, q.clone())
        };
        let (item, snapshot) = head;
        self.persist_queue(actor, session_id, snapshot).await;
        let schema = self.kernel.v3.queued_schemas.lock().remove(&item.queue_id);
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

    async fn enqueue_prompt(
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
                self.push_steer(
                    session_id,
                    SteerItem {
                        guidance: guidance.trim().to_string(),
                        weight: weight.unwrap_or(1.0).clamp(0.1, 5.0),
                        steered_by: client_label.to_string(),
                    },
                );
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
                self.push_steer(
                    session_id,
                    SteerItem {
                        guidance: item.prompt,
                        weight: 1.0,
                        steered_by: client_label.to_string(),
                    },
                );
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
                    Ok(resp @ ServerResponse::CommandApplied { .. }) => {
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
                        resp
                    }
                    Ok(other) => other,
                    Err(e) => e.to_server_error_response(),
                }
            }
            _ => return None,
        };
        Some(resp)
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
}

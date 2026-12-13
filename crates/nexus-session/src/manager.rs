//! `SessionManager`: manages the fleet of single-writer `SessionActor`s, cold SQLite rehydration,
//! crash recovery (`CrashRecoveryEngine`), and `ClientRequest` dispatch.

use crate::SessionError;
use crate::actor::{AttachSnapshot, SessionActorHandle, now_epoch_ms, spawn_session_actor};
use crate::mailbox::SessionMailbox;
use nexus_graph::{CrashRecoveryEngine, InflightRecoveryOutcome};
use nexus_policy::{PolicyEngine, PolicyPatchOutcome};
use nexus_protocol::{
    ClientRequest, ProtocolError, SemanticEvent, SemanticEventPayload, ServerResponse,
};
use nexus_pty_shim::PtyShimClient;
use nexus_storage::SqliteStorage;
use nexus_types::{
    CallerOrigin, CommandId, ConfigApplyMode, ConfigPatchOp, DaemonRestartStatus, PROTOCOL_VERSION,
    ProjectId, SessionId, SessionStatus, SessionSummary,
};
use parking_lot::{Mutex, RwLock};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio::sync::broadcast;
use ulid::Ulid;

#[derive(Clone)]
pub struct SessionManager {
    boot_id: String,
    storage: SqliteStorage,
    policy: Arc<PolicyEngine>,
    pty_client: Option<PtyShimClient>,
    mailbox: SessionMailbox,
    actors: Arc<RwLock<BTreeMap<SessionId, SessionActorHandle>>>,
    create_dedup: Arc<RwLock<BTreeMap<CommandId, SessionSummary>>>,
    pending_restart_keys: Arc<Mutex<BTreeSet<String>>>,
    global_events_tx: broadcast::Sender<SemanticEvent>,
    hot_ring_bytes: Option<usize>,
}

impl SessionManager {
    pub fn new(
        storage: SqliteStorage,
        policy: Arc<PolicyEngine>,
        pty_client: Option<PtyShimClient>,
    ) -> Result<Self, SessionError> {
        Self::with_hot_ring_size(storage, policy, pty_client, None)
    }

    pub fn with_hot_ring_size(
        storage: SqliteStorage,
        policy: Arc<PolicyEngine>,
        pty_client: Option<PtyShimClient>,
        hot_ring_bytes: Option<usize>,
    ) -> Result<Self, SessionError> {
        let (global_events_tx, _) = broadcast::channel(1024);
        let mailbox = SessionMailbox::new(storage.clone());
        let mgr = Self {
            boot_id: format!("nexusd_{}", Ulid::new()),
            storage,
            policy,
            pty_client,
            mailbox,
            actors: Arc::new(RwLock::new(BTreeMap::new())),
            create_dedup: Arc::new(RwLock::new(BTreeMap::new())),
            pending_restart_keys: Arc::new(Mutex::new(BTreeSet::new())),
            global_events_tx,
            hot_ring_bytes,
        };
        mgr.rehydrate_existing_sessions()?;
        Ok(mgr)
    }

    pub fn boot_id(&self) -> &str {
        &self.boot_id
    }

    pub fn active_session_count(&self) -> usize {
        self.actors.read().len()
    }

    pub fn pending_restart_keys(&self) -> Vec<String> {
        self.pending_restart_keys.lock().iter().cloned().collect()
    }

    /// Records any `ConfigApplyMode::RestartRequired` paths touched by committed `ops` and
    /// returns the list of restart-required keys that were touched in this batch.
    pub fn record_restart_required_paths(&self, ops: &[ConfigPatchOp]) -> Vec<String> {
        let mut touched = Vec::new();
        let mut guard = self.pending_restart_keys.lock();
        for op in ops {
            let path = match op {
                ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } => path,
            };
            if nexus_vault::apply_mode_for_path(path) == ConfigApplyMode::RestartRequired {
                let dot = path.join(".");
                if !dot.is_empty() {
                    guard.insert(dot.clone());
                    touched.push(dot);
                }
            }
        }
        touched
    }

    pub fn record_restart_required_raw_paths(&self, paths: &[Vec<String>]) -> Vec<String> {
        let mut touched = Vec::new();
        let mut guard = self.pending_restart_keys.lock();
        for path in paths {
            if nexus_vault::apply_mode_for_path(path) == ConfigApplyMode::RestartRequired {
                let dot = path.join(".");
                if !dot.is_empty() {
                    guard.insert(dot.clone());
                    touched.push(dot);
                }
            }
        }
        touched
    }

    pub fn daemon_restart_status(&self) -> DaemonRestartStatus {
        let pending_keys = self.pending_restart_keys();
        DaemonRestartStatus {
            restart_required: !pending_keys.is_empty(),
            pending_keys,
            daemon_boot_id: self.boot_id.clone(),
        }
    }

    pub fn mailbox(&self) -> &SessionMailbox {
        &self.mailbox
    }

    pub fn storage(&self) -> &SqliteStorage {
        &self.storage
    }

    pub fn policy(&self) -> &Arc<PolicyEngine> {
        &self.policy
    }

    pub fn subscribe_all_semantic_events(&self) -> broadcast::Receiver<SemanticEvent> {
        self.global_events_tx.subscribe()
    }

    /// Publish a transient UI semantic event without advancing the durable session ledger.
    pub fn publish_event(&self, event: SemanticEvent) {
        let _ = self.global_events_tx.send(event);
    }

    pub fn get_actor(&self, session_id: &SessionId) -> Result<SessionActorHandle, SessionError> {
        self.actors.read().get(session_id).cloned().ok_or_else(|| {
            SessionError::Protocol(ProtocolError::SessionNotFound(session_id.clone()))
        })
    }

    /// Rehydrates persisted sessions from SQLite WAL on startup.
    fn rehydrate_existing_sessions(&self) -> Result<(), SessionError> {
        let summaries = self.storage.list_sessions()?;
        let mut guard = self.actors.write();
        for mut sum in summaries {
            let stored = self.storage.get_session(&sum.session_id)?;
            let (pinned, rolling) = match stored {
                Some(s) => (s.pinned_constraints, s.rolling_summary),
                None => (Vec::new(), String::new()),
            };
            // Reset any persisted session left stuck in `Running` from a prior daemon crash/kill
            // back to `Idle` while preserving its original `updated_at_ms` so cold launch never
            // displays ghost "running" spinners or reorders historical sessions.
            if sum.status == SessionStatus::Running {
                sum.status = SessionStatus::Idle;
                self.storage
                    .upsert_session_blocking(&sum, &pinned, &rolling)?;
            }
            let handle = spawn_session_actor(
                self.storage.clone(),
                sum.clone(),
                pinned,
                rolling,
                self.hot_ring_bytes,
                self.global_events_tx.clone(),
            );
            guard.insert(sum.session_id, handle);
        }
        Ok(())
    }

    /// Runs two-phase `CrashRecoveryEngine` across all rehydrated sessions after a `kill -9` restart.
    pub async fn run_startup_crash_recovery(
        &self,
    ) -> Result<BTreeMap<SessionId, Vec<InflightRecoveryOutcome>>, SessionError> {
        let handles: Vec<SessionActorHandle> = self.actors.read().values().cloned().collect();
        let mut report = BTreeMap::new();
        for handle in handles {
            let sum = handle.summary().await?;
            let outcomes = CrashRecoveryEngine::recover_inflight_effects(
                &self.storage,
                self.pty_client.as_ref(),
                &sum.session_id,
                sum.state_rev,
                now_epoch_ms(),
            )
            .await?;
            for out in &outcomes {
                if let InflightRecoveryOutcome::SuspendedExternalForHuman {
                    approval_request, ..
                } = out
                {
                    let _ = handle
                        .register_external_approval(approval_request.clone())
                        .await?;
                }
            }
            if !outcomes.is_empty() {
                report.insert(sum.session_id, outcomes);
            }
        }
        Ok(report)
    }

    pub async fn create_session(
        &self,
        command_id: CommandId,
        project_id: ProjectId,
        title: String,
        pinned_constraints: Vec<String>,
    ) -> Result<SessionSummary, SessionError> {
        self.create_session_with_workspace(command_id, project_id, title, pinned_constraints, None)
            .await
    }

    pub async fn create_session_with_workspace(
        &self,
        command_id: CommandId,
        project_id: ProjectId,
        title: String,
        pinned_constraints: Vec<String>,
        workspace_root: Option<std::path::PathBuf>,
    ) -> Result<SessionSummary, SessionError> {
        if let Some(existing) = self.create_dedup.read().get(&command_id).cloned() {
            return Ok(existing);
        }

        let session_id = SessionId::new();
        let now = now_epoch_ms();
        let summary = SessionSummary {
            session_id: session_id.clone(),
            project_id,
            title: title.clone(),
            worktree_path: workspace_root.map(|p| p.to_string_lossy().into_owned()),
            branch: None,
            status: SessionStatus::Idle,
            state_rev: 1,
            last_ledger_seq: 1,
            last_stream_seq: 0,
            updated_at_ms: now,
        };
        let ev = SemanticEvent {
            session_id: session_id.clone(),
            ledger_seq: 1,
            state_rev: 1,
            payload: SemanticEventPayload::SessionCreated { title },
        };

        self.storage
            .upsert_session(&summary, &pinned_constraints, "")
            .await?;
        self.storage.append_semantic_event(&ev, None).await?;

        let handle = spawn_session_actor(
            self.storage.clone(),
            summary.clone(),
            pinned_constraints,
            String::new(),
            self.hot_ring_bytes,
            self.global_events_tx.clone(),
        );
        self.actors.write().insert(session_id, handle);
        self.create_dedup
            .write()
            .insert(command_id, summary.clone());
        let _ = self.global_events_tx.send(ev);
        Ok(summary)
    }

    /// Forks `parent_session_id` into a brand-new session by replaying the parent's durable
    /// hash-chained `semantic_ledger` events with `ledger_seq <= at_ledger_seq` (defaults to the
    /// parent's latest seq, clamped to `1..=last`) into the child's SQLite ledger, then spawning a
    /// live `SessionActor` positioned exactly at the fork point. Returns `(summary, cutoff_seq)`.
    /// Idempotent per `command_id`.
    pub async fn fork_session(
        &self,
        command_id: CommandId,
        parent_session_id: &SessionId,
        at_ledger_seq: Option<u64>,
        title: Option<String>,
    ) -> Result<(SessionSummary, u64), SessionError> {
        self.fork_session_into(command_id, parent_session_id, at_ledger_seq, title, None)
            .await
    }

    /// Forks `parent_session_id` into a brand-new session, optionally targeting a different project.
    pub async fn fork_session_into(
        &self,
        command_id: CommandId,
        parent_session_id: &SessionId,
        at_ledger_seq: Option<u64>,
        title: Option<String>,
        target_project_id: Option<ProjectId>,
    ) -> Result<(SessionSummary, u64), SessionError> {
        if let Some(existing) = self.create_dedup.read().get(&command_id).cloned() {
            let cutoff = existing.last_ledger_seq;
            return Ok((existing, cutoff));
        }

        let parent_actor = self.get_actor(parent_session_id)?;
        let parent = parent_actor.summary().await?;
        let stored_parent = self.storage.get_session(parent_session_id)?;
        let pinned_constraints = stored_parent
            .as_ref()
            .map(|s| s.pinned_constraints.clone())
            .unwrap_or_default();

        let parent_events = self.storage.load_events_after(parent_session_id, 0)?;
        let parent_last = parent_events
            .last()
            .map(|e| e.ledger_seq)
            .unwrap_or(parent.last_ledger_seq)
            .max(1);
        let cutoff = at_ledger_seq.unwrap_or(parent_last).clamp(1, parent_last);

        let new_id = SessionId::new();
        let new_title = title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| format!("{} (Fork)", parent.title));

        let mut replay: Vec<SemanticEvent> = parent_events
            .into_iter()
            .filter(|ev| ev.ledger_seq <= cutoff)
            .map(|mut ev| {
                ev.session_id = new_id.clone();
                ev
            })
            .collect();
        if replay.is_empty() {
            replay.push(SemanticEvent {
                session_id: new_id.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::SessionCreated {
                    title: new_title.clone(),
                },
            });
        }
        let last_seq = replay.last().map(|e| e.ledger_seq).unwrap_or(1);
        let last_rev = replay
            .last()
            .map(|e| e.state_rev)
            .unwrap_or(1)
            .max(last_seq);

        let (resolved_project_id, resolved_worktree_path, resolved_branch) =
            match target_project_id {
                Some(pid) if pid != parent.project_id => {
                    if let Ok(Some(proj)) = self.storage.get_workspace_project(&pid) {
                        (pid, Some(proj.root_path), proj.git_branch)
                    } else {
                        (pid, parent.worktree_path.clone(), parent.branch.clone())
                    }
                }
                _ => (
                    parent.project_id.clone(),
                    parent.worktree_path.clone(),
                    parent.branch.clone(),
                ),
            };

        let summary = SessionSummary {
            session_id: new_id.clone(),
            project_id: resolved_project_id,
            title: new_title,
            worktree_path: resolved_worktree_path,
            branch: resolved_branch,
            status: SessionStatus::Idle,
            state_rev: last_rev,
            last_ledger_seq: last_seq,
            last_stream_seq: 0,
            updated_at_ms: now_epoch_ms(),
        };

        self.storage
            .upsert_session(&summary, &pinned_constraints, "")
            .await?;
        append_events_in_order(&self.storage, &replay).await?;

        let handle = spawn_session_actor(
            self.storage.clone(),
            summary.clone(),
            pinned_constraints,
            String::new(),
            self.hot_ring_bytes,
            self.global_events_tx.clone(),
        );
        self.actors.write().insert(new_id, handle);
        self.create_dedup
            .write()
            .insert(command_id, summary.clone());
        Ok((summary, cutoff))
    }

    /// Stops and removes the live `SessionActor` and purges all persisted SQLite rows for `session_id`.
    pub async fn delete_session(&self, session_id: &SessionId) -> Result<u64, SessionError> {
        let actor = self.actors.write().remove(session_id).ok_or_else(|| {
            SessionError::Protocol(ProtocolError::SessionNotFound(session_id.clone()))
        })?;
        let state_rev = actor.summary().await.map(|s| s.state_rev).unwrap_or(0);
        actor.shutdown().await;
        self.create_dedup
            .write()
            .retain(|_, summary| &summary.session_id != session_id);
        let _ = self.storage.delete_session(session_id).await?;
        Ok(state_rev)
    }

    pub async fn attach_full(
        &self,
        session_id: &SessionId,
        cursor: nexus_protocol::AttachCursor,
    ) -> Result<AttachSnapshot, SessionError> {
        let actor = self.get_actor(session_id)?;
        actor.attach(cursor).await
    }

    /// Handles canonical `nexus-protocol::ClientRequest` while enforcing `CallerOrigin` & `PolicyEngine`.
    pub async fn handle_client_request(
        &self,
        caller_origin: CallerOrigin,
        peer_pid: u32,
        client_label: &str,
        req: ClientRequest,
    ) -> ServerResponse {
        match self
            .dispatch_inner(caller_origin, peer_pid, client_label, req)
            .await
        {
            Ok(resp) => resp,
            Err(err) => err.to_server_error_response(),
        }
    }

    async fn dispatch_inner(
        &self,
        caller_origin: CallerOrigin,
        peer_pid: u32,
        client_label: &str,
        req: ClientRequest,
    ) -> Result<ServerResponse, SessionError> {
        if caller_origin == CallerOrigin::Untrusted {
            return Err(SessionError::PrivilegeDenied {
                origin: caller_origin,
                action: "client_request".into(),
            });
        }

        match req {
            ClientRequest::Hello { .. } => Ok(ServerResponse::HelloAck {
                protocol_version: PROTOCOL_VERSION,
                daemon_boot_id: self.boot_id.clone(),
                daemon_version: env!("CARGO_PKG_VERSION").to_string(),
            }),
            ClientRequest::ListSessions => {
                let handles: Vec<SessionActorHandle> =
                    self.actors.read().values().cloned().collect();
                let mut sessions = Vec::with_capacity(handles.len());
                for h in handles {
                    sessions.push(h.summary().await?);
                }
                sessions.sort_by(|a, b| {
                    b.updated_at_ms
                        .cmp(&a.updated_at_ms)
                        .then_with(|| b.session_id.0.cmp(&a.session_id.0))
                });
                Ok(ServerResponse::SessionList { sessions })
            }
            ClientRequest::GetSessionTimelineMeta {
                session_id,
                after_ledger_seq,
            } => {
                let (created_at_ms, storage_updated_at_ms, timestamps) = self
                    .storage
                    .get_session_timeline_meta(&session_id, after_ledger_seq)?;
                let updated_at_ms = match self.get_actor(&session_id) {
                    Ok(actor) => actor.summary().await?.updated_at_ms.max(storage_updated_at_ms),
                    Err(_) => storage_updated_at_ms,
                };
                Ok(ServerResponse::SessionTimelineMeta {
                    session_id,
                    created_at_ms,
                    updated_at_ms,
                    event_timestamps: timestamps
                        .into_iter()
                        .map(|(ledger_seq, created_at_ms)| {
                            nexus_protocol::LedgerEventTimestamp {
                                ledger_seq,
                                created_at_ms,
                            }
                        })
                        .collect(),
                })
            }
            ClientRequest::CreateSession {
                command_id,
                project_id,
                title,
                workspace_root,
                permission_mode: _,
            } => {
                let workspace_root = workspace_root
                    .map(|p| {
                        std::fs::canonicalize(&p).map_err(|e| {
                            SessionError::InvalidWorkspaceRoot(format!("{}: {e}", p.display()))
                        })
                    })
                    .transpose()?;
                let summary = self
                    .create_session_with_workspace(
                        command_id,
                        project_id,
                        title,
                        Vec::new(),
                        workspace_root,
                    )
                    .await?;
                Ok(ServerResponse::SessionCreated { summary })
            }
            ClientRequest::AttachSession { session_id, cursor } => {
                let snap = self.attach_full(&session_id, cursor).await?;
                Ok(ServerResponse::Attached {
                    summary: snap.summary,
                    missed_events: snap.missed_ledger_events,
                })
            }
            ClientRequest::SubmitPrompt {
                command_id,
                session_id,
                expected_state_rev,
                prompt,
            } => {
                let actor = self.get_actor(&session_id)?;
                actor
                    .submit_prompt(caller_origin, command_id, expected_state_rev, prompt)
                    .await
            }
            ClientRequest::ResolveApproval {
                command_id,
                session_id,
                approval_id,
                expected_state_rev,
                decision,
            } => {
                // Enforce human origin gate before touching either PolicyEngine or SessionActor!
                self.policy.require_verified_human_surface(
                    caller_origin,
                    peer_pid,
                    "resolve_approval",
                    now_epoch_ms(),
                )?;
                let actor = match self.get_actor(&session_id) {
                    Ok(actor) => actor,
                    Err(err) => {
                        if let Some(paths) = self.policy.pending_l1_paths(&approval_id) {
                            let resolved = self.policy.resolve_l1_config_approval(
                                caller_origin,
                                peer_pid,
                                &approval_id,
                                decision,
                                now_epoch_ms(),
                            )?;
                            let new_state_rev = match resolved {
                                Some(new_rev) => {
                                    let _ = self.record_restart_required_raw_paths(&paths);
                                    new_rev
                                }
                                None => self
                                    .policy
                                    .vault()
                                    .current_revision()
                                    .unwrap_or(expected_state_rev),
                            };
                            self.publish_event(SemanticEvent {
                                session_id,
                                ledger_seq: 0,
                                state_rev: new_state_rev,
                                payload: SemanticEventPayload::ApprovalResolved {
                                    approval_id,
                                    decision,
                                    resolved_by: client_label.to_string(),
                                },
                            });
                            return Ok(ServerResponse::CommandApplied {
                                command_id,
                                new_state_rev,
                            });
                        }
                        return Err(err);
                    }
                };
                let resp = actor
                    .resolve_approval(
                        caller_origin,
                        client_label,
                        command_id,
                        approval_id.clone(),
                        expected_state_rev,
                        decision,
                    )
                    .await?;

                // If this ApprovalId also backed an L1 config patch in PolicyEngine, commit it atomically!
                if matches!(resp, ServerResponse::CommandApplied { .. }) {
                    let l1_paths = self.policy.pending_l1_paths(&approval_id);
                    if let Ok(Some(_)) = self.policy.resolve_l1_config_approval(
                        caller_origin,
                        peer_pid,
                        &approval_id,
                        decision,
                        now_epoch_ms(),
                    ) && let Some(paths) = l1_paths
                    {
                        let _ = self.record_restart_required_raw_paths(&paths);
                    }
                }
                Ok(resp)
            }
            ClientRequest::ProposeConfigPatch {
                command_id,
                expected_revision,
                ops,
            } => {
                let ops_for_tracking = ops.clone();
                let outcome = self.policy.evaluate_config_patch(
                    caller_origin,
                    peer_pid,
                    None,
                    1,
                    expected_revision,
                    ops,
                    now_epoch_ms(),
                )?;
                match outcome {
                    PolicyPatchOutcome::AppliedL0 { new_revision, .. } => {
                        let _ = self.record_restart_required_paths(&ops_for_tracking);
                        Ok(ServerResponse::CommandApplied {
                            command_id,
                            new_state_rev: new_revision,
                        })
                    }
                    PolicyPatchOutcome::SuspendedForL1Approval {
                        approval_request, ..
                    } => {
                        self.publish_event(SemanticEvent {
                            session_id: approval_request.session_id.clone(),
                            ledger_seq: 0,
                            state_rev: approval_request.expected_state_rev,
                            payload: SemanticEventPayload::ApprovalPending {
                                request: approval_request.clone(),
                            },
                        });
                        Ok(ServerResponse::Error {
                            code: "L1_APPROVAL_REQUIRED".to_string(),
                            message: format!(
                                "L1 approval {} required: {}",
                                approval_request.approval_id, approval_request.summary
                            ),
                        })
                    }
                    PolicyPatchOutcome::HardInterceptedL2 { code, message, .. } => {
                        Ok(ServerResponse::Error {
                            code: code.to_string(),
                            message,
                        })
                    }
                }
            }
            ClientRequest::GetConfig { key } => {
                let parts: Vec<String> = key
                    .split('.')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
                let vault = self.policy.vault();
                let current_revision = match vault.current_revision() {
                    Ok(r) => r,
                    Err(e) => {
                        return Ok(ServerResponse::Error {
                            code: "ERR_VAULT".to_string(),
                            message: e.to_string(),
                        });
                    }
                };
                match vault.get_redacted_field(&parts) {
                    Ok((value, redacted, risk_level, meta)) => Ok(ServerResponse::ConfigValue {
                        key: parts.join("."),
                        value,
                        redacted,
                        risk_level,
                        current_revision,
                        meta,
                    }),
                    Err(err) => Ok(ServerResponse::Error {
                        code: "ERR_CONFIG_GET".to_string(),
                        message: err.to_string(),
                    }),
                }
            }
            ClientRequest::ExplainConfig { key } => {
                let parts: Vec<String> = key
                    .split('.')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
                match nexus_vault::explain_config_path(&parts) {
                    Some(meta) => Ok(ServerResponse::ConfigExplained { meta }),
                    None => match nexus_vault::classify_config_path(&parts) {
                        Ok(risk_level) => {
                            let apply_mode = nexus_vault::apply_mode_for_path(&parts);
                            Ok(ServerResponse::ConfigExplained {
                                meta: nexus_types::ConfigFieldMeta {
                                    path: parts.clone(),
                                    title: format!("配置项 `{}`", parts.join(".")),
                                    title_en: format!("Setting `{}`", parts.join(".")),
                                    description_zh: "按前缀归类到对应安全域的受控配置路径。".into(),
                                    description_en: "Governed configuration key classified by namespace risk policy.".into(),
                                    risk_level,
                                    is_secret: parts.first().map(String::as_str) == Some("credentials"),
                                    volatile_hot_reload: apply_mode == ConfigApplyMode::HotReload,
                                    apply_mode,
                                    category: nexus_vault::category_for_path(&parts).to_string(),
                                },
                            })
                        }
                        Err(err) => Ok(ServerResponse::Error {
                            code: "ERR_UNKNOWN_CONFIG_PATH".to_string(),
                            message: err.to_string(),
                        }),
                    },
                }
            }
            ClientRequest::GetConfigCatalog => Ok(ServerResponse::ConfigCatalogResult {
                fields: nexus_vault::builtin_config_catalog(),
                pending_restart_keys: self.pending_restart_keys(),
                daemon_boot_id: self.boot_id.clone(),
            }),
            ClientRequest::GetDaemonRestartStatus => Ok(ServerResponse::DaemonRestartStatusResult {
                status: self.daemon_restart_status(),
            }),
            ClientRequest::ConfigHistory { limit } => {
                let vault = self.policy.vault();
                match vault.list_revision_history(limit.max(1)) {
                    Ok((current_revision, entries)) => Ok(ServerResponse::ConfigHistoryList {
                        current_revision,
                        entries,
                    }),
                    Err(err) => Ok(ServerResponse::Error {
                        code: "ERR_CONFIG_HISTORY".to_string(),
                        message: err.to_string(),
                    }),
                }
            }
            ClientRequest::RollbackConfig {
                command_id,
                target_revision,
                expected_revision,
            } => {
                if !matches!(
                    caller_origin,
                    CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
                ) {
                    let _ = self.policy.require_verified_human_surface(
                        caller_origin,
                        peer_pid,
                        "rollback_config",
                        now_epoch_ms(),
                    );
                    return Ok(ServerResponse::Error {
                        code: "ERR_ORIGIN_FORBIDDEN".to_string(),
                        message: "config rollback requires a verified human surface".to_string(),
                    });
                }
                let vault = self.policy.vault();
                let current_rev = match vault.current_revision() {
                    Ok(r) => r,
                    Err(e) => {
                        return Ok(ServerResponse::Error {
                            code: "ERR_VAULT".to_string(),
                            message: e.to_string(),
                        });
                    }
                };
                if expected_revision > 0 && expected_revision != current_rev {
                    return Ok(ServerResponse::Error {
                        code: "ERR_CONFIG_REVISION_CONFLICT".to_string(),
                        message: format!(
                            "optimistic CAS revision conflict: expected {expected_revision}, actual {current_rev}"
                        ),
                    });
                }
                let before_view = vault.redacted_config_view().ok();
                match vault.rollback_l0(target_revision) {
                    Ok(new_state_rev) => {
                        if let (Some(before), Ok(after)) =
                            (before_view, vault.redacted_config_view())
                        {
                            let mut changed_paths = Vec::new();
                            for meta in nexus_vault::builtin_config_catalog() {
                                if meta.apply_mode != ConfigApplyMode::RestartRequired {
                                    continue;
                                }
                                let ptr = format!(
                                    "/{}",
                                    meta.path
                                        .iter()
                                        .map(|s| s.replace('~', "~0").replace('/', "~1"))
                                        .collect::<Vec<_>>()
                                        .join("/")
                                );
                                if before.pointer(&ptr) != after.pointer(&ptr) {
                                    changed_paths.push(meta.path);
                                }
                            }
                            if !changed_paths.is_empty() {
                                let _ = self.record_restart_required_raw_paths(&changed_paths);
                            }
                        }
                        Ok(ServerResponse::CommandApplied {
                            command_id,
                            new_state_rev,
                        })
                    }
                    Err(err) => Ok(ServerResponse::Error {
                        code: "ERR_CONFIG_ROLLBACK".to_string(),
                        message: err.to_string(),
                    }),
                }
            }
            ClientRequest::SealSecret {
                command_id: _,
                cred_id,
                provider_scope,
                secret_value,
            } => {
                self.policy.require_verified_human_surface(
                    caller_origin,
                    peer_pid,
                    "seal_secret",
                    now_epoch_ms(),
                )?;
                let trimmed_id = cred_id.trim();
                if trimmed_id.is_empty() || secret_value.trim().is_empty() {
                    return Ok(ServerResponse::Error {
                        code: "ERR_INVALID_SECRET_INPUT".to_string(),
                        message: "cred_id and secret_value must be non-empty".to_string(),
                    });
                }
                let scope = if provider_scope.trim().is_empty() {
                    "custom".to_string()
                } else {
                    provider_scope.trim().to_string()
                };
                let vault = self.policy.vault();
                match vault.store_credential(
                    trimmed_id,
                    &scope,
                    secret_value.as_bytes(),
                    now_epoch_ms(),
                ) {
                    Ok(sc) => Ok(ServerResponse::SecretSealed {
                        cred_id: sc.cred_id.clone(),
                        sidecar: nexus_types::SecretSidecarSummary {
                            cred_id: sc.cred_id,
                            provider_scope: sc.label,
                            created_by: format!("VerifiedHumanSurface (pid:{peer_pid})"),
                            updated_at_ms: sc.updated_at_ms,
                            fingerprint_prefix: sc.fingerprint_prefix,
                        },
                    }),
                    Err(err) => Ok(ServerResponse::Error {
                        code: "ERR_VAULT_SEAL_SECRET".to_string(),
                        message: err.to_string(),
                    }),
                }
            }
            ClientRequest::ListSecretSidecars => {
                let vault = self.policy.vault();
                match vault.list_credential_sidecars() {
                    Ok(records) => Ok(ServerResponse::SecretSidecarList {
                        sidecars: records
                            .into_iter()
                            .map(|sc| nexus_types::SecretSidecarSummary {
                                cred_id: sc.cred_id,
                                provider_scope: sc.label,
                                created_by: "nexus-vault (NXV2 DEK envelope)".to_string(),
                                updated_at_ms: sc.updated_at_ms,
                                fingerprint_prefix: sc.fingerprint_prefix,
                            })
                            .collect(),
                    }),
                    Err(err) => Ok(ServerResponse::Error {
                        code: "ERR_VAULT_LIST_SECRETS".to_string(),
                        message: err.to_string(),
                    }),
                }
            }
            ClientRequest::ListMcpServers
            | ClientRequest::ListPlugins { .. }
            | ClientRequest::ComputerUseStatus
            | ClientRequest::ComputerUseTargets { .. }
            | ClientRequest::ComputerUseRoute { .. }
            | ClientRequest::ComputerUseCall { .. }
            | ClientRequest::ComputerUseEmergencyStop { .. }
            | ClientRequest::ListProjects
            | ClientRequest::RegisterProject { .. }
            | ClientRequest::ListSections { .. }
            | ClientRequest::UpsertSection { .. }
            | ClientRequest::ListSessionMeta { .. }
            | ClientRequest::MoveSessionToSection { .. }
            | ClientRequest::ForkSession { .. }
            | ClientRequest::DeleteSession { .. }
            | ClientRequest::ArchiveSession { .. }
            | ClientRequest::GitStatus { .. }
            | ClientRequest::GitCheckoutBranch { .. }
            | ClientRequest::GitCreateWorktree { .. }
            | ClientRequest::GitRemoveWorktree { .. }
            | ClientRequest::GitStageAndCommit { .. }
            | ClientRequest::SetSessionPermissionMode { .. }
            | ClientRequest::ListPermissionRules
            | ClientRequest::UpsertPermissionRule { .. }
            | ClientRequest::DeletePermissionRule { .. }
            | ClientRequest::AnswerUserQuestion { .. }
            | ClientRequest::ListArtifacts { .. }
            | ClientRequest::CreateArtifact { .. }
            | ClientRequest::RollbackDiffBatch { .. }
            | ClientRequest::ProviderHealthStatus
            | ClientRequest::RagIndexPaths { .. }
            | ClientRequest::RagQuery { .. }
            | ClientRequest::RagStatus
            | ClientRequest::WebSearch { .. }
            | ClientRequest::WebFetch { .. }
            | ClientRequest::TogglePlugin { .. }
            | ClientRequest::DispatchSubAgent { .. }
            | ClientRequest::SubmitPromptRich { .. }
            | ClientRequest::CancelTurn { .. }
            | ClientRequest::SteerTurn { .. }
            | ClientRequest::QueuePrompt { .. }
            | ClientRequest::ListQueuedPrompts { .. }
            | ClientRequest::EditQueuedPrompt { .. }
            | ClientRequest::ReorderQueuedPrompt { .. }
            | ClientRequest::CancelQueuedPrompt { .. }
            | ClientRequest::PromoteQueuedToSteer { .. }
            | ClientRequest::AskSideQuestion { .. }
            | ClientRequest::UpsertAnnotation { .. }
            | ClientRequest::DeleteAnnotation { .. }
            | ClientRequest::ListAnnotations { .. }
            | ClientRequest::GetContextBudget { .. }
            | ClientRequest::GetSessionCost { .. }
            | ClientRequest::CompactSession { .. }
            | ClientRequest::SwitchSessionModel { .. }
            | ClientRequest::GetSessionPlan { .. }
            | ClientRequest::ApprovePlan { .. }
            | ClientRequest::RejectPlan { .. }
            | ClientRequest::SetSessionGoal { .. }
            | ClientRequest::StopSessionGoal { .. }
            | ClientRequest::UndoLastTurn { .. }
            | ClientRequest::ListSkills
            | ClientRequest::InvokeSkill { .. }
            | ClientRequest::UpsertExternalMcpServer { .. }
            | ClientRequest::RemoveExternalMcpServer { .. }
            | ClientRequest::RestartExternalMcpServer { .. }
            | ClientRequest::McpListResources { .. }
            | ClientRequest::McpReadResource { .. }
            | ClientRequest::McpListPrompts { .. }
            | ClientRequest::McpGetPrompt { .. }
            | ClientRequest::ListBackgroundTasks { .. }
            | ClientRequest::ReadBackgroundTask { .. }
            | ClientRequest::SendBackgroundTaskInput { .. }
            | ClientRequest::KillBackgroundTask { .. }
            | ClientRequest::ListSubAgents { .. }
            | ClientRequest::MessageSubAgent { .. }
            | ClientRequest::KillSubAgent { .. }
            | ClientRequest::SearchSessions { .. }
            | ClientRequest::RenameSession { .. }
            | ClientRequest::SetSessionBranch { .. }
            | ClientRequest::ListPendingQuestions { .. }
            | ClientRequest::MarkSessionHeadless { .. }
            | ClientRequest::ExportSession { .. }
            | ClientRequest::ReadWorkspaceFilePreview { .. }
            | ClientRequest::ResolveToolIcon { .. }
            | ClientRequest::GetSubAgentGovernance
            | ClientRequest::SetSubAgentGovernance { .. }
            | ClientRequest::ListSubAgentTree { .. }
            | ClientRequest::KillSubAgentTree { .. }
            | ClientRequest::DispatchChildSubAgent { .. }
            | ClientRequest::InitWorkspaceProject { .. }
            | ClientRequest::GetProjectWorkspaceConfig { .. }
            | ClientRequest::ListScheduledTasksEx { .. }
            | ClientRequest::UpsertScheduledTaskEx { .. }
            | ClientRequest::RunScheduledTaskNowEx { .. }
            | ClientRequest::GitMergeWorktree { .. }
            | ClientRequest::GitPruneMergedBranches { .. }
            | ClientRequest::GitPushBranch { .. }
            | ClientRequest::PrList { .. }
            | ClientRequest::PrDetail { .. }
            | ClientRequest::PrCreate { .. }
            | ClientRequest::PrComment { .. }
            | ClientRequest::PrLinkSession { .. }
            | ClientRequest::PrCheckoutWorktree { .. }
            | ClientRequest::IssueList { .. }
            | ClientRequest::IssueCreate { .. }
            | ClientRequest::IssueComment { .. }
            | ClientRequest::IssueSetState { .. }
            | ClientRequest::IssueOpenWorktreeSession { .. }
            | ClientRequest::UsageLeaderboard { .. }
            | ClientRequest::CollectDiagnostics { .. }
            | ClientRequest::SubmitFeedbackIssue { .. } => Ok(ServerResponse::Error {
                code: "ERR_ECOSYSTEM_HUB_REQUIRED".to_string(),
                message: "Ecosystem and Computer Use RPCs are served by nexusd::NexusEcosystemHub"
                    .to_string(),
            }),
            ClientRequest::SetSessionModelOptions { .. }
            | ClientRequest::ListModelCapabilities
            | ClientRequest::ListAvailableModels { .. }
            | ClientRequest::SetOutputDisclosure { .. }
            | ClientRequest::UpsertToolIcon { .. }
            | ClientRequest::ListToolIcons
            | ClientRequest::GetPromptXRay { .. }
            | ClientRequest::PreviewHtmlCard { .. }
            | ClientRequest::RenderHtmlCard { .. }
            | ClientRequest::UpsertScheduledTask { .. }
            | ClientRequest::ListScheduledTasks
            | ClientRequest::DeleteScheduledTask { .. }
            | ClientRequest::RunScheduledTaskNow { .. }
            | ClientRequest::SearchPublicMarketplace { .. }
            | ClientRequest::SearchMarketplaceDetailed { .. }
            | ClientRequest::InstallMarketplacePackage { .. }
            | ClientRequest::InstallMarketplacePackageFromUrl { .. }
            | ClientRequest::UninstallMarketplacePackage { .. }
            | ClientRequest::ApplyDiffHunkDecision { .. }
            | ClientRequest::SpawnSessionPty { .. }
            | ClientRequest::CloseSessionPty { .. }
            | ClientRequest::ResizeSessionPty { .. }
            | ClientRequest::WriteSessionPtyStdin { .. }
            | ClientRequest::SetSessionBudget { .. }
            | ClientRequest::SetSessionSsePolicy { .. }
            | ClientRequest::ListSettingsPresets
            | ClientRequest::ApplySettingsPreset { .. } => Ok(ServerResponse::Error {
                code: "ERR_NOT_IMPLEMENTED".into(),
                message: "V4 contract is frozen; implementation is pending".into(),
            }),
        }
    }
}

/// Enqueues every append onto the single `nexus-wal-writer` FIFO in exact ledger order before
/// awaiting any reply, so a long replay coalesces into one 50ms group-commit window instead of
/// paying one window per event, while preserving the per-session BLAKE3 hash-chain order.
async fn append_events_in_order(
    storage: &SqliteStorage,
    events: &[SemanticEvent],
) -> Result<(), SessionError> {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::Poll;

    type AppendFut<'a> =
        Pin<Box<dyn Future<Output = Result<String, nexus_storage::StorageError>> + Send + 'a>>;
    let mut pending: Vec<Option<AppendFut<'_>>> = events
        .iter()
        .map(|ev| Some(Box::pin(storage.append_semantic_event(ev, None)) as AppendFut<'_>))
        .collect();

    std::future::poll_fn(|cx| {
        let mut all_done = true;
        // First poll of each future enqueues it; iterating in index order keeps FIFO order.
        for slot in pending.iter_mut() {
            if let Some(fut) = slot.as_mut() {
                match fut.as_mut().poll(cx) {
                    Poll::Ready(Ok(_)) => *slot = None,
                    Poll::Ready(Err(e)) => return Poll::Ready(Err(SessionError::Storage(e))),
                    Poll::Pending => all_done = false,
                }
            }
        }
        if all_done {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    })
    .await
}

#[cfg(test)]
mod startup_recovery_tests {
    use super::*;
    use nexus_policy::{AgentProcessRegistry, PolicyEngine};
    use nexus_storage::{SqliteStorage, StorageConfig};
    use nexus_vault::{InMemoryKeyProvider, NexusVault};
    use tempfile::TempDir;

    #[tokio::test]
    async fn startup_rehydration_resets_stuck_running_to_idle_preserving_updated_at() {
        let tmp = TempDir::new().unwrap();
        let storage = SqliteStorage::open(StorageConfig {
            root_dir: tmp.path().join("db"),
            group_commit_interval_ms: 5,
            max_batch_size: 32,
            enforce_apfs: false,
        })
        .unwrap();
        let saved_ts = 1_700_987_654_321_i64;
        let stuck = SessionSummary {
            session_id: SessionId("ses_stuck".into()),
            project_id: ProjectId("prj_stuck".into()),
            title: "Stuck Running".into(),
            worktree_path: None,
            branch: None,
            status: SessionStatus::Running,
            state_rev: 4,
            last_ledger_seq: 4,
            last_stream_seq: 0,
            updated_at_ms: saved_ts,
        };
        storage.upsert_session(&stuck, &[], "").await.unwrap();

        let vault = Arc::new(
            NexusVault::open(
                tmp.path().join("vault.nxcfg"),
                Arc::new(InMemoryKeyProvider::new()),
            )
            .unwrap(),
        );
        let policy = Arc::new(
            PolicyEngine::new(vault, Arc::new(AgentProcessRegistry::new()), None).unwrap(),
        );
        let mgr = SessionManager::new(storage.clone(), policy, None).unwrap();

        let persisted = storage.get_session(&stuck.session_id).unwrap().unwrap();
        assert_eq!(persisted.summary.status, SessionStatus::Idle);
        assert_eq!(persisted.summary.updated_at_ms, saved_ts);

        let live = mgr
            .get_actor(&stuck.session_id)
            .unwrap()
            .summary()
            .await
            .unwrap();
        assert_eq!(live.status, SessionStatus::Idle);
        assert_eq!(live.updated_at_ms, saved_ts);
    }
}

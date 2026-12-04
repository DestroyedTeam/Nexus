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
    CallerOrigin, CommandId, PROTOCOL_VERSION, ProjectId, SessionId, SessionStatus, SessionSummary,
};
use parking_lot::RwLock;
use std::collections::BTreeMap;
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
            global_events_tx,
            hot_ring_bytes,
        };
        mgr.rehydrate_existing_sessions()?;
        Ok(mgr)
    }

    pub fn boot_id(&self) -> &str {
        &self.boot_id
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

    pub fn get_actor(&self, session_id: &SessionId) -> Result<SessionActorHandle, SessionError> {
        self.actors
            .read()
            .get(session_id)
            .cloned()
            .ok_or_else(|| SessionError::Protocol(ProtocolError::SessionNotFound(session_id.clone())))
    }

    /// Rehydrates persisted sessions from SQLite WAL on startup.
    fn rehydrate_existing_sessions(&self) -> Result<(), SessionError> {
        let summaries = self.storage.list_sessions()?;
        let mut guard = self.actors.write();
        for sum in summaries {
            let stored = self.storage.get_session(&sum.session_id)?;
            let (pinned, rolling) = match stored {
                Some(s) => (s.pinned_constraints, s.rolling_summary),
                None => (Vec::new(), String::new()),
            };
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
        if let Some(existing) = self.create_dedup.read().get(&command_id).cloned() {
            return Ok(existing);
        }

        let session_id = SessionId::new();
        let now = now_epoch_ms();
        let summary = SessionSummary {
            session_id: session_id.clone(),
            project_id,
            title: title.clone(),
            worktree_path: None,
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
        self.create_dedup.write().insert(command_id, summary.clone());
        let _ = self.global_events_tx.send(ev);
        Ok(summary)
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
                Ok(ServerResponse::SessionList { sessions })
            }
            ClientRequest::CreateSession {
                command_id,
                project_id,
                title,
            } => {
                let summary = self
                    .create_session(command_id, project_id, title, Vec::new())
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
                let actor = self.get_actor(&session_id)?;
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
                    let _ = self.policy.resolve_l1_config_approval(
                        caller_origin,
                        peer_pid,
                        &approval_id,
                        decision,
                        now_epoch_ms(),
                    );
                }
                Ok(resp)
            }
            ClientRequest::ProposeConfigPatch {
                command_id,
                expected_revision,
                ops,
            } => {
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
                        Ok(ServerResponse::CommandApplied {
                            command_id,
                            new_state_rev: new_revision,
                        })
                    }
                    PolicyPatchOutcome::SuspendedForL1Approval {
                        approval_request, ..
                    } => Ok(ServerResponse::Error {
                        code: "L1_APPROVAL_REQUIRED".to_string(),
                        message: format!(
                            "L1 approval {} required: {}",
                            approval_request.approval_id, approval_request.summary
                        ),
                    }),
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
                        Ok(risk_level) => Ok(ServerResponse::ConfigExplained {
                            meta: nexus_types::ConfigFieldMeta {
                                path: parts.clone(),
                                title: format!("配置项 `{}`", parts.join(".")),
                                title_en: format!("Setting `{}`", parts.join(".")),
                                description_zh: "按前缀归类到对应安全域的受控配置路径。".into(),
                                description_en: "Governed configuration key classified by namespace risk policy.".into(),
                                risk_level,
                                is_secret: parts.first().map(String::as_str) == Some("credentials"),
                                volatile_hot_reload: risk_level == nexus_types::ConfigRiskLevel::L0Safe,
                            },
                        }),
                        Err(err) => Ok(ServerResponse::Error {
                            code: "ERR_UNKNOWN_CONFIG_PATH".to_string(),
                            message: err.to_string(),
                        }),
                    },
                }
            }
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
                self.policy.require_verified_human_surface(
                    caller_origin,
                    peer_pid,
                    "rollback_config",
                    now_epoch_ms(),
                )?;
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
                match vault.rollback_l0(target_revision) {
                    Ok(new_state_rev) => Ok(ServerResponse::CommandApplied {
                        command_id,
                        new_state_rev,
                    }),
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
            | ClientRequest::DispatchSubAgent { .. } => Ok(ServerResponse::Error {
                code: "ERR_ECOSYSTEM_HUB_REQUIRED".to_string(),
                message: "Ecosystem and Computer Use RPCs are served by nexusd::NexusEcosystemHub"
                    .to_string(),
            }),
        }
    }
}

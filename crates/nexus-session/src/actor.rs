//! Single-writer `SessionActor`: serializes all mutations for one `SessionId` without coarse global locks,
//! enforcing `(command_id, expected_state_rev)` optimistic CAS and dual-layer event broadcast.

use crate::SessionError;
use crate::stream::{
    DEFAULT_HOT_RING_BYTES, HotStreamCatchUp, HotStreamChunk, HotStreamRingBuffer, VtShadowScreen,
};
use bytes::Bytes;
use nexus_graph::{GraphState, GraphTurnItem};
use nexus_protocol::{
    AttachCursor, FrameTag, ProtocolError, SemanticEvent, SemanticEventPayload, ServerResponse,
};
use nexus_storage::SqliteStorage;
use nexus_types::{
    ApprovalDecision, ApprovalId, ApprovalRequest, CallerOrigin, CommandId, ConfigRiskLevel,
    ProjectId, SessionId, SessionStatus, SessionSummary, TurnUsageSummary,
};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, mpsc, oneshot};

#[derive(Debug, Clone)]
pub struct AttachSnapshot {
    pub summary: SessionSummary,
    pub missed_ledger_events: Vec<SemanticEvent>,
    pub hot_catch_up: HotStreamCatchUp,
}

enum ActorMsg {
    GetSummary {
        reply: oneshot::Sender<SessionSummary>,
    },
    Attach {
        cursor: AttachCursor,
        reply: oneshot::Sender<Result<AttachSnapshot, SessionError>>,
    },
    SubmitPrompt {
        caller_origin: CallerOrigin,
        command_id: CommandId,
        expected_state_rev: u64,
        prompt: String,
        reply: oneshot::Sender<Result<ServerResponse, SessionError>>,
    },
    InjectApproval {
        risk_level: ConfigRiskLevel,
        title: String,
        summary_text: String,
        diff_preview: Option<String>,
        reply: oneshot::Sender<Result<ApprovalRequest, SessionError>>,
    },
    RegisterApproval {
        request: ApprovalRequest,
        reply: oneshot::Sender<Result<ApprovalRequest, SessionError>>,
    },
    ResolveApproval {
        caller_origin: CallerOrigin,
        client_label: String,
        command_id: CommandId,
        approval_id: ApprovalId,
        expected_state_rev: u64,
        decision: ApprovalDecision,
        reply: oneshot::Sender<Result<ServerResponse, SessionError>>,
    },
    ExpireApproval {
        approval_id: ApprovalId,
        reason: String,
        reply: oneshot::Sender<Result<bool, SessionError>>,
    },
    EmitTokenDelta {
        channel_id: u32,
        delta_utf8: Bytes,
        reply: oneshot::Sender<HotStreamChunk>,
    },
    EmitPtyBytes {
        channel_id: u32,
        ansi_bytes: Bytes,
        reply: oneshot::Sender<HotStreamChunk>,
    },
    ResizeTerminal {
        rows: u16,
        cols: u16,
        reply: oneshot::Sender<()>,
    },
    ResizePty {
        channel_id: u32,
        rows: u16,
        cols: u16,
        reply: oneshot::Sender<()>,
    },
    ClosePty {
        channel_id: u32,
        reply: oneshot::Sender<()>,
    },
    CompleteTurn {
        summary_text: String,
        usage: Option<TurnUsageSummary>,
        reply: oneshot::Sender<Result<SemanticEvent, SessionError>>,
    },
    CommitEvent {
        payload: SemanticEventPayload,
        status: Option<SessionStatus>,
        reply: oneshot::Sender<Result<SemanticEvent, SessionError>>,
    },
    Rename {
        title: String,
        reply: oneshot::Sender<Result<SessionSummary, SessionError>>,
    },
    SetBranch {
        branch: Option<String>,
        reply: oneshot::Sender<Result<SessionSummary, SessionError>>,
    },
    SetProjectId {
        project_id: ProjectId,
        worktree_path: Option<Option<String>>,
        branch: Option<Option<String>>,
        reply: oneshot::Sender<Result<SessionSummary, SessionError>>,
    },
    Shutdown,
}

#[derive(Clone)]
pub struct SessionActorHandle {
    session_id: SessionId,
    cmd_tx: mpsc::Sender<ActorMsg>,
    semantic_tx: broadcast::Sender<SemanticEvent>,
    hot_tx: broadcast::Sender<HotStreamChunk>,
}

impl SessionActorHandle {
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    pub fn subscribe_semantic(&self) -> broadcast::Receiver<SemanticEvent> {
        self.semantic_tx.subscribe()
    }

    pub fn subscribe_hot(&self) -> broadcast::Receiver<HotStreamChunk> {
        self.hot_tx.subscribe()
    }

    pub async fn summary(&self) -> Result<SessionSummary, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::GetSummary { reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn attach(&self, cursor: AttachCursor) -> Result<AttachSnapshot, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::Attach { cursor, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    pub async fn submit_prompt(
        &self,
        caller_origin: CallerOrigin,
        command_id: CommandId,
        expected_state_rev: u64,
        prompt: String,
    ) -> Result<ServerResponse, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::SubmitPrompt {
                caller_origin,
                command_id,
                expected_state_rev,
                prompt,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    pub async fn inject_approval(
        &self,
        risk_level: ConfigRiskLevel,
        title: impl Into<String>,
        summary_text: impl Into<String>,
        diff_preview: Option<String>,
    ) -> Result<ApprovalRequest, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::InjectApproval {
                risk_level,
                title: title.into(),
                summary_text: summary_text.into(),
                diff_preview,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    pub async fn register_external_approval(
        &self,
        request: ApprovalRequest,
    ) -> Result<ApprovalRequest, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::RegisterApproval {
                request,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    pub async fn resolve_approval(
        &self,
        caller_origin: CallerOrigin,
        client_label: impl Into<String>,
        command_id: CommandId,
        approval_id: ApprovalId,
        expected_state_rev: u64,
        decision: ApprovalDecision,
    ) -> Result<ServerResponse, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::ResolveApproval {
                caller_origin,
                client_label: client_label.into(),
                command_id,
                approval_id,
                expected_state_rev,
                decision,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    pub async fn expire_approval(
        &self,
        approval_id: ApprovalId,
        reason: String,
    ) -> Result<bool, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::ExpireApproval {
                approval_id,
                reason,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    pub async fn emit_token_delta(
        &self,
        channel_id: u32,
        delta_utf8: impl Into<Bytes>,
    ) -> Result<HotStreamChunk, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::EmitTokenDelta {
                channel_id,
                delta_utf8: delta_utf8.into(),
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn emit_pty_bytes(
        &self,
        channel_id: u32,
        ansi_bytes: impl Into<Bytes>,
    ) -> Result<HotStreamChunk, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::EmitPtyBytes {
                channel_id,
                ansi_bytes: ansi_bytes.into(),
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn resize_terminal(&self, rows: u16, cols: u16) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::ResizeTerminal {
                rows,
                cols,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn resize_pty(
        &self,
        channel_id: u32,
        rows: u16,
        cols: u16,
    ) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::ResizePty {
                channel_id,
                rows,
                cols,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn close_pty(&self, channel_id: u32) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::ClosePty {
                channel_id,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn complete_turn(
        &self,
        summary_text: impl Into<String>,
    ) -> Result<SemanticEvent, SessionError> {
        self.complete_turn_with_usage(summary_text, None).await
    }

    pub async fn complete_turn_with_usage(
        &self,
        summary_text: impl Into<String>,
        usage: Option<TurnUsageSummary>,
    ) -> Result<SemanticEvent, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::CompleteTurn {
                summary_text: summary_text.into(),
                usage,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    /// Durably appends an arbitrary V2 `SemanticEventPayload` (tool traces, graph transitions,
    /// question cards, permission changes, artifacts, ...) onto this session's hash-chained ledger,
    /// bumping `state_rev` / `last_ledger_seq`, optionally updating `SessionStatus`, and
    /// broadcasting it to attached CLI / Desktop surfaces.
    pub async fn commit_event(
        &self,
        payload: SemanticEventPayload,
        status: Option<SessionStatus>,
    ) -> Result<SemanticEvent, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::CommitEvent {
                payload,
                status,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }
}

impl SessionActorHandle {
    /// Renames the session (`RenameSession`): updates the actor-owned summary title and durably
    /// persists it, so later turn transitions never resurrect the stale title.
    pub async fn rename(&self, title: impl Into<String>) -> Result<SessionSummary, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::Rename {
                title: title.into(),
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    /// Updates the session's bound git branch and durably persists the updated summary.
    pub async fn set_branch(
        &self,
        branch: Option<String>,
    ) -> Result<SessionSummary, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::SetBranch { branch, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    /// Moves the session to another project and durably persists the updated summary.
    pub async fn set_project_id(
        &self,
        project_id: ProjectId,
        worktree_path: Option<Option<String>>,
        branch: Option<Option<String>>,
    ) -> Result<SessionSummary, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorMsg::SetProjectId {
                project_id,
                worktree_path,
                branch,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    /// Stops the actor task immediately (used when deleting a session).
    pub async fn shutdown(&self) {
        let _ = self.cmd_tx.send(ActorMsg::Shutdown).await;
    }
}

struct ResolvedApprovalInfo {
    resolved_by: String,
    #[allow(dead_code)]
    decision: ApprovalDecision,
}

pub(crate) fn spawn_session_actor(
    storage: SqliteStorage,
    summary: SessionSummary,
    pinned_constraints: Vec<String>,
    rolling_summary: String,
    hot_ring_bytes: Option<usize>,
    global_semantic_tx: broadcast::Sender<SemanticEvent>,
) -> SessionActorHandle {
    let session_id = summary.session_id.clone();
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<ActorMsg>(256);
    let (semantic_tx, _) = broadcast::channel(512);
    let (hot_tx, _) = broadcast::channel(1024);

    let handle = SessionActorHandle {
        session_id: session_id.clone(),
        cmd_tx,
        semantic_tx: semantic_tx.clone(),
        hot_tx: hot_tx.clone(),
    };

    tokio::spawn(async move {
        let mut summary = summary;
        let pinned_constraints = pinned_constraints;
        let rolling_summary = rolling_summary;
        let mut graph_state =
            GraphState::new(summary.session_id.clone(), pinned_constraints.clone());
        graph_state.state_rev = summary.state_rev;

        let mut hot_ring = HotStreamRingBuffer::with_capacity_bytes(
            hot_ring_bytes.unwrap_or(DEFAULT_HOT_RING_BYTES),
        );
        let mut vt_shadows: BTreeMap<u32, VtShadowScreen> = BTreeMap::new();
        let mut pending_approvals: BTreeMap<ApprovalId, ApprovalRequest> = BTreeMap::new();
        let mut resolved_approvals: BTreeMap<ApprovalId, ResolvedApprovalInfo> = BTreeMap::new();
        let mut applied_commands: BTreeMap<CommandId, u64> = BTreeMap::new();

        if matches!(summary.status, SessionStatus::InterruptedAwaitingApproval | SessionStatus::Running) {
            summary.status = SessionStatus::Idle;
            if summary.updated_at_ms == 0 {
                summary.updated_at_ms = now_epoch_ms();
            }
            let _ = storage
                .upsert_session(&summary, &pinned_constraints, &rolling_summary)
                .await;
        }

        while let Some(msg) = cmd_rx.recv().await {
            match msg {
                ActorMsg::GetSummary { reply } => {
                    let _ = reply.send(summary.clone());
                }
                ActorMsg::Attach { cursor, reply } => {
                    let res = (|| -> Result<AttachSnapshot, SessionError> {
                        let mut missed_ledger_events = storage
                            .load_events_after(&summary.session_id, cursor.last_ledger_seq)?;
                        let mut pending_ids = BTreeMap::new();
                        let mut resolved_ids = BTreeMap::new();
                        for event in &missed_ledger_events {
                            match &event.payload {
                                SemanticEventPayload::ApprovalPending { request } => {
                                    pending_ids.insert(request.approval_id.clone(), ());
                                }
                                SemanticEventPayload::ApprovalResolved { approval_id, .. } => {
                                    resolved_ids.insert(approval_id.clone(), ());
                                }
                                _ => {}
                            }
                        }
                        for approval_id in pending_ids.keys() {
                            if !resolved_ids.contains_key(approval_id)
                                && !pending_approvals.contains_key(approval_id)
                            {
                                missed_ledger_events.push(SemanticEvent {
                                    session_id: summary.session_id.clone(),
                                    ledger_seq: 0,
                                    state_rev: summary.state_rev,
                                    payload: SemanticEventPayload::ApprovalResolved {
                                        approval_id: approval_id.clone(),
                                        decision: ApprovalDecision::Deny,
                                        resolved_by: "system:approval_expired".to_string(),
                                    },
                                });
                            }
                        }
                        let (mut chunks, evicted_gap, earliest, last_seq) = {
                            let (c, gap, e) = hot_ring.slices_after(cursor.last_stream_seq);
                            (c, gap, e, hot_ring.last_stream_seq())
                        };
                        let mut pty_vt_snapshots: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
                        if cursor.last_stream_seq == 0 || evicted_gap {
                            for (&ch_id, vt) in &vt_shadows {
                                if ch_id == 0 {
                                    continue;
                                }
                                if let Some(ansi) = vt.formatted_ansi_snapshot() {
                                    pty_vt_snapshots.insert(ch_id, ansi);
                                }
                            }
                            if !pty_vt_snapshots.is_empty() {
                                chunks.retain(|c| {
                                    c.tag != FrameTag::PtyStream
                                        || !pty_vt_snapshots.contains_key(&c.channel_id)
                                });
                                for (&ch_id, ansi) in &pty_vt_snapshots {
                                    chunks.push(HotStreamChunk {
                                        stream_seq: last_seq,
                                        tag: FrameTag::PtyStream,
                                        channel_id: ch_id,
                                        payload: Bytes::from(ansi.clone()),
                                    });
                                }
                            }
                        }
                        Ok(AttachSnapshot {
                            summary: summary.clone(),
                            missed_ledger_events,
                            hot_catch_up: HotStreamCatchUp {
                                chunks,
                                evicted_gap,
                                earliest_retained_seq: earliest,
                                last_stream_seq: last_seq,
                                vt_ansi_snapshot: None,
                                pty_vt_snapshots,
                            },
                        })
                    })();
                    let _ = reply.send(res);
                }
                ActorMsg::SubmitPrompt {
                    caller_origin,
                    command_id,
                    expected_state_rev,
                    prompt,
                    reply,
                } => {
                    if caller_origin == CallerOrigin::Untrusted {
                        let _ = reply.send(Err(SessionError::PrivilegeDenied {
                            origin: caller_origin,
                            action: "submit_prompt".into(),
                        }));
                        continue;
                    }
                    if let Some(&applied_rev) = applied_commands.get(&command_id) {
                        let _ = reply.send(Ok(ServerResponse::CommandApplied {
                            command_id,
                            new_state_rev: applied_rev,
                        }));
                        continue;
                    }
                    if summary.state_rev != expected_state_rev {
                        let _ = reply.send(Err(SessionError::Protocol(
                            ProtocolError::RevisionConflict {
                                expected: expected_state_rev,
                                actual: summary.state_rev,
                            },
                        )));
                        continue;
                    }

                    summary.state_rev += 1;
                    summary.last_ledger_seq += 1;
                    summary.status = SessionStatus::Running;
                    summary.updated_at_ms = now_epoch_ms();
                    graph_state.state_rev = summary.state_rev;
                    graph_state
                        .items
                        .push(GraphTurnItem::UserPrompt { prompt: prompt.clone() });

                    let ev = SemanticEvent {
                        session_id: summary.session_id.clone(),
                        ledger_seq: summary.last_ledger_seq,
                        state_rev: summary.state_rev,
                        payload: SemanticEventPayload::UserPromptCommitted { prompt },
                    };

                    let persist_res = persist_turn_transition(
                        &storage,
                        &summary,
                        &pinned_constraints,
                        &rolling_summary,
                        &ev,
                    )
                    .await;
                    match persist_res {
                        Ok(()) => {
                            applied_commands.insert(command_id.clone(), summary.state_rev);
                            let _ = semantic_tx.send(ev.clone());
                            let _ = global_semantic_tx.send(ev);
                            let _ = reply.send(Ok(ServerResponse::CommandApplied {
                                command_id,
                                new_state_rev: summary.state_rev,
                            }));
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
                ActorMsg::InjectApproval {
                    risk_level,
                    title,
                    summary_text,
                    diff_preview,
                    reply,
                } => {
                    summary.state_rev += 1;
                    summary.last_ledger_seq += 1;
                    summary.status = SessionStatus::InterruptedAwaitingApproval;
                    summary.updated_at_ms = now_epoch_ms();

                    let req = ApprovalRequest {
                        approval_id: ApprovalId::new(),
                        session_id: summary.session_id.clone(),
                        expected_state_rev: summary.state_rev,
                        risk_level,
                        title,
                        summary: summary_text,
                        diff_preview,
                        created_at_ms: summary.updated_at_ms,
                        expires_at_ms: None,
                    };
                    pending_approvals.insert(req.approval_id.clone(), req.clone());

                    let ev = SemanticEvent {
                        session_id: summary.session_id.clone(),
                        ledger_seq: summary.last_ledger_seq,
                        state_rev: summary.state_rev,
                        payload: SemanticEventPayload::ApprovalPending {
                            request: req.clone(),
                        },
                    };
                    match persist_turn_transition(
                        &storage,
                        &summary,
                        &pinned_constraints,
                        &rolling_summary,
                        &ev,
                    )
                    .await
                    {
                        Ok(()) => {
                            let _ = semantic_tx.send(ev.clone());
                            let _ = global_semantic_tx.send(ev);
                            let _ = reply.send(Ok(req));
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
                ActorMsg::RegisterApproval { mut request, reply } => {
                    summary.state_rev += 1;
                    summary.last_ledger_seq += 1;
                    summary.status = SessionStatus::InterruptedAwaitingApproval;
                    summary.updated_at_ms = now_epoch_ms();
                    request.session_id = summary.session_id.clone();
                    request.expected_state_rev = summary.state_rev;

                    pending_approvals.insert(request.approval_id.clone(), request.clone());
                    let ev = SemanticEvent {
                        session_id: summary.session_id.clone(),
                        ledger_seq: summary.last_ledger_seq,
                        state_rev: summary.state_rev,
                        payload: SemanticEventPayload::ApprovalPending {
                            request: request.clone(),
                        },
                    };
                    match persist_turn_transition(
                        &storage,
                        &summary,
                        &pinned_constraints,
                        &rolling_summary,
                        &ev,
                    )
                    .await
                    {
                        Ok(()) => {
                            let _ = semantic_tx.send(ev.clone());
                            let _ = global_semantic_tx.send(ev);
                            let _ = reply.send(Ok(request));
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
                ActorMsg::ResolveApproval {
                    caller_origin,
                    client_label,
                    command_id,
                    approval_id,
                    expected_state_rev,
                    decision,
                    reply,
                } => {
                    // ZERO-TRUST GATE: AgentSubprocess can NEVER resolve human approvals!
                    if caller_origin != CallerOrigin::VerifiedHumanSurface {
                        let _ = reply.send(Err(SessionError::PrivilegeDenied {
                            origin: caller_origin,
                            action: "resolve_approval".into(),
                        }));
                        continue;
                    }

                    // Dual-surface idempotent race resolution (GT-05):
                    // If the other surface (e.g., Desktop) resolved this exact ApprovalId 1ms earlier,
                    // return `AlreadyResolvedIdempotent` cleanly instead of failing!
                    if let Some(info) = resolved_approvals.get(&approval_id) {
                        let _ = reply.send(Ok(ServerResponse::AlreadyResolvedIdempotent {
                            command_id,
                            current_state_rev: summary.state_rev,
                            resolved_by: info.resolved_by.clone(),
                        }));
                        continue;
                    }

                    if !pending_approvals.contains_key(&approval_id) {
                        let _ = reply.send(Err(SessionError::Protocol(
                            ProtocolError::ApprovalNotFound(approval_id),
                        )));
                        continue;
                    }

                    if summary.state_rev != expected_state_rev {
                        let _ = reply.send(Err(SessionError::Protocol(
                            ProtocolError::RevisionConflict {
                                expected: expected_state_rev,
                                actual: summary.state_rev,
                            },
                        )));
                        continue;
                    }

                    pending_approvals.remove(&approval_id);
                    resolved_approvals.insert(
                        approval_id.clone(),
                        ResolvedApprovalInfo {
                            resolved_by: client_label.clone(),
                            decision,
                        },
                    );
                    summary.state_rev += 1;
                    summary.last_ledger_seq += 1;
                    summary.status = match decision {
                        ApprovalDecision::ApproveOnce | ApprovalDecision::ApproveForSession => {
                            SessionStatus::Running
                        }
                        ApprovalDecision::Deny => SessionStatus::Paused,
                    };
                    summary.updated_at_ms = now_epoch_ms();

                    let ev = SemanticEvent {
                        session_id: summary.session_id.clone(),
                        ledger_seq: summary.last_ledger_seq,
                        state_rev: summary.state_rev,
                        payload: SemanticEventPayload::ApprovalResolved {
                            approval_id,
                            decision,
                            resolved_by: client_label,
                        },
                    };
                    match persist_turn_transition(
                        &storage,
                        &summary,
                        &pinned_constraints,
                        &rolling_summary,
                        &ev,
                    )
                    .await
                    {
                        Ok(()) => {
                            applied_commands.insert(command_id.clone(), summary.state_rev);
                            let _ = semantic_tx.send(ev.clone());
                            let _ = global_semantic_tx.send(ev);
                            let _ = reply.send(Ok(ServerResponse::CommandApplied {
                                command_id,
                                new_state_rev: summary.state_rev,
                            }));
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
                ActorMsg::ExpireApproval { approval_id, reason, reply } => {
                    let result = expire_pending_approval(
                        &storage,
                        &mut summary,
                        &mut pending_approvals,
                        &mut resolved_approvals,
                        &pinned_constraints,
                        &rolling_summary,
                        &semantic_tx,
                        &global_semantic_tx,
                        approval_id,
                        reason,
                    )
                    .await;
                    let _ = reply.send(result.map(|event| event.is_some()));
                }
                ActorMsg::EmitTokenDelta {
                    channel_id,
                    delta_utf8,
                    reply,
                } => {
                    let chunk = hot_ring.push(FrameTag::TokenDelta, channel_id, delta_utf8);
                    summary.last_stream_seq = chunk.stream_seq;
                    let _ = hot_tx.send(chunk.clone());
                    let _ = reply.send(chunk);
                }
                ActorMsg::EmitPtyBytes {
                    channel_id,
                    ansi_bytes,
                    reply,
                } => {
                    // Hard human-agent terminal isolation: channel 0 is reserved/invalid for user
                    // PTY output and must never pollute any user terminal's shadow screen or stream.
                    if channel_id == 0 {
                        let _ = reply.send(HotStreamChunk {
                            stream_seq: summary.last_stream_seq,
                            tag: FrameTag::PtyStream,
                            channel_id: 0,
                            payload: Bytes::new(),
                        });
                        continue;
                    }
                    vt_shadows
                        .entry(channel_id)
                        .or_default()
                        .feed_pty_bytes(&ansi_bytes);
                    let chunk = hot_ring.push(FrameTag::PtyStream, channel_id, ansi_bytes);
                    summary.last_stream_seq = chunk.stream_seq;
                    let _ = hot_tx.send(chunk.clone());
                    let _ = reply.send(chunk);
                }
                ActorMsg::ResizeTerminal { rows, cols, reply } => {
                    for vt in vt_shadows.values_mut() {
                        vt.resize(rows, cols);
                    }
                    let _ = reply.send(());
                }
                ActorMsg::ResizePty {
                    channel_id,
                    rows,
                    cols,
                    reply,
                } => {
                    if channel_id > 0 {
                        vt_shadows
                            .entry(channel_id)
                            .or_default()
                            .resize(rows, cols);
                    }
                    let _ = reply.send(());
                }
                ActorMsg::ClosePty { channel_id, reply } => {
                    vt_shadows.remove(&channel_id);
                    let _ = reply.send(());
                }
                ActorMsg::CompleteTurn {
                    summary_text,
                    usage,
                    reply,
                } => {
                    if let Err(e) = drain_pending_approvals(
                        &storage,
                        &mut summary,
                        &mut pending_approvals,
                        &mut resolved_approvals,
                        &pinned_constraints,
                        &rolling_summary,
                        &semantic_tx,
                        &global_semantic_tx,
                    )
                    .await
                    {
                        let _ = reply.send(Err(e));
                        continue;
                    }
                    summary.state_rev += 1;
                    summary.last_ledger_seq += 1;
                    summary.status = SessionStatus::Idle;
                    summary.updated_at_ms = now_epoch_ms();

                    let ev = SemanticEvent {
                        session_id: summary.session_id.clone(),
                        ledger_seq: summary.last_ledger_seq,
                        state_rev: summary.state_rev,
                        payload: SemanticEventPayload::TurnCompleted {
                            summary: summary_text,
                            usage,
                        },
                    };
                    match persist_turn_transition(
                        &storage,
                        &summary,
                        &pinned_constraints,
                        &rolling_summary,
                        &ev,
                    )
                    .await
                    {
                        Ok(()) => {
                            let _ = semantic_tx.send(ev.clone());
                            let _ = global_semantic_tx.send(ev.clone());
                            let _ = reply.send(Ok(ev));
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
                ActorMsg::Rename { title, reply } => {
                    summary.title = title;
                    summary.updated_at_ms = now_epoch_ms();
                    let res = storage
                        .upsert_session(&summary, &pinned_constraints, &rolling_summary)
                        .await
                        .map(|()| summary.clone())
                        .map_err(SessionError::from);
                    let _ = reply.send(res);
                }
                ActorMsg::SetBranch { branch, reply } => {
                    summary.branch = branch;
                    summary.updated_at_ms = now_epoch_ms();
                    let res = storage
                        .upsert_session(&summary, &pinned_constraints, &rolling_summary)
                        .await
                        .map(|()| summary.clone())
                        .map_err(SessionError::from);
                    let _ = reply.send(res);
                }
                ActorMsg::SetProjectId {
                    project_id,
                    worktree_path,
                    branch,
                    reply,
                } => {
                    summary.project_id = project_id;
                    if let Some(wp) = worktree_path {
                        summary.worktree_path = wp;
                    }
                    if let Some(br) = branch {
                        summary.branch = br;
                    }
                    summary.updated_at_ms = now_epoch_ms();
                    let res = storage
                        .upsert_session(&summary, &pinned_constraints, &rolling_summary)
                        .await
                        .map(|()| summary.clone())
                        .map_err(SessionError::from);
                    let _ = reply.send(res);
                }
                ActorMsg::Shutdown => {
                    break;
                }
                ActorMsg::CommitEvent {
                    payload,
                    status,
                    reply,
                } => {
                    if matches!(&payload, SemanticEventPayload::TurnCompleted { .. } | SemanticEventPayload::TurnCancelled { .. } | SemanticEventPayload::TurnFailed { .. })
                        && let Err(e) = drain_pending_approvals(
                            &storage,
                            &mut summary,
                            &mut pending_approvals,
                            &mut resolved_approvals,
                            &pinned_constraints,
                            &rolling_summary,
                            &semantic_tx,
                            &global_semantic_tx,
                        )
                        .await
                    {
                        let _ = reply.send(Err(e));
                        continue;
                    }
                    summary.state_rev += 1;
                    summary.last_ledger_seq += 1;
                    if let Some(st) = status {
                        summary.status = st;
                    } else if matches!(
                        &payload,
                        SemanticEventPayload::TurnCompleted { .. }
                            | SemanticEventPayload::TurnCancelled { .. }
                            | SemanticEventPayload::TurnFailed { .. }
                    ) {
                        summary.status = SessionStatus::Idle;
                    }
                    summary.updated_at_ms = now_epoch_ms();
                    graph_state.state_rev = summary.state_rev;

                    let ev = SemanticEvent {
                        session_id: summary.session_id.clone(),
                        ledger_seq: summary.last_ledger_seq,
                        state_rev: summary.state_rev,
                        payload,
                    };
                    match persist_turn_transition(
                        &storage,
                        &summary,
                        &pinned_constraints,
                        &rolling_summary,
                        &ev,
                    )
                    .await
                    {
                        Ok(()) => {
                            let _ = semantic_tx.send(ev.clone());
                            let _ = global_semantic_tx.send(ev.clone());
                            let _ = reply.send(Ok(ev));
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
            }
        }
    });

    handle
}

async fn persist_turn_transition(
    storage: &SqliteStorage,
    summary: &SessionSummary,
    pinned_constraints: &[String],
    rolling_summary: &str,
    event: &SemanticEvent,
) -> Result<(), SessionError> {
    storage
        .upsert_session(summary, pinned_constraints, rolling_summary)
        .await?;
    storage.append_semantic_event(event, None).await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn expire_pending_approval(
    storage: &SqliteStorage,
    summary: &mut SessionSummary,
    pending_approvals: &mut BTreeMap<ApprovalId, ApprovalRequest>,
    resolved_approvals: &mut BTreeMap<ApprovalId, ResolvedApprovalInfo>,
    pinned_constraints: &[String],
    rolling_summary: &str,
    semantic_tx: &broadcast::Sender<SemanticEvent>,
    global_semantic_tx: &broadcast::Sender<SemanticEvent>,
    approval_id: ApprovalId,
    reason: String,
) -> Result<Option<SemanticEvent>, SessionError> {
    if pending_approvals.remove(&approval_id).is_none() {
        return Ok(None);
    }
    resolved_approvals.insert(approval_id.clone(), ResolvedApprovalInfo {
        resolved_by: reason.clone(),
        decision: ApprovalDecision::Deny,
    });
    summary.state_rev += 1;
    summary.last_ledger_seq += 1;
    if pending_approvals.is_empty() && summary.status == SessionStatus::InterruptedAwaitingApproval {
        summary.status = if matches!(reason.as_str(), "system:turn_ended" | "system:daemon_restarted" | "system:turn_cancelled") {
            SessionStatus::Idle
        } else {
            SessionStatus::Running
        };
    }
    summary.updated_at_ms = now_epoch_ms();
    let event = SemanticEvent {
        session_id: summary.session_id.clone(),
        ledger_seq: summary.last_ledger_seq,
        state_rev: summary.state_rev,
        payload: SemanticEventPayload::ApprovalResolved {
            approval_id,
            decision: ApprovalDecision::Deny,
            resolved_by: reason,
        },
    };
    persist_turn_transition(storage, summary, pinned_constraints, rolling_summary, &event).await?;
    let _ = semantic_tx.send(event.clone());
    let _ = global_semantic_tx.send(event.clone());
    Ok(Some(event))
}

#[allow(clippy::too_many_arguments)]
async fn drain_pending_approvals(
    storage: &SqliteStorage,
    summary: &mut SessionSummary,
    pending_approvals: &mut BTreeMap<ApprovalId, ApprovalRequest>,
    resolved_approvals: &mut BTreeMap<ApprovalId, ResolvedApprovalInfo>,
    pinned_constraints: &[String],
    rolling_summary: &str,
    semantic_tx: &broadcast::Sender<SemanticEvent>,
    global_semantic_tx: &broadcast::Sender<SemanticEvent>,
) -> Result<(), SessionError> {
    let approval_ids: Vec<_> = pending_approvals.keys().cloned().collect();
    for approval_id in approval_ids {
        expire_pending_approval(
            storage,
            summary,
            pending_approvals,
            resolved_approvals,
            pinned_constraints,
            rolling_summary,
            semantic_tx,
            global_semantic_tx,
            approval_id,
            "system:turn_ended".to_string(),
        )
        .await?;
    }
    Ok(())
}

pub(crate) fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_storage::{SqliteStorage, StorageConfig};
    use tempfile::TempDir;

    #[tokio::test]
    async fn expiring_approval_persists_deny_and_is_idempotent() {
        let tmp = TempDir::new().unwrap();
        let storage = SqliteStorage::open(StorageConfig {
            root_dir: tmp.path().join("db"),
            group_commit_interval_ms: 10,
            max_batch_size: 32,
            enforce_apfs: true,
        })
        .unwrap();
        let summary = SessionSummary {
            session_id: SessionId("ses_expiry_test".into()),
            project_id: ProjectId("prj_expiry_test".into()),
            title: "Expiry".into(),
            worktree_path: None,
            branch: None,
            status: SessionStatus::Idle,
            state_rev: 1,
            last_ledger_seq: 1,
            last_stream_seq: 0,
            updated_at_ms: now_epoch_ms(),
        };
        storage.upsert_session(&summary, &[], "").await.unwrap();
        let (global_tx, _) = broadcast::channel(8);
        let actor = spawn_session_actor(
            storage.clone(),
            summary,
            Vec::new(),
            String::new(),
            None,
            global_tx,
        );
        let mut events = actor.subscribe_semantic();
        let request = actor
            .inject_approval(ConfigRiskLevel::L1Sensitive, "Approve", "Review", None)
            .await
            .unwrap();
        assert!(matches!(events.recv().await.unwrap().payload, SemanticEventPayload::ApprovalPending { .. }));
        assert!(actor
            .expire_approval(request.approval_id.clone(), "system:approval_timeout".into())
            .await
            .unwrap());
        let resolved = events.recv().await.unwrap();
        assert!(matches!(resolved.payload, SemanticEventPayload::ApprovalResolved {
            decision: ApprovalDecision::Deny,
            ref resolved_by,
            ..
        } if resolved_by == "system:approval_timeout"));
        let ledger = storage.load_events_after(&request.session_id, 1).unwrap();
        assert!(ledger.iter().any(|event| matches!(&event.payload, SemanticEventPayload::ApprovalResolved {
            approval_id, decision: ApprovalDecision::Deny, resolved_by
        } if approval_id == &request.approval_id && resolved_by == "system:approval_timeout")));
        assert!(!actor
            .expire_approval(request.approval_id, "system:approval_timeout".into())
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn attach_reconciles_orphaned_approval_and_boot_is_idle() {
        let tmp = TempDir::new().unwrap();
        let storage = SqliteStorage::open(StorageConfig {
            root_dir: tmp.path().join("db"),
            group_commit_interval_ms: 10,
            max_batch_size: 32,
            enforce_apfs: true,
        })
        .unwrap();
        let sid = SessionId("ses_orphan_test".into());
        let request = ApprovalRequest {
            approval_id: ApprovalId("apr_orphan_test".into()),
            session_id: sid.clone(),
            expected_state_rev: 2,
            risk_level: ConfigRiskLevel::L1Sensitive,
            title: "Old approval".into(),
            summary: "Historical".into(),
            diff_preview: None,
            created_at_ms: 0,
            expires_at_ms: None,
        };
        let summary = SessionSummary {
            session_id: sid.clone(),
            project_id: ProjectId("prj_orphan_test".into()),
            title: "Orphan".into(),
            worktree_path: None,
            branch: None,
            status: SessionStatus::InterruptedAwaitingApproval,
            state_rev: 2,
            last_ledger_seq: 2,
            last_stream_seq: 0,
            updated_at_ms: now_epoch_ms(),
        };
        storage.upsert_session(&summary, &[], "").await.unwrap();
        storage
            .append_semantic_event(
                &SemanticEvent {
                    session_id: sid.clone(),
                    ledger_seq: 1,
                    state_rev: 1,
                    payload: SemanticEventPayload::SessionCreated { title: "Orphan".into() },
                },
                None,
            )
            .await
            .unwrap();
        storage
            .append_semantic_event(
                &SemanticEvent {
                    session_id: sid.clone(),
                    ledger_seq: 2,
                    state_rev: 2,
                    payload: SemanticEventPayload::ApprovalPending { request },
                },
                None,
            )
            .await
            .unwrap();
        let (global_tx, _) = broadcast::channel(8);
        let actor = spawn_session_actor(storage, summary, Vec::new(), String::new(), None, global_tx);
        let attached = actor.attach(AttachCursor::default()).await.unwrap();
        assert_eq!(attached.summary.status, SessionStatus::Idle);
        assert!(attached.missed_ledger_events.iter().any(|event| matches!(&event.payload, SemanticEventPayload::ApprovalResolved {
            approval_id, decision: ApprovalDecision::Deny, resolved_by
        } if approval_id == &ApprovalId("apr_orphan_test".into()) && resolved_by == "system:approval_expired")));
    }
}

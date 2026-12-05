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
        let mut vt_shadow = VtShadowScreen::default();
        let mut pending_approvals: BTreeMap<ApprovalId, ApprovalRequest> = BTreeMap::new();
        let mut resolved_approvals: BTreeMap<ApprovalId, ResolvedApprovalInfo> = BTreeMap::new();
        let mut applied_commands: BTreeMap<CommandId, u64> = BTreeMap::new();

        while let Some(msg) = cmd_rx.recv().await {
            match msg {
                ActorMsg::GetSummary { reply } => {
                    let _ = reply.send(summary.clone());
                }
                ActorMsg::Attach { cursor, reply } => {
                    let res = (|| -> Result<AttachSnapshot, SessionError> {
                        let missed_ledger_events = storage
                            .load_events_after(&summary.session_id, cursor.last_ledger_seq)?;
                        let (chunks, evicted_gap, earliest, last_seq) = {
                            let (c, gap, e) = hot_ring.slices_after(cursor.last_stream_seq);
                            (c, gap, e, hot_ring.last_stream_seq())
                        };
                        let vt_ansi_snapshot = if cursor.last_stream_seq == 0 || evicted_gap {
                            vt_shadow.formatted_ansi_snapshot()
                        } else {
                            None
                        };
                        Ok(AttachSnapshot {
                            summary: summary.clone(),
                            missed_ledger_events,
                            hot_catch_up: HotStreamCatchUp {
                                chunks,
                                evicted_gap,
                                earliest_retained_seq: earliest,
                                last_stream_seq: last_seq,
                                vt_ansi_snapshot,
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
                    vt_shadow.feed_pty_bytes(&ansi_bytes);
                    let chunk = hot_ring.push(FrameTag::PtyStream, channel_id, ansi_bytes);
                    summary.last_stream_seq = chunk.stream_seq;
                    let _ = hot_tx.send(chunk.clone());
                    let _ = reply.send(chunk);
                }
                ActorMsg::ResizeTerminal { rows, cols, reply } => {
                    vt_shadow.resize(rows, cols);
                    let _ = reply.send(());
                }
                ActorMsg::CompleteTurn {
                    summary_text,
                    usage,
                    reply,
                } => {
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
                    summary.state_rev += 1;
                    summary.last_ledger_seq += 1;
                    if let Some(st) = status {
                        summary.status = st;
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

pub(crate) fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

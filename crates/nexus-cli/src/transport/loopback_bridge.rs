//! Standalone `LoopbackDaemon` transport & real-UDS 9-byte `WireFrame` bridge for
//! Day-1 parallel operation and E2E multi-surface race testing before `T1` merges.

use bytes::BytesMut;
use nexus_protocol::{
    AttachCursor, ClientRequest, FrameTag, LoopbackDaemon, ProtocolError, SemanticEvent,
    ServerResponse, WireFrame,
};
use nexus_types::{ApprovalDecision, ApprovalId, ApprovalRequest, CommandId, SessionId};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, broadcast, watch};

use super::TransportError;
use super::framing::{
    ClientStreamItem, PtyStreamEvent, TelemetrySnapshot, TokenDeltaEvent,
    encode_control_response, encode_pty_chunk, encode_semantic_event, encode_token_delta,
};

struct LoopbackTracker {
    attached_session: Option<SessionId>,
    cursor: AttachCursor,
    delivered_ledger_seq: BTreeMap<SessionId, u64>,
}

/// Direct in-process wrapper over `nexus_protocol::LoopbackDaemon` (`--loopback`).
#[derive(Clone)]
pub struct LoopbackTransportClient {
    daemon: Arc<LoopbackDaemon>,
    client_label: String,
    stream_tx: broadcast::Sender<ClientStreamItem>,
    attached: Arc<Mutex<LoopbackTracker>>,
}

impl LoopbackTransportClient {
    pub fn new(daemon: Arc<LoopbackDaemon>, client_label: impl Into<String>) -> Self {
        let (stream_tx, _) = broadcast::channel(1024);
        let mut sem_rx = daemon.subscribe();
        let tx_clone = stream_tx.clone();
        let attached = Arc::new(Mutex::new(LoopbackTracker {
            attached_session: None,
            cursor: AttachCursor::default(),
            delivered_ledger_seq: BTreeMap::new(),
        }));
        let attached_clone = attached.clone();

        tokio::spawn(async move {
            while let Ok(ev) = sem_rx.recv().await {
                let should_send = {
                    let mut guard = attached_clone.lock().await;
                    let entry = guard
                        .delivered_ledger_seq
                        .entry(ev.session_id.clone())
                        .or_insert(0);
                    if ev.ledger_seq <= *entry {
                        false
                    } else {
                        *entry = ev.ledger_seq;
                        if guard.attached_session.as_ref() == Some(&ev.session_id) {
                            guard.cursor.last_ledger_seq =
                                guard.cursor.last_ledger_seq.max(ev.ledger_seq);
                        }
                        true
                    }
                };
                if should_send {
                    let _ = tx_clone.send(ClientStreamItem::Semantic(ev));
                }
            }
        });

        Self {
            daemon,
            client_label: client_label.into(),
            stream_tx,
            attached,
        }
    }

    pub fn daemon(&self) -> &Arc<LoopbackDaemon> {
        &self.daemon
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ClientStreamItem> {
        self.stream_tx.subscribe()
    }

    pub fn emit_synthetic(&self, item: ClientStreamItem) {
        let _ = self.stream_tx.send(item);
    }

    pub async fn cursor_snapshot(&self) -> (Option<SessionId>, AttachCursor, u64) {
        let guard = self.attached.lock().await;
        (guard.attached_session.clone(), guard.cursor, 0)
    }

    pub async fn request(&self, req: ClientRequest) -> Result<ServerResponse, TransportError> {
        let orig = req.clone();
        match self.daemon.handle(&self.client_label, req).await {
            Ok(resp) => {
                if let (
                    ClientRequest::AttachSession { session_id, .. },
                    ServerResponse::Attached {
                        summary,
                        missed_events,
                    },
                ) = (&orig, &resp)
                {
                    let mut guard = self.attached.lock().await;
                    let mut max_seen = guard
                        .delivered_ledger_seq
                        .get(session_id)
                        .copied()
                        .unwrap_or(0);
                    if guard.attached_session.as_ref() != Some(session_id) {
                        guard.attached_session = Some(session_id.clone());
                        guard.cursor = AttachCursor {
                            last_ledger_seq: max_seen,
                            last_stream_seq: 0,
                        };
                    }
                    max_seen = max_seen.max(guard.cursor.last_ledger_seq);
                    for ev in missed_events {
                        if ev.ledger_seq > max_seen {
                            max_seen = ev.ledger_seq;
                            let _ = self.stream_tx.send(ClientStreamItem::Semantic(ev.clone()));
                        }
                    }
                    max_seen = max_seen.max(summary.last_ledger_seq);
                    guard.cursor.last_ledger_seq = max_seen;
                    guard.delivered_ledger_seq.insert(session_id.clone(), max_seen);
                }
                Ok(resp)
            }
            Err(err) => Ok(protocol_error_to_response(err)),
        }
    }
}

pub fn protocol_error_to_response(err: ProtocolError) -> ServerResponse {
    match err {
        ProtocolError::SessionNotFound(sid) => ServerResponse::Error {
            code: "ERR_SESSION_NOT_FOUND".to_string(),
            message: format!("session not found: {sid}"),
        },
        ProtocolError::RevisionConflict { expected, actual } => ServerResponse::Error {
            code: "ERR_REVISION_CONFLICT".to_string(),
            message: format!(
                "optimistic CAS revision conflict: expected {expected}, actual {actual}"
            ),
        },
        ProtocolError::ApprovalNotFound(aid) => ServerResponse::Error {
            code: "ERR_APPROVAL_NOT_FOUND".to_string(),
            message: format!("approval not found or already resolved: {aid}"),
        },
        other => ServerResponse::Error {
            code: "ERR_PROTOCOL".to_string(),
            message: other.to_string(),
        },
    }
}

/// Real Unix Domain Socket server speaking the 9-byte `WireFrame` protocol over `LoopbackDaemon`.
/// Used strictly for local UDS transport verification, disconnect/reconnect tests, and PTY E2E.
pub struct LoopbackUdsServer {
    socket_path: PathBuf,
    daemon: Arc<LoopbackDaemon>,
    extra_tx: broadcast::Sender<WireFrame>,
    pty_stdin_tx: broadcast::Sender<(u32, Vec<u8>)>,
    drop_conn_tx: watch::Sender<u64>,
    shutdown_tx: watch::Sender<bool>,
}

impl LoopbackUdsServer {
    pub fn bind(socket_path: impl AsRef<Path>, daemon: Arc<LoopbackDaemon>) -> std::io::Result<Self> {
        let path = socket_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::FileTypeExt;
                if !meta.file_type().is_socket() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("refusing to overwrite non-socket file: {}", path.display()),
                    ));
                }
            }
            let _ = std::fs::remove_file(&path);
        }
        let listener = UnixListener::bind(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }

        let (extra_tx, _) = broadcast::channel::<WireFrame>(512);
        let (pty_stdin_tx, _) = broadcast::channel::<(u32, Vec<u8>)>(256);
        let (drop_conn_tx, drop_conn_rx) = watch::channel(0u64);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let daemon_clone = daemon.clone();
        let extra_tx_clone = extra_tx.clone();
        let pty_stdin_tx_clone = pty_stdin_tx.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        if let Ok((stream, _)) = accept_res {
                            let d = daemon_clone.clone();
                            let sem_rx = d.subscribe();
                            let ex_rx = extra_tx_clone.subscribe();
                            let drop_rx = drop_conn_rx.clone();
                            let stop_rx = shutdown_rx.clone();
                            let pty_in = pty_stdin_tx_clone.clone();
                            tokio::spawn(serve_uds_connection(stream, d, sem_rx, ex_rx, pty_in, drop_rx, stop_rx));
                        }
                    }
                }
            }
        });

        Ok(Self {
            socket_path: path,
            daemon,
            extra_tx,
            pty_stdin_tx,
            drop_conn_tx,
            shutdown_tx,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn daemon(&self) -> &Arc<LoopbackDaemon> {
        &self.daemon
    }

    pub fn broadcast_token_delta(&self, channel_id: u32, ev: &TokenDeltaEvent) {
        if let Ok(frame) = encode_token_delta(channel_id, ev) {
            let _ = self.extra_tx.send(frame);
        }
    }

    /// Injects a semantic event into connected CLI clients for headless event projection tests.
    pub fn broadcast_semantic_event(&self, channel_id: u32, ev: &SemanticEvent) {
        if let Ok(frame) = encode_semantic_event(channel_id, ev) {
            let _ = self.extra_tx.send(frame);
        }
    }

    pub fn subscribe_pty_stdin(&self) -> broadcast::Receiver<(u32, Vec<u8>)> {
        self.pty_stdin_tx.subscribe()
    }

    pub fn broadcast_pty_bytes(&self, channel_id: u32, raw_ansi: impl Into<bytes::Bytes>) {
        let _ = self.extra_tx.send(encode_pty_chunk(channel_id, raw_ansi));
    }

    /// Force-closes all currently active UDS client sockets while keeping `LoopbackDaemon`
    /// alive (or allowing rebind) to test client `AttachCursor` disconnect/reconnect catch-up.
    pub fn force_drop_active_connections(&self) {
        let next = *self.drop_conn_tx.borrow() + 1;
        let _ = self.drop_conn_tx.send(next);
    }

    pub async fn inject_approval(
        &self,
        session_id: &SessionId,
        title: impl Into<String>,
        summary: impl Into<String>,
    ) -> Result<ApprovalRequest, ProtocolError> {
        self.daemon
            .inject_pending_approval(session_id, title, summary)
            .await
    }

    pub async fn resolve_from_desktop(
        &self,
        session_id: &SessionId,
        approval_id: &ApprovalId,
        expected_state_rev: u64,
        decision: ApprovalDecision,
    ) -> Result<ServerResponse, ProtocolError> {
        self.daemon
            .handle(
                "Nexus.app",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: session_id.clone(),
                    approval_id: approval_id.clone(),
                    expected_state_rev,
                    decision,
                },
            )
            .await
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl Drop for LoopbackUdsServer {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

async fn serve_uds_connection(
    stream: UnixStream,
    daemon: Arc<LoopbackDaemon>,
    mut sem_rx: broadcast::Receiver<SemanticEvent>,
    mut extra_rx: broadcast::Receiver<WireFrame>,
    pty_stdin_tx: broadcast::Sender<(u32, Vec<u8>)>,
    mut drop_rx: watch::Receiver<u64>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let (mut reader, mut writer) = stream.into_split();
    let mut buf = BytesMut::with_capacity(32 * 1024);
    let mut client_label = "nexus-cli".to_string();
    let initial_drop_gen = *drop_rx.borrow();
    let mut next_pty_id: u64 = 1;

    loop {
        while let Ok(Some(frame)) = WireFrame::try_decode(&mut buf) {
            if frame.tag == FrameTag::ControlRpc
                && let Ok(req) = serde_json::from_slice::<ClientRequest>(&frame.payload)
            {
                if let ClientRequest::Hello { client_kind, .. } = &req {
                    client_label = match client_kind {
                        nexus_protocol::ClientKind::MacOsDesktop => "Nexus.app".to_string(),
                        nexus_protocol::ClientKind::CliTui => "nexus-cli".to_string(),
                        nexus_protocol::ClientKind::CliHeadless => "nexus-cli-headless".to_string(),
                        nexus_protocol::ClientKind::E2eHarness => "nexus-e2e".to_string(),
                        nexus_protocol::ClientKind::ExternalMcp => "nexus-mcp-external".to_string(),
                    };
                }
                let resp = match req {
                    ClientRequest::SpawnSessionPty { session_id } => {
                        let pty_id = next_pty_id;
                        next_pty_id = next_pty_id.saturating_add(1);
                        ServerResponse::SessionPtySpawned { session_id, pty_id }
                    }
                    ClientRequest::WriteSessionPtyStdin { pty_id, data, .. } => {
                        if let Ok(channel) = u32::try_from(pty_id) {
                            let _ = pty_stdin_tx.send((channel, data.as_bytes().to_vec()));
                        }
                        ServerResponse::CommandApplied {
                            command_id: CommandId::new(),
                            new_state_rev: 0,
                        }
                    }
                    ClientRequest::ResizeSessionPty { .. }
                    | ClientRequest::CloseSessionPty { .. }
                    | ClientRequest::MarkSessionHeadless { .. }
                    | ClientRequest::SetSessionBranch { .. } => ServerResponse::CommandApplied {
                        command_id: CommandId::new(),
                        new_state_rev: 0,
                    },
                    ClientRequest::ListPendingQuestions { .. } => {
                        ServerResponse::PendingQuestionList { items: Vec::new() }
                    }
                    other => match daemon.handle(&client_label, other).await {
                        Ok(r) => r,
                        Err(e) => protocol_error_to_response(e),
                    },
                };
                if let Ok(resp_frame) = encode_control_response(frame.channel_id, &resp)
                    && let Ok(bytes) = resp_frame.encode()
                    && writer.write_all(&bytes).await.is_err()
                {
                    return;
                }
            }
        }

        tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    return;
                }
            }
            _ = drop_rx.changed() => {
                if *drop_rx.borrow() != initial_drop_gen {
                    return;
                }
            }
            sem_ev = sem_rx.recv() => {
                if let Ok(ev) = sem_ev
                    && let Ok(frame) = encode_semantic_event(0, &ev)
                    && let Ok(bytes) = frame.encode()
                    && writer.write_all(&bytes).await.is_err()
                {
                    return;
                }
            }
            extra_frame = extra_rx.recv() => {
                if let Ok(frame) = extra_frame
                    && let Ok(bytes) = frame.encode()
                    && writer.write_all(&bytes).await.is_err()
                {
                    return;
                }
            }
            read_res = reader.read_buf(&mut buf) => {
                match read_res {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
            }
        }
    }
}

/// Seeds realistic view-projection sample data into a `LoopbackTransportClient` when `--loopback`
/// is invoked interactively so TUI panes (Sidebar, Reasoning, Diff, PTY, StateGraph) are immediately live.
pub async fn seed_loopback_showcase(
    client: &LoopbackTransportClient,
) -> Result<SessionId, TransportError> {
    use nexus_types::{BenchmarkMetrics, GraphNodeStatus, ModelRole, ProjectId, SubAgentRunId};

    let created = client
        .request(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId("prj_nexus_workspace".to_string()),
            title: "统一传输层与 L1 差异审批联调".to_string(),
            workspace_root: None,
            permission_mode: None,
        })
        .await?;

    let session_id = match created {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
    };

    let _ = client
        .request(ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor: AttachCursor::default(),
        })
        .await?;

    let _ = client
        .request(ClientRequest::SubmitPrompt {
            command_id: CommandId::new(),
            session_id: session_id.clone(),
            expected_state_rev: 1,
            prompt: "核验 9 字节多路复用分帧与双端乐观 CAS 审批互消".to_string(),
        })
        .await?;

    client.emit_synthetic(ClientStreamItem::TokenDelta(TokenDeltaEvent {
        session_id: Some(session_id.clone()),
        stream_seq: 1,
        lane: super::framing::TokenLane::Reasoning,
        delta: "正在核对 AttachCursor(last_ledger_seq, last_stream_seq) 与 expected_state_rev 乐观并发版本号..."
            .to_string(),
    }));
    client.emit_synthetic(ClientStreamItem::TokenDelta(TokenDeltaEvent {
        session_id: Some(session_id.clone()),
        stream_seq: 2,
        lane: super::framing::TokenLane::Assistant,
        delta: "已连接共享守护内核（Loopback 演练态）：按 Ctrl+D 展开变更 Diff，按 Ctrl+P 打开交互终端，按 Ctrl+L 切换中/EN。"
            .to_string(),
    }));
    client.emit_synthetic(ClientStreamItem::PtyOutput(PtyStreamEvent {
        session_id: Some(session_id.clone()),
        channel_id: 1,
        stream_seq: 3,
        data: b"\x1b[1;36m$ cargo test -p nexus-protocol\x1b[0m\r\nrunning 2 tests\r\ntest tests::nine_byte_wire_frame_roundtrip_and_partial_read ... \x1b[32mok\x1b[0m\r\ntest tests::dual_surface_optimistic_cas_approval_is_idempotent ... \x1b[32mok\x1b[0m\r\n".to_vec(),
    }));
    client.emit_synthetic(ClientStreamItem::Telemetry(TelemetrySnapshot {
        session_id: Some(session_id.clone()),
        graph_mode: "Fast-Loop".to_string(),
        current_node: "ReasonNode ⇄ ActNode".to_string(),
        node_status: GraphNodeStatus::Running,
        subagents: vec![super::framing::SubAgentCapsule {
            run_id: SubAgentRunId::new(),
            role: ModelRole::SubagentExplore,
            label: "CJK Width Verify".to_string(),
            progress_pct: 100,
            used_tokens: 1_180,
            budget_tokens: 4_000,
            finished: true,
        }],
        metrics: BenchmarkMetrics {
            input_tokens: 3_420,
            output_tokens: 612,
            cache_read_tokens: 2_940,
            checkpoint_restore_us: 420,
            idempotency_hit_count: 1,
            policy_intercept_l1_count: 0,
            policy_intercept_l2_count: 0,
            ipc_catchup_ms: 1,
        },
    }));

    Ok(session_id)
}

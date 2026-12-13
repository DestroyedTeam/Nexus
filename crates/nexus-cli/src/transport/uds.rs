//! Multiplexed 9-byte `WireFrame` Unix Domain Socket client with priority outbound
//! scheduling and automatic `AttachCursor { last_ledger_seq, last_stream_seq }` reconnect catch-up.

use bytes::BytesMut;
use nexus_protocol::{
    AttachCursor, ClientKind, ClientRequest, FrameTag, SemanticEvent, SemanticEventPayload,
    ServerResponse, WireFrame,
};
use nexus_types::{PROTOCOL_VERSION, SessionId};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot, watch};

use super::TransportError;
use super::framing::{
    ClientStreamItem, ConnectionStatus, decode_pty_frame, decode_token_delta_frame,
    encode_control_request,
};
use super::spawner::{SpawnOptions, ensure_daemon_and_connect};

#[derive(Debug, Clone)]
pub struct UdsClientConfig {
    pub socket_path: PathBuf,
    pub client_kind: ClientKind,
    pub client_label: String,
    pub spawn: SpawnOptions,
    pub reconnect_max_attempts: u32,
    pub rpc_timeout: Duration,
}

// The configured deadline remains a floor for network and model-backed work.
fn request_timeout(req: &ClientRequest, base: Duration) -> Duration {
    use ClientRequest::*;
    let seconds = match req {
        AskSideQuestion { .. } | CompactSession { .. } | InvokeSkill { .. }
        | InstallMarketplacePackage { .. } | InstallMarketplacePackageFromUrl { .. }
        | RagIndexPaths { .. } => 180,
        ListAvailableModels { force_refresh: true } | WebSearch { .. } | WebFetch { .. }
        | RagQuery { .. } | PrCreate { .. } | IssueCreate { .. } | CollectDiagnostics { .. }
        | SubmitFeedbackIssue { .. } | SearchPublicMarketplace { .. }
        | SearchMarketplaceDetailed { .. } => 120,
        _ => return base,
    };
    base.max(Duration::from_secs(seconds))
}

impl Default for UdsClientConfig {
    fn default() -> Self {
        Self {
            socket_path: super::spawner::default_ui_socket_path(),
            client_kind: ClientKind::CliTui,
            client_label: "nexus-cli".to_string(),
            spawn: SpawnOptions::default(),
            reconnect_max_attempts: 24,
            rpc_timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct CursorTracker {
    attached_session: Option<SessionId>,
    cursor: AttachCursor,
    delivered_ledger_seq: BTreeMap<SessionId, u64>,
    delivered_stream_seq: BTreeMap<SessionId, u64>,
    daemon_boot_id: String,
    daemon_version: String,
    last_catchup_ms: u64,
}

type RpcReplyTx = oneshot::Sender<Result<ServerResponse, TransportError>>;
type PendingRpcMap = BTreeMap<u32, (ClientRequest, RpcReplyTx)>;

struct RpcCommand {
    req: ClientRequest,
    reply: RpcReplyTx,
}

pub fn next_free_channel(counter: &AtomicU32, pending: &PendingRpcMap) -> u32 {
    loop {
        let id = counter.fetch_add(1, Ordering::Relaxed);
        if id != 0 && !pending.contains_key(&id) {
            return id;
        }
    }
}

fn next_handshake_channel(counter: &AtomicU32) -> u32 {
    loop {
        let id = counter.fetch_add(1, Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

#[derive(Clone)]
pub struct UdsTransportClient {
    rpc_tx: mpsc::Sender<RpcCommand>,
    stream_tx: broadcast::Sender<ClientStreamItem>,
    status_rx: watch::Receiver<ConnectionStatus>,
    tracker: Arc<Mutex<CursorTracker>>,
    shutdown_tx: mpsc::Sender<()>,
    rpc_timeout: Duration,
}

impl UdsTransportClient {
    pub async fn connect(config: UdsClientConfig) -> Result<Self, TransportError> {
        let stream = ensure_daemon_and_connect(&config.socket_path, &config.spawn).await?;
        let (rpc_tx, rpc_rx) = mpsc::channel::<RpcCommand>(128);
        let (stream_tx, _) = broadcast::channel::<ClientStreamItem>(1024);
        let (status_tx, status_rx) = watch::channel(ConnectionStatus::Connecting);
        let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>(1);
        let tracker = Arc::new(Mutex::new(CursorTracker::default()));

        let (ready_tx, ready_rx) = oneshot::channel::<Result<(), TransportError>>();

        tokio::spawn(run_supervisor(
            config.clone(),
            stream,
            rpc_rx,
            stream_tx.clone(),
            status_tx,
            tracker.clone(),
            shutdown_rx,
            Some(ready_tx),
        ));

        ready_rx
            .await
            .map_err(|_| TransportError::Disconnected("supervisor exited during hello".into()))??;

        Ok(Self {
            rpc_tx,
            stream_tx,
            status_rx,
            tracker,
            shutdown_tx,
            rpc_timeout: config.rpc_timeout,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ClientStreamItem> {
        self.stream_tx.subscribe()
    }

    pub fn status(&self) -> ConnectionStatus {
        self.status_rx.borrow().clone()
    }

    pub async fn cursor_snapshot(&self) -> (Option<SessionId>, AttachCursor, u64) {
        let guard = self.tracker.lock().await;
        (
            guard.attached_session.clone(),
            guard.cursor,
            guard.last_catchup_ms,
        )
    }

    pub async fn request(&self, req: ClientRequest) -> Result<ServerResponse, TransportError> {
        let budget = request_timeout(&req, self.rpc_timeout);
        tokio::time::timeout(budget, async {
            let (reply, rx) = oneshot::channel();
            self.rpc_tx.send(RpcCommand { req, reply }).await
                .map_err(|_| TransportError::Disconnected("UDS supervisor closed".into()))?;
            rx.await.map_err(|_| TransportError::Disconnected("RPC channel dropped".into()))?
        }).await.map_err(|_| TransportError::RpcTimeout(budget.as_millis() as u64))?
    }

    pub async fn shutdown(&self) {
        let _ = self.shutdown_tx.send(()).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_supervisor(
    config: UdsClientConfig,
    initial_stream: tokio::net::UnixStream,
    mut rpc_rx: mpsc::Receiver<RpcCommand>,
    stream_tx: broadcast::Sender<ClientStreamItem>,
    status_tx: watch::Sender<ConnectionStatus>,
    tracker: Arc<Mutex<CursorTracker>>,
    mut shutdown_rx: mpsc::Receiver<()>,
    mut initial_ready: Option<oneshot::Sender<Result<(), TransportError>>>,
) {
    let next_channel = AtomicU32::new(1);
    let mut current_stream = Some(initial_stream);

    loop {
        let stream = match current_stream.take() {
            Some(s) => s,
            None => match reconnect_loop(&config, &stream_tx, &status_tx, &mut shutdown_rx).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    drain_queued_rpcs(&mut rpc_rx, "client shutdown");
                    return;
                }
                Err(err) => {
                    let msg = err.to_string();
                    drain_queued_rpcs(&mut rpc_rx, &msg);
                    let st = ConnectionStatus::Disconnected { reason: msg };
                    let _ = status_tx.send(st.clone());
                    let _ = stream_tx.send(ClientStreamItem::ConnectionChanged(st));
                    return;
                }
            },
        };

        let (mut reader, mut writer) = stream.into_split();
        let mut read_buf = BytesMut::with_capacity(64 * 1024);

        let catchup_started = Instant::now();
        match perform_handshake_and_catchup(
            &config,
            &next_channel,
            &mut reader,
            &mut writer,
            &mut read_buf,
            &tracker,
            &stream_tx,
        )
        .await
        {
            Ok((boot_id, daemon_version, catchup_count)) => {
                {
                    let mut guard = tracker.lock().await;
                    guard.daemon_boot_id = boot_id.clone();
                    guard.daemon_version = daemon_version.clone();
                    guard.last_catchup_ms = catchup_started.elapsed().as_millis() as u64;
                }
                let st = ConnectionStatus::Connected {
                    mode: "uds".to_string(),
                    daemon_boot_id: boot_id,
                    daemon_version,
                    catchup_events: catchup_count,
                };
                let _ = status_tx.send(st.clone());
                let _ = stream_tx.send(ClientStreamItem::ConnectionChanged(st));
                if let Some(tx) = initial_ready.take() {
                    let _ = tx.send(Ok(()));
                }
            }
            Err(err) => {
                if let Some(tx) = initial_ready.take() {
                    let _ = tx.send(Err(err));
                    return;
                }
                continue;
            }
        }

        let mut pending_rpcs: PendingRpcMap = BTreeMap::new();
        let mut deferred_attach_events: Vec<SemanticEvent> = Vec::new();

        let disconnect_reason: String = loop {
            match drain_buffered_frames(
                &mut read_buf,
                &mut pending_rpcs,
                &mut deferred_attach_events,
                &tracker,
                &stream_tx,
            )
            .await
            {
                Ok(()) => {}
                Err(e) => break e.to_string(),
            }

            tokio::select! {
                biased;

                _ = shutdown_rx.recv() => {
                    for (_, (_, reply)) in pending_rpcs {
                        let _ = reply.send(Err(TransportError::Disconnected("client shutdown".into())));
                    }
                    drain_queued_rpcs(&mut rpc_rx, "client shutdown");
                    return;
                }

                maybe_cmd = rpc_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        return;
                    };
                    if cmd.reply.is_closed() {
                        continue;
                    }
                    pending_rpcs.retain(|_, (_, reply)| !reply.is_closed());
                    let ch_id = next_free_channel(&next_channel, &pending_rpcs);
                    let wire = match encode_control_request(ch_id, &cmd.req) {
                        Ok(f) => match f.encode() {
                            Ok(b) => b,
                            Err(e) => {
                                let _ = cmd.reply.send(Err(TransportError::Protocol(e)));
                                continue;
                            }
                        },
                        Err(e) => {
                            let _ = cmd.reply.send(Err(TransportError::Protocol(e)));
                            continue;
                        }
                    };
                    if let Err(io_err) = writer.write_all(&wire).await {
                        let _ = cmd.reply.send(Err(TransportError::Disconnected(io_err.to_string())));
                        break io_err.to_string();
                    }
                    pending_rpcs.insert(ch_id, (cmd.req, cmd.reply));
                }

                read_res = reader.read_buf(&mut read_buf) => {
                    match read_res {
                        Ok(0) => break "EOF from nexusd socket".to_string(),
                        Ok(_) => {}
                        Err(e) => break e.to_string(),
                    }
                }
            }
        };

        for (_, (_, reply)) in pending_rpcs {
            let _ = reply.send(Err(TransportError::Disconnected(disconnect_reason.clone())));
        }
        let st = ConnectionStatus::Reconnecting {
            attempt: 1,
            reason: disconnect_reason,
        };
        let _ = status_tx.send(st.clone());
        let _ = stream_tx.send(ClientStreamItem::ConnectionChanged(st));
    }
}

fn drain_queued_rpcs(rpc_rx: &mut mpsc::Receiver<RpcCommand>, reason: &str) {
    while let Ok(cmd) = rpc_rx.try_recv() {
        let _ = cmd
            .reply
            .send(Err(TransportError::Disconnected(reason.to_string())));
    }
}

async fn reconnect_loop(
    config: &UdsClientConfig,
    stream_tx: &broadcast::Sender<ClientStreamItem>,
    status_tx: &watch::Sender<ConnectionStatus>,
    shutdown_rx: &mut mpsc::Receiver<()>,
) -> Result<Option<tokio::net::UnixStream>, TransportError> {
    let mut delay = Duration::from_millis(15);
    for attempt in 1..=config.reconnect_max_attempts {
        let st = ConnectionStatus::Reconnecting {
            attempt,
            reason: format!("reconnecting to {}", config.socket_path.display()),
        };
        let _ = status_tx.send(st.clone());
        let _ = stream_tx.send(ClientStreamItem::ConnectionChanged(st));

        tokio::select! {
            _ = shutdown_rx.recv() => return Ok(None),
            _ = tokio::time::sleep(delay) => {}
        }

        if let Ok(stream) = ensure_daemon_and_connect(&config.socket_path, &config.spawn).await {
            return Ok(Some(stream));
        }
        delay = (delay * 2).min(Duration::from_millis(250));
    }
    Err(TransportError::Disconnected(format!(
        "exceeded {} reconnect attempts to {}",
        config.reconnect_max_attempts,
        config.socket_path.display()
    )))
}

async fn perform_handshake_and_catchup(
    config: &UdsClientConfig,
    next_channel: &AtomicU32,
    reader: &mut tokio::net::unix::OwnedReadHalf,
    writer: &mut tokio::net::unix::OwnedWriteHalf,
    read_buf: &mut BytesMut,
    tracker: &Arc<Mutex<CursorTracker>>,
    stream_tx: &broadcast::Sender<ClientStreamItem>,
) -> Result<(String, String, usize), TransportError> {
    let reattach_target = {
        let guard = tracker.lock().await;
        guard.attached_session.clone().map(|sid| (sid, guard.cursor))
    };

    let mut deferred_live: Vec<SemanticEvent> = Vec::new();
    let hello_ch = next_handshake_channel(next_channel);
    let hello = ClientRequest::Hello {
        protocol_version: PROTOCOL_VERSION,
        client_kind: config.client_kind,
        client_version: env!("CARGO_PKG_VERSION").to_string(),
    };
    let hello_bytes = encode_control_request(hello_ch, &hello)?.encode()?;
    writer.write_all(&hello_bytes).await?;

    let (boot_id, daemon_version) = loop {
        let frame = read_next_frame(reader, read_buf).await?;
        match frame.tag {
            FrameTag::ControlRpc if frame.channel_id == hello_ch || frame.channel_id == 0 => {
                let resp: ServerResponse = serde_json::from_slice(&frame.payload)
                    .map_err(nexus_protocol::ProtocolError::Serde)?;
                match resp {
                    ServerResponse::HelloAck {
                        protocol_version,
                        daemon_boot_id,
                        daemon_version,
                    } => {
                        if protocol_version != PROTOCOL_VERSION {
                            return Err(TransportError::ProtocolMismatch {
                                client: PROTOCOL_VERSION,
                                server: protocol_version,
                            });
                        }
                        break (daemon_boot_id, daemon_version);
                    }
                    ServerResponse::Error { code, message } => {
                        return Err(TransportError::ServerError { code, message });
                    }
                    other => {
                        return Err(TransportError::UnexpectedResponse(format!("{other:?}")));
                    }
                }
            }
            FrameTag::SemanticEvent if reattach_target.is_some() => {
                let ev: SemanticEvent = serde_json::from_slice(&frame.payload)
                    .map_err(nexus_protocol::ProtocolError::Serde)?;
                deferred_live.push(ev);
            }
            FrameTag::ControlRpc => {}
            _ => {
                dispatch_non_rpc_frame(frame, tracker, stream_tx).await?;
            }
        }
    };

    let mut catchup_count = 0usize;
    if let Some((session_id, cursor)) = reattach_target {
        let attach_ch = next_handshake_channel(next_channel);
        let attach_req = ClientRequest::AttachSession {
            session_id: session_id.clone(),
            cursor,
        };
        let attach_bytes = encode_control_request(attach_ch, &attach_req)?.encode()?;
        writer.write_all(&attach_bytes).await?;

        loop {
            let frame = read_next_frame(reader, read_buf).await?;
            match frame.tag {
                FrameTag::ControlRpc
                    if frame.channel_id == attach_ch || frame.channel_id == 0 =>
                {
                    let resp: ServerResponse = serde_json::from_slice(&frame.payload)
                        .map_err(nexus_protocol::ProtocolError::Serde)?;
                    match resp {
                        ServerResponse::Attached {
                            summary,
                            missed_events,
                        } => {
                            catchup_count = merge_attached_and_deferred(
                                &session_id,
                                &summary,
                                missed_events,
                                std::mem::take(&mut deferred_live),
                                tracker,
                                stream_tx,
                            )
                            .await;
                            break;
                        }
                        ServerResponse::Error { .. } => {
                            let mut guard = tracker.lock().await;
                            guard.attached_session = None;
                            break;
                        }
                        _ => break,
                    }
                }
                FrameTag::SemanticEvent => {
                    let ev: SemanticEvent = serde_json::from_slice(&frame.payload)
                        .map_err(nexus_protocol::ProtocolError::Serde)?;
                    deferred_live.push(ev);
                }
                FrameTag::ControlRpc => {}
                _ => {
                    dispatch_non_rpc_frame(frame, tracker, stream_tx).await?;
                }
            }
        }
    }

    Ok((boot_id, daemon_version, catchup_count))
}

async fn read_next_frame(
    reader: &mut tokio::net::unix::OwnedReadHalf,
    read_buf: &mut BytesMut,
) -> Result<WireFrame, TransportError> {
    loop {
        if let Some(frame) = WireFrame::try_decode(read_buf)? {
            return Ok(frame);
        }
        let n = reader.read_buf(read_buf).await?;
        if n == 0 {
            return Err(TransportError::Disconnected(
                "EOF during UDS frame read".to_string(),
            ));
        }
    }
}

fn has_inflight_attach(pending_rpcs: &PendingRpcMap, session_id: &SessionId) -> bool {
    pending_rpcs.values().any(|(req, _)| {
        matches!(req, ClientRequest::AttachSession { session_id: sid, .. } if sid == session_id)
    })
}

async fn drain_buffered_frames(
    read_buf: &mut BytesMut,
    pending_rpcs: &mut PendingRpcMap,
    deferred_attach_events: &mut Vec<SemanticEvent>,
    tracker: &Arc<Mutex<CursorTracker>>,
    stream_tx: &broadcast::Sender<ClientStreamItem>,
) -> Result<(), TransportError> {
    while let Some(frame) = WireFrame::try_decode(read_buf)? {
        match frame.tag {
            FrameTag::ControlRpc => {
                let resp: ServerResponse = serde_json::from_slice(&frame.payload)
                    .map_err(nexus_protocol::ProtocolError::Serde)?;
                if let Some((orig_req, reply)) = pending_rpcs.remove(&frame.channel_id) {
                    update_tracker_on_rpc_success(
                        &orig_req,
                        &resp,
                        deferred_attach_events,
                        tracker,
                        stream_tx,
                    )
                    .await;
                    let _ = reply.send(Ok(resp));
                }
            }
            FrameTag::SemanticEvent => {
                let ev: SemanticEvent = serde_json::from_slice(&frame.payload)
                    .map_err(nexus_protocol::ProtocolError::Serde)?;
                if has_inflight_attach(pending_rpcs, &ev.session_id) {
                    deferred_attach_events.push(ev);
                } else {
                    emit_deduped_semantic(ev, tracker, stream_tx).await;
                }
            }
            _ => {
                dispatch_non_rpc_frame(frame, tracker, stream_tx).await?;
            }
        }
    }
    Ok(())
}

async fn merge_attached_and_deferred(
    session_id: &SessionId,
    summary: &nexus_types::SessionSummary,
    missed_events: Vec<SemanticEvent>,
    mut deferred_live: Vec<SemanticEvent>,
    tracker: &Arc<Mutex<CursorTracker>>,
    stream_tx: &broadcast::Sender<ClientStreamItem>,
) -> usize {
    let mut guard = tracker.lock().await;
    let prev_ledger = guard
        .delivered_ledger_seq
        .get(session_id)
        .copied()
        .unwrap_or(0);
    let prev_stream = guard
        .delivered_stream_seq
        .get(session_id)
        .copied()
        .unwrap_or(0)
        .max(summary.last_stream_seq);

    guard.attached_session = Some(session_id.clone());
    let mut max_ledger = prev_ledger;
    let mut catchup_count = 0usize;

    for ev in missed_events {
        if ev.ledger_seq > max_ledger {
            max_ledger = ev.ledger_seq;
            catchup_count += 1;
            let _ = stream_tx.send(ClientStreamItem::Semantic(ev));
        }
    }

    deferred_live.sort_by_key(|e| e.ledger_seq);
    for ev in deferred_live {
        if &ev.session_id == session_id {
            if ev.ledger_seq > max_ledger {
                max_ledger = ev.ledger_seq;
                let _ = stream_tx.send(ClientStreamItem::Semantic(ev));
            }
        } else {
            let entry = guard
                .delivered_ledger_seq
                .entry(ev.session_id.clone())
                .or_insert(0);
            if ev.ledger_seq > *entry {
                *entry = ev.ledger_seq;
                let _ = stream_tx.send(ClientStreamItem::Semantic(ev));
            }
        }
    }

    max_ledger = max_ledger.max(summary.last_ledger_seq);
    guard.delivered_ledger_seq.insert(session_id.clone(), max_ledger);
    guard.delivered_stream_seq.insert(session_id.clone(), prev_stream);
    guard.cursor = AttachCursor {
        last_ledger_seq: max_ledger,
        last_stream_seq: prev_stream,
    };
    catchup_count
}

async fn update_tracker_on_rpc_success(
    orig_req: &ClientRequest,
    resp: &ServerResponse,
    deferred_attach_events: &mut Vec<SemanticEvent>,
    tracker: &Arc<Mutex<CursorTracker>>,
    stream_tx: &broadcast::Sender<ClientStreamItem>,
) {
    if let (
        ClientRequest::AttachSession { session_id, .. },
        ServerResponse::Attached {
            summary,
            missed_events,
        },
    ) = (orig_req, resp)
    {
        let mut matching_deferred = Vec::new();
        let mut remaining = Vec::new();
        for ev in deferred_attach_events.drain(..) {
            if &ev.session_id == session_id {
                matching_deferred.push(ev);
            } else {
                remaining.push(ev);
            }
        }
        *deferred_attach_events = remaining;
        let _ = merge_attached_and_deferred(
            session_id,
            summary,
            missed_events.clone(),
            matching_deferred,
            tracker,
            stream_tx,
        )
        .await;
    }
}

async fn emit_deduped_semantic(
    ev: SemanticEvent,
    tracker: &Arc<Mutex<CursorTracker>>,
    stream_tx: &broadcast::Sender<ClientStreamItem>,
) {
    // Ephemeral transport advisories (`StreamLagged`) are emitted by `nexusd` with
    // `ledger_seq == 0` and must always pass through without advancing the dedup cursor.
    if matches!(ev.payload, SemanticEventPayload::StreamLagged { .. }) {
        let _ = stream_tx.send(ClientStreamItem::Semantic(ev));
        return;
    }
    let should_emit = {
        let mut guard = tracker.lock().await;
        let entry = guard
            .delivered_ledger_seq
            .entry(ev.session_id.clone())
            .or_insert(0);
        if ev.ledger_seq <= *entry {
            false
        } else {
            *entry = ev.ledger_seq;
            if guard.attached_session.as_ref() == Some(&ev.session_id) {
                guard.cursor.last_ledger_seq = guard.cursor.last_ledger_seq.max(ev.ledger_seq);
            }
            true
        }
    };
    if should_emit {
        let _ = stream_tx.send(ClientStreamItem::Semantic(ev));
    }
}

async fn dispatch_non_rpc_frame(
    frame: WireFrame,
    tracker: &Arc<Mutex<CursorTracker>>,
    stream_tx: &broadcast::Sender<ClientStreamItem>,
) -> Result<(), TransportError> {
    match frame.tag {
        FrameTag::SemanticEvent => {
            let ev: SemanticEvent = serde_json::from_slice(&frame.payload)
                .map_err(nexus_protocol::ProtocolError::Serde)?;
            emit_deduped_semantic(ev, tracker, stream_tx).await;
        }
        FrameTag::TokenDelta => {
            let (attached, fallback_seq) = {
                let guard = tracker.lock().await;
                let next_fb = guard
                    .attached_session
                    .as_ref()
                    .and_then(|sid| guard.delivered_stream_seq.get(sid).copied())
                    .unwrap_or(0)
                    + 1;
                (guard.attached_session.clone(), next_fb)
            };
            let ev = decode_token_delta_frame(&frame, attached.as_ref(), fallback_seq);
            let should_emit = {
                let mut guard = tracker.lock().await;
                if let Some(sid) = &ev.session_id {
                    let entry = guard.delivered_stream_seq.entry(sid.clone()).or_insert(0);
                    if ev.stream_seq <= *entry {
                        false
                    } else {
                        *entry = ev.stream_seq;
                        if guard.attached_session.as_ref() == Some(sid) {
                            guard.cursor.last_stream_seq =
                                guard.cursor.last_stream_seq.max(ev.stream_seq);
                        }
                        true
                    }
                } else {
                    true
                }
            };
            if should_emit {
                let _ = stream_tx.send(ClientStreamItem::TokenDelta(ev));
            }
        }
        FrameTag::PtyStream => {
            // PTY frames have no sequence field. Inventing one advances the
            // token cursor and suppresses the next genuine token on reconnect.
            let attached = tracker.lock().await.attached_session.clone();
            let ev = decode_pty_frame(&frame, attached.as_ref(), 0);
            let _ = stream_tx.send(ClientStreamItem::PtyOutput(ev));
        }
        FrameTag::ControlRpc => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_classes_preserve_short_controls_and_custom_budgets() {
        let short = Duration::from_millis(25);
        assert_eq!(request_timeout(&ClientRequest::ListSessions, short), short);
        let slow = ClientRequest::CompactSession {
            command_id: nexus_types::CommandId::new(), session_id: SessionId("s".into()),
            focus_instructions: None,
        };
        assert!(request_timeout(&slow, short) >= Duration::from_secs(120));
        let longer = Duration::from_secs(400);
        assert_eq!(request_timeout(&slow, longer), longer);
    }

    #[test]
    fn channel_allocator_wraps_past_zero_without_duplicating_one() {
        let counter = AtomicU32::new(u32::MAX);
        let mut pending: PendingRpcMap = BTreeMap::new();
        let a = next_free_channel(&counter, &pending);
        let b = next_free_channel(&counter, &pending);
        let c = next_free_channel(&counter, &pending);
        assert_eq!(a, u32::MAX);
        assert_eq!(b, 1);
        assert_eq!(c, 2);

        // Also skips any channel ID still in `pending`
        let counter2 = AtomicU32::new(1);
        let (tx, _rx) = oneshot::channel();
        pending.insert(1, (ClientRequest::ListSessions, tx));
        assert_eq!(next_free_channel(&counter2, &pending), 2);
    }
}

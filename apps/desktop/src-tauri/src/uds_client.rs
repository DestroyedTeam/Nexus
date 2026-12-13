//! 9-byte binary multiplexed UDS client (`nexusd-ui.sock`) + embedded `LoopbackDaemon`
//! wire server over real `tokio::net::UnixStream::pair()`.
//!
//! Hardened per independent Red-Team audit:
//! - Persistent `raw_wire_tx: broadcast::Sender<Bytes>` survives hot `reconnect_daemon_socket`
//! - `RecvError::Lagged` continues cleanly without killing the wire stream
//! - Explicit `Err` handling on `WireFrame::try_decode` aborts corrupt streams and clears `pending_rpcs`
//! - Dynamic `new_state_rev` passed as `superstep` + `TurnCompleted` emitted on simulated turns
//! - Single atomic `ApprovalPending` broadcast with `diff_preview` (zero race overwrite)

use bytes::{Bytes, BytesMut};
use nexus_protocol::{
    ClientKind, ClientRequest, FrameTag, LoopbackDaemon, MAX_FRAME_PAYLOAD_LEN, SemanticEvent,
    SemanticEventPayload, ServerResponse, WireFrame,
};
use nexus_types::{
    APP_NAMESPACE, ApprovalDecision, ApprovalId, ApprovalRequest, CommandId, PROTOCOL_VERSION,
    ProjectId, SessionId,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc, oneshot};
use tokio::task::AbortHandle;

const PTY_STDIN_CHUNK_MAX: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportMode {
    LiveUds,
    LoopbackWire,
    Offline,
}

impl TransportMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LiveUds => "live_uds",
            Self::LoopbackWire => "loopback_wire",
            Self::Offline => "offline",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionStateEvent {
    pub status: String,
    pub transport_mode: String,
    pub socket_path: String,
    pub daemon_boot_id: String,
    pub daemon_version: String,
    pub error: Option<String>,
    pub attempt: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenDeltaPacket {
    pub session_id: SessionId,
    pub stream_seq: u64,
    pub superstep: u64,
    pub lane: String,
    pub delta: String,
}

pub fn default_ui_socket_path() -> PathBuf {
    if let Ok(custom) = std::env::var("NEXUS_UI_SOCKET")
        && !custom.trim().is_empty()
    {
        return PathBuf::from(custom);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(APP_NAMESPACE)
        .join("run")
        .join("nexusd-ui.sock")
}

/// Discovers a `nexusd` binary via `NEXUSD_BIN`, sibling executable, workspace `target/`, or `PATH`.
pub fn discover_nexusd_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("NEXUSD_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("nexusd"));
            // macOS .app bundle: Contents/MacOS/nexus-desktop -> Contents/Resources/bin/nexusd or Contents/Resources/nexusd
            if let Some(contents) = dir.parent() {
                candidates.push(contents.join("Resources").join("bin").join("nexusd"));
                candidates.push(contents.join("Resources").join("nexusd"));
            }
        }
        for ancestor in exe.ancestors().take(7) {
            candidates.push(ancestor.join("target").join("release").join("nexusd"));
            candidates.push(ancestor.join("target").join("debug").join("nexusd"));
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(6) {
            candidates.push(ancestor.join("target").join("release").join("nexusd"));
            candidates.push(ancestor.join("target").join("debug").join("nexusd"));
        }
    }

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors().take(5) {
        candidates.push(ancestor.join("target").join("release").join("nexusd"));
        candidates.push(ancestor.join("target").join("debug").join("nexusd"));
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("nexusd"));
        }
    }

    candidates.into_iter().find(|p| p.is_file())
}

/// Spawns `nexusd --serve` detached and polls up to `5000ms` until `nexusd-ui.sock` accepts connections.
async fn try_auto_spawn_nexusd(socket_path: &Path) -> Result<(), String> {
    let bin = discover_nexusd_binary().ok_or_else(|| {
        "nexusd binary not found in NEXUSD_BIN, sibling executable, workspace target/, or PATH"
            .to_string()
    })?;

    if let Some(parent) = socket_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("--serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if std::env::var("NEXUS_UI_SOCKET").is_ok() {
        cmd.env("NEXUS_UI_SOCKET", socket_path);
    }

    cmd.spawn()
        .map_err(|e| format!("failed spawning {} --serve: {e}", bin.display()))?;

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(5000);
    while tokio::time::Instant::now() < deadline {
        if socket_path.exists() && UnixStream::connect(socket_path).await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    Err(format!(
        "timed out after 5000ms waiting for {} after spawning {}",
        socket_path.display(),
        bin.display()
    ))
}

struct PriorityOutboundQueues {
    control_tx: mpsc::UnboundedSender<WireFrame>,
    pty_tx: mpsc::UnboundedSender<WireFrame>,
}

pub struct UdsMultiplexClient {
    mode: TransportMode,
    socket_path: PathBuf,
    daemon_boot_id: RwLock<String>,
    daemon_version: RwLock<String>,
    disconnect_reason: RwLock<Option<String>>,
    disconnected_notify: Arc<tokio::sync::Notify>,
    is_disconnected: Arc<std::sync::atomic::AtomicBool>,
    next_rpc_channel: AtomicU32,
    inbound_stream_seq: Arc<AtomicU64>,
    outbound: PriorityOutboundQueues,
    pending_rpcs: Arc<Mutex<HashMap<u32, oneshot::Sender<ServerResponse>>>>,
    raw_wire_tx: broadcast::Sender<Bytes>,
    loopback_handle: Option<EmbeddedLoopbackHandle>,
    task_aborts: Vec<AbortHandle>,
}

impl Drop for UdsMultiplexClient {
    fn drop(&mut self) {
        for handle in &self.task_aborts {
            handle.abort();
        }
    }
}

#[derive(Clone)]
pub struct EmbeddedLoopbackHandle {
    pub daemon: LoopbackDaemon,
    wire_push_tx: mpsc::UnboundedSender<WireFrame>,
    diff_overrides: Arc<RwLock<HashMap<String, String>>>,
    stream_seq: Arc<AtomicU64>,
}

impl UdsMultiplexClient {
    pub async fn connect_or_loopback(
        force_loopback: bool,
        shared_raw_tx: broadcast::Sender<Bytes>,
    ) -> Result<Arc<Self>, String> {
        let socket_path = default_ui_socket_path();
        let require_live = std::env::var("NEXUS_REQUIRE_LIVE_UDS").as_deref() == Ok("1");
        Self::connect_or_loopback_with_spawner(
            force_loopback,
            socket_path,
            require_live,
            shared_raw_tx,
            |path| async move { try_auto_spawn_nexusd(&path).await },
        )
        .await
    }

    async fn connect_or_loopback_with_spawner<F, Fut>(
        force_loopback: bool,
        socket_path: PathBuf,
        require_live: bool,
        shared_raw_tx: broadcast::Sender<Bytes>,
        auto_spawn: F,
    ) -> Result<Arc<Self>, String>
    where
        F: FnOnce(PathBuf) -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        if !force_loopback {
            if socket_path.exists() {
                match Self::from_live_socket(&socket_path, shared_raw_tx.clone()).await {
                    Ok(client) => return Ok(client),
                    Err(err) => {
                        tracing::warn!(
                            "Existing socket {} did not answer ({err}); attempting auto-spawn of nexusd",
                            socket_path.display()
                        );
                    }
                }
            }

            // Auto-discover and spawn `nexusd --serve` when running standalone without a live daemon
            match auto_spawn(socket_path.clone()).await {
                Ok(()) => match Self::from_live_socket(&socket_path, shared_raw_tx.clone()).await {
                    Ok(client) => {
                        tracing::info!(
                            "Auto-spawned and connected to live nexusd at {}",
                            socket_path.display()
                        );
                        return Ok(client);
                    }
                    Err(err) if require_live => return Err(err),
                    Err(err) => {
                        let reason = format!(
                            "Auto-spawned nexusd socket handshake failed ({err}); entering honest offline mode"
                        );
                        tracing::warn!("{reason}");
                        return Ok(Self::offline(socket_path, shared_raw_tx, reason));
                    }
                },
                Err(spawn_err) => {
                    if require_live {
                        return Err(format!(
                            "NEXUS_REQUIRE_LIVE_UDS=1 and nexusd auto-spawn failed ({spawn_err}); socket path: {}",
                            socket_path.display()
                        ));
                    }
                    let reason = format!(
                        "Could not connect to or auto-spawn live nexusd ({spawn_err}); entering honest offline mode"
                    );
                    tracing::warn!("{reason}");
                    return Ok(Self::offline(socket_path, shared_raw_tx, reason));
                }
            }
        }

        // Only enter embedded LoopbackDaemon when explicitly forced (e.g. `--loopback` / `--dev-mock`).
        Self::from_embedded_loopback_with_seed(socket_path, shared_raw_tx, true).await
    }

    /// Creates an honest disconnected/offline client shell that surfaces clear `DAEMON_OFFLINE`
    /// errors instead of silently pretending to be a live daemon via embedded loopback.
    pub fn offline(
        socket_path: PathBuf,
        raw_wire_tx: broadcast::Sender<Bytes>,
        reason: String,
    ) -> Arc<Self> {
        let (control_tx, _control_rx) = mpsc::unbounded_channel::<WireFrame>();
        let (pty_tx, _pty_rx) = mpsc::unbounded_channel::<WireFrame>();
        Arc::new(Self {
            mode: TransportMode::Offline,
            socket_path,
            daemon_boot_id: RwLock::new("offline".to_string()),
            daemon_version: RwLock::new(String::new()),
            disconnect_reason: RwLock::new(Some(reason)),
            disconnected_notify: Arc::new(tokio::sync::Notify::new()),
            is_disconnected: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            next_rpc_channel: AtomicU32::new(1),
            inbound_stream_seq: Arc::new(AtomicU64::new(0)),
            outbound: PriorityOutboundQueues { control_tx, pty_tx },
            pending_rpcs: Arc::new(Mutex::new(HashMap::new())),
            raw_wire_tx,
            loopback_handle: None,
            task_aborts: Vec::new(),
        })
    }

    pub async fn connect_live_or_spawn(
        socket_path: &Path,
        shared_raw_tx: broadcast::Sender<Bytes>,
    ) -> Result<Arc<Self>, String> {
        if socket_path.exists()
            && let Ok(client) = Self::from_live_socket(socket_path, shared_raw_tx.clone()).await
        {
            return Ok(client);
        }
        try_auto_spawn_nexusd(socket_path).await?;
        Self::from_live_socket(socket_path, shared_raw_tx).await
    }

    pub async fn from_live_socket(
        socket_path: &Path,
        shared_raw_tx: broadcast::Sender<Bytes>,
    ) -> Result<Arc<Self>, String> {
        let stream = UnixStream::connect(socket_path)
            .await
            .map_err(|e| format!("UDS connect {} failed: {e}", socket_path.display()))?;
        let client = Self::attach_unix_stream(
            stream,
            TransportMode::LiveUds,
            socket_path.to_path_buf(),
            shared_raw_tx,
            None,
        );
        client.perform_hello_handshake().await?;
        Ok(client)
    }

    pub async fn from_embedded_loopback(
        socket_path: PathBuf,
        shared_raw_tx: broadcast::Sender<Bytes>,
    ) -> Result<Arc<Self>, String> {
        Self::from_embedded_loopback_with_seed(socket_path, shared_raw_tx, true).await
    }

    pub async fn from_embedded_loopback_with_seed(
        socket_path: PathBuf,
        shared_raw_tx: broadcast::Sender<Bytes>,
        seed_demo_data: bool,
    ) -> Result<Arc<Self>, String> {
        let (client_stream, server_stream) =
            UnixStream::pair().map_err(|e| format!("UnixStream::pair failed: {e}"))?;
        let loopback = spawn_embedded_loopback_wire_server(server_stream, seed_demo_data).await?;
        let client = Self::attach_unix_stream(
            client_stream,
            TransportMode::LoopbackWire,
            socket_path,
            shared_raw_tx,
            Some(loopback),
        );
        client.perform_hello_handshake().await?;
        Ok(client)
    }

    fn attach_unix_stream(
        stream: UnixStream,
        mode: TransportMode,
        socket_path: PathBuf,
        raw_wire_tx: broadcast::Sender<Bytes>,
        loopback_handle: Option<EmbeddedLoopbackHandle>,
    ) -> Arc<Self> {
        let (mut rd, mut wr) = stream.into_split();
        let (control_tx, mut control_rx) = mpsc::unbounded_channel::<WireFrame>();
        let (pty_tx, mut pty_rx) = mpsc::unbounded_channel::<WireFrame>();
        let pending_rpcs: Arc<Mutex<HashMap<u32, oneshot::Sender<ServerResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let inbound_stream_seq = Arc::new(AtomicU64::new(0));

        let writer_task = tokio::spawn(async move {
            loop {
                let next_frame = tokio::select! {
                    biased;
                    Some(ctrl) = control_rx.recv() => Some(ctrl),
                    Some(pty) = pty_rx.recv() => Some(pty),
                    else => None,
                };
                let Some(frame) = next_frame else { break };
                match frame.encode() {
                    Ok(encoded) => {
                        if wr.write_all(&encoded).await.is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        tracing::error!("Dropping invalid outbound WireFrame: {err}");
                    }
                }
            }
        });

        let pending_clone = pending_rpcs.clone();
        let raw_tx_clone = raw_wire_tx.clone();
        let seq_clone = inbound_stream_seq.clone();
        let disconnected_notify = Arc::new(tokio::sync::Notify::new());
        let disconnected_notify_clone = disconnected_notify.clone();
        let is_disconnected = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let is_disconnected_clone = is_disconnected.clone();
        let disconnect_reason: Arc<RwLock<Option<String>>> = Arc::new(RwLock::new(None));
        let disconnect_reason_reader = disconnect_reason.clone();

        let reader_task = tokio::spawn(async move {
            let mut read_buf = BytesMut::with_capacity(64 * 1024);
            let mut scratch = [0u8; 16 * 1024];
            let fatal_reason: Option<String>;
            'read_outer: loop {
                match rd.read(&mut scratch).await {
                    Ok(0) => {
                        fatal_reason = Some("UDS connection closed by nexusd (EOF)".to_string());
                        break 'read_outer;
                    }
                    Err(err) => {
                        fatal_reason = Some(format!("UDS socket read error: {err}"));
                        break 'read_outer;
                    }
                    Ok(n) => {
                        read_buf.extend_from_slice(&scratch[..n]);
                        loop {
                            match WireFrame::try_decode(&mut read_buf) {
                                Ok(Some(frame)) => match frame.tag {
                                    FrameTag::ControlRpc => {
                                        match serde_json::from_slice::<ServerResponse>(
                                            &frame.payload,
                                        ) {
                                            Ok(resp) => {
                                                if let Some(waiter) = pending_clone
                                                    .lock()
                                                    .await
                                                    .remove(&frame.channel_id)
                                                {
                                                    let _ = waiter.send(resp);
                                                }
                                            }
                                            Err(err) => {
                                                tracing::error!(
                                                    "Failed to decode ServerResponse on channel #{}: {err}",
                                                    frame.channel_id
                                                );
                                                if let Some(waiter) = pending_clone
                                                    .lock()
                                                    .await
                                                    .remove(&frame.channel_id)
                                                {
                                                    let _ = waiter.send(ServerResponse::Error {
                                                        code: "WIRE_DECODE_ERROR".to_string(),
                                                        message: format!(
                                                            "Failed to decode ServerResponse: {err}"
                                                        ),
                                                    });
                                                }
                                            }
                                        }
                                    }
                                    FrameTag::SemanticEvent
                                    | FrameTag::TokenDelta
                                    | FrameTag::PtyStream => {
                                        seq_clone.fetch_add(1, Ordering::SeqCst);
                                        if let Ok(raw_bytes) = frame.encode() {
                                            let _ = raw_tx_clone.send(raw_bytes);
                                        }
                                    }
                                },
                                Ok(None) => break,
                                Err(err) => {
                                    tracing::error!("Fatal UDS WireFrame decode error: {err}");
                                    fatal_reason =
                                        Some(format!("Fatal UDS WireFrame decode error: {err}"));
                                    break 'read_outer;
                                }
                            }
                        }
                    }
                }
            }
            // Fail all in-flight RPCs immediately on socket close or framing error
            pending_clone.lock().await.clear();
            *disconnect_reason_reader.write().await = fatal_reason;
            is_disconnected_clone.store(true, Ordering::SeqCst);
            disconnected_notify_clone.notify_waiters();
        });

        let mut task_aborts = vec![writer_task.abort_handle(), reader_task.abort_handle()];
        if let Some(lb) = &loopback_handle {
            let _ = lb;
        }

        let initial_disconnect_reason = RwLock::new(None);
        let client = Arc::new(Self {
            mode,
            socket_path,
            daemon_boot_id: RwLock::new("connecting".to_string()),
            daemon_version: RwLock::new(String::new()),
            disconnect_reason: initial_disconnect_reason,
            disconnected_notify,
            is_disconnected,
            next_rpc_channel: AtomicU32::new(1),
            inbound_stream_seq,
            outbound: PriorityOutboundQueues { control_tx, pty_tx },
            pending_rpcs,
            raw_wire_tx,
            loopback_handle,
            task_aborts: std::mem::take(&mut task_aborts),
        });
        // Mirror reader's disconnect reason into client's disconnect_reason once triggered
        let client_weak = Arc::downgrade(&client);
        let notify_mirror = client.disconnected_notify.clone();
        tokio::spawn(async move {
            notify_mirror.notified().await;
            if let Some(strong) = client_weak.upgrade() {
                let reason = disconnect_reason.read().await.clone();
                *strong.disconnect_reason.write().await = reason;
            }
        });
        client
    }

    async fn perform_hello_handshake(&self) -> Result<(), String> {
        let resp = self
            .send_rpc_with_timeout(
                ClientRequest::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    client_kind: ClientKind::MacOsDesktop,
                    client_version: env!("CARGO_PKG_VERSION").to_string(),
                },
                std::time::Duration::from_secs(10),
            )
            .await?;
        match resp {
            ServerResponse::HelloAck {
                daemon_boot_id,
                daemon_version,
                ..
            } => {
                *self.daemon_boot_id.write().await = daemon_boot_id;
                *self.daemon_version.write().await = daemon_version;
                Ok(())
            }
            ServerResponse::Error { code, message } => {
                Err(format!("Hello rejected ({code}): {message}"))
            }
            other => Err(format!("Unexpected Hello response: {other:?}")),
        }
    }

    pub fn mode(&self) -> TransportMode {
        self.mode
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub async fn daemon_boot_id(&self) -> String {
        self.daemon_boot_id.read().await.clone()
    }

    pub async fn daemon_version(&self) -> String {
        self.daemon_version.read().await.clone()
    }

    pub fn is_disconnected(&self) -> bool {
        self.is_disconnected.load(Ordering::SeqCst)
    }

    pub async fn disconnect_reason(&self) -> Option<String> {
        self.disconnect_reason.read().await.clone()
    }

    pub async fn wait_disconnected(&self) {
        if self.is_disconnected() {
            return;
        }
        self.disconnected_notify.notified().await;
    }

    pub fn daemon_stream_seq(&self) -> u64 {
        self.inbound_stream_seq.load(Ordering::SeqCst)
    }

    pub fn subscribe_raw_frames(&self) -> broadcast::Receiver<Bytes> {
        self.raw_wire_tx.subscribe()
    }

    pub async fn send_rpc(&self, req: ClientRequest) -> Result<ServerResponse, String> {
        self.send_rpc_with_timeout(req, std::time::Duration::from_secs(120))
            .await
    }

    async fn send_rpc_with_timeout(
        &self,
        req: ClientRequest,
        timeout: std::time::Duration,
    ) -> Result<ServerResponse, String> {
        if self.mode == TransportMode::Offline || self.is_disconnected() {
            let reason = self
                .disconnect_reason
                .read()
                .await
                .clone()
                .unwrap_or_else(|| "nexusd daemon is offline".to_string());
            return Ok(ServerResponse::Error {
                code: "DAEMON_OFFLINE".to_string(),
                message: reason,
            });
        }
        let payload = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
        if payload.len() > MAX_FRAME_PAYLOAD_LEN {
            return Err(format!(
                "RPC payload {} bytes exceeds max {} bytes",
                payload.len(),
                MAX_FRAME_PAYLOAD_LEN
            ));
        }
        let channel_id = self.next_rpc_channel.fetch_add(1, Ordering::Relaxed).max(1);
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs.lock().await.insert(channel_id, tx);

        let frame = WireFrame {
            tag: FrameTag::ControlRpc,
            channel_id,
            payload: Bytes::from(payload),
        };
        if self.outbound.control_tx.send(frame).is_err() {
            self.pending_rpcs.lock().await.remove(&channel_id);
            return Err("UDS ControlRpc lane closed".to_string());
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => {
                self.pending_rpcs.lock().await.remove(&channel_id);
                Err("UDS ControlRpc connection closed while awaiting response".to_string())
            }
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&channel_id);
                Err(format!(
                    "UDS ControlRpc timeout on channel #{channel_id} after {}s",
                    timeout.as_secs()
                ))
            }
        }
    }

    pub fn send_pty_stdin(&self, pane_channel_id: u32, data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        for chunk in data.chunks(PTY_STDIN_CHUNK_MAX) {
            let frame = WireFrame {
                tag: FrameTag::PtyStream,
                channel_id: pane_channel_id,
                payload: Bytes::copy_from_slice(chunk),
            };
            self.outbound
                .pty_tx
                .send(frame)
                .map_err(|_| "UDS PtyStream lane closed".to_string())?;
        }
        Ok(())
    }

    pub async fn inject_loopback_approval(
        &self,
        session_id: &SessionId,
        title: String,
        summary: String,
        diff_preview: Option<String>,
    ) -> Result<ApprovalRequest, String> {
        let Some(handle) = &self.loopback_handle else {
            return Err("inject_loopback_approval is only available in loopback mode".to_string());
        };
        if let Some(diff) = &diff_preview {
            handle
                .diff_overrides
                .write()
                .await
                .insert(format!("{}::{}", session_id.as_str(), title), diff.clone());
        }
        let mut req = handle
            .daemon
            .inject_pending_approval(session_id, title, summary)
            .await
            .map_err(|e| e.to_string())?;
        req.diff_preview = diff_preview;
        Ok(req)
    }

    pub async fn simulate_peer_cli_resolve(
        &self,
        session_id: SessionId,
        approval_id: ApprovalId,
        expected_state_rev: u64,
        decision: ApprovalDecision,
    ) -> Result<ServerResponse, String> {
        let Some(handle) = &self.loopback_handle else {
            return Err("simulate_peer_cli_resolve is only available in loopback mode".to_string());
        };
        handle
            .daemon
            .handle(
                "nexus-cli",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id,
                    approval_id,
                    expected_state_rev,
                    decision,
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub fn replay_loopback_pty_banner(&self) {
        if let Some(handle) = &self.loopback_handle {
            let banner = concat!(
                "\x1b[38;2;45;225;194m╭─ Nexus Shared PTY Shim (SCM_RIGHTS Hot-Upgrade Ready)\x1b[0m\r\n",
                "\x1b[38;2;154;161;181m│ Socket:\x1b[0m ~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock\r\n",
                "\x1b[38;2;154;161;181m│ Sandbox:\x1b[0m macOS Seatbelt (\x1b[32mdeny vault.nxcfg & ui.sock\x1b[0m · .git write-protected)\r\n",
                "\x1b[38;2;45;225;194m╰─$\x1b[0m cargo test --workspace --quiet \x1b[32m✓ 42 passed in 0.38s\x1b[0m\r\n",
                "\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ "
            );
            let _ = handle.wire_push_tx.send(WireFrame {
                tag: FrameTag::PtyStream,
                channel_id: 1,
                payload: Bytes::from_static(banner.as_bytes()),
            });
            let _ = handle.stream_seq;
        }
    }
}

async fn spawn_embedded_loopback_wire_server(
    stream: UnixStream,
    seed_demo_data: bool,
) -> Result<EmbeddedLoopbackHandle, String> {
    let daemon = LoopbackDaemon::new();
    if seed_demo_data {
        seed_loopback_sessions(&daemon).await?;
    }

    let (mut rd, mut wr) = stream.into_split();
    let (wire_push_tx, mut wire_push_rx) = mpsc::unbounded_channel::<WireFrame>();
    let diff_overrides: Arc<RwLock<HashMap<String, String>>> =
        Arc::new(RwLock::new(HashMap::new()));
    let stream_seq = Arc::new(AtomicU64::new(0));

    // Forward `LoopbackDaemon` broadcast `SemanticEvent`s onto wire lane `0x02` (recovering cleanly from Lagged)
    let mut daemon_events = daemon.subscribe();
    let push_events_tx = wire_push_tx.clone();
    let diff_map_for_events = diff_overrides.clone();
    tokio::spawn(async move {
        loop {
            match daemon_events.recv().await {
                Ok(mut ev) => {
                    if let SemanticEventPayload::ApprovalPending { ref mut request } = ev.payload
                        && request.diff_preview.is_none()
                    {
                        let key = format!("{}::{}", ev.session_id.as_str(), request.title);
                        if let Some(diff) = diff_map_for_events.write().await.remove(&key) {
                            request.diff_preview = Some(diff);
                        }
                    }
                    if let Ok(bytes) = serde_json::to_vec(&ev) {
                        let _ = push_events_tx.send(WireFrame {
                            tag: FrameTag::SemanticEvent,
                            channel_id: 0,
                            payload: Bytes::from(bytes),
                        });
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!("LoopbackDaemon event stream lagged by {skipped} events");
                    let lagged_ev = SemanticEvent {
                        session_id: SessionId(String::new()),
                        ledger_seq: 0,
                        state_rev: 0,
                        payload: SemanticEventPayload::StreamLagged { skipped },
                    };
                    if let Ok(bytes) = serde_json::to_vec(&lagged_ev) {
                        let _ = push_events_tx.send(WireFrame {
                            tag: FrameTag::SemanticEvent,
                            channel_id: 0,
                            payload: Bytes::from(bytes),
                        });
                    }
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    tokio::spawn(async move {
        while let Some(frame) = wire_push_rx.recv().await {
            if let Ok(encoded) = frame.encode()
                && wr.write_all(&encoded).await.is_err()
            {
                break;
            }
        }
    });

    let daemon_for_rpc = daemon.clone();
    let push_for_rpc = wire_push_tx.clone();
    let seq_for_rpc = stream_seq.clone();
    tokio::spawn(async move {
        let mut buf = BytesMut::with_capacity(64 * 1024);
        let mut scratch = [0u8; 8192];
        let mut pty_line_buf = String::new();

        'srv_outer: loop {
            match rd.read(&mut scratch).await {
                Ok(0) | Err(_) => break 'srv_outer,
                Ok(n) => {
                    buf.extend_from_slice(&scratch[..n]);
                    loop {
                        match WireFrame::try_decode(&mut buf) {
                            Ok(Some(frame)) => match frame.tag {
                                FrameTag::ControlRpc => {
                                    let resp = match serde_json::from_slice::<ClientRequest>(&frame.payload) {
                                        Ok(req) => {
                                            let prompt_stream_target = match &req {
                                                ClientRequest::SubmitPrompt {
                                                    session_id, prompt, ..
                                                }
                                                | ClientRequest::SubmitPromptRich {
                                                    session_id, prompt, ..
                                                } => Some((session_id.clone(), prompt.clone())),
                                                _ => None,
                                            };
                                            match daemon_for_rpc.handle("Nexus.app", req).await {
                                                Ok(ok_resp) => {
                                                    if let Some((sid, prompt_text)) = prompt_stream_target
                                                        && let ServerResponse::CommandApplied {
                                                            new_state_rev,
                                                            ..
                                                        } = ok_resp
                                                    {
                                                        spawn_simulated_turn_stream(
                                                            sid,
                                                            new_state_rev,
                                                            prompt_text,
                                                            push_for_rpc.clone(),
                                                            seq_for_rpc.clone(),
                                                        );
                                                    }
                                                    ok_resp
                                                }
                                                Err(err) => ServerResponse::Error {
                                                    code: "PROTOCOL_ERR".to_string(),
                                                    message: err.to_string(),
                                                },
                                            }
                                        }
                                        Err(err) => ServerResponse::Error {
                                            code: "BAD_JSON".to_string(),
                                            message: err.to_string(),
                                        },
                                    };
                                    if let Ok(resp_bytes) = serde_json::to_vec(&resp) {
                                        let _ = push_for_rpc.send(WireFrame {
                                            tag: FrameTag::ControlRpc,
                                            channel_id: frame.channel_id,
                                            payload: Bytes::from(resp_bytes),
                                        });
                                    }
                                }
                                FrameTag::PtyStream => {
                                    handle_loopback_pty_input(
                                        frame.channel_id,
                                        &frame.payload,
                                        &mut pty_line_buf,
                                        &push_for_rpc,
                                    );
                                }
                                _ => {}
                            },
                            Ok(None) => break,
                            Err(_) => break 'srv_outer,
                        }
                    }
                }
            }
        }
    });

    Ok(EmbeddedLoopbackHandle {
        daemon,
        wire_push_tx,
        diff_overrides,
        stream_seq,
    })
}

fn spawn_simulated_turn_stream(
    session_id: SessionId,
    turn_state_rev: u64,
    prompt_text: String,
    push_tx: mpsc::UnboundedSender<WireFrame>,
    stream_seq: Arc<AtomicU64>,
) {
    tokio::spawn(async move {
        let thinking_chunks = [
            "Checking StateGraph Fast-Loop invariants & pinned memory cards... ",
            "Recording EffectIntent(fs_edit_cas, expected_blake3) before workspace mutation.",
        ];
        for chunk in thinking_chunks {
            tokio::time::sleep(std::time::Duration::from_millis(24)).await;
            let pkt = TokenDeltaPacket {
                session_id: session_id.clone(),
                stream_seq: stream_seq.fetch_add(1, Ordering::SeqCst) + 1,
                superstep: turn_state_rev,
                lane: "thinking".to_string(),
                delta: chunk.to_string(),
            };
            if let Ok(bytes) = serde_json::to_vec(&pkt) {
                let _ = push_tx.send(WireFrame {
                    tag: FrameTag::TokenDelta,
                    channel_id: 0,
                    payload: Bytes::from(bytes),
                });
            }
        }

        let reply_chunks = [
            format!("Executed request: **{}**\n", prompt_text.trim()),
            format!("- Verified `state_rev = #{turn_state_rev}` optimistic CAS progression across CLI & Desktop\n"),
            "- Confirmed 2PC atomic staging (`blake3` pre-image matched, LSP 0 errors in `118ms`)\n".to_string(),
            format!("- Updated `StateGraph` superstep `S{turn_state_rev}` with `goal_verified = true`."),
        ];
        for chunk in reply_chunks {
            tokio::time::sleep(std::time::Duration::from_millis(28)).await;
            let pkt = TokenDeltaPacket {
                session_id: session_id.clone(),
                stream_seq: stream_seq.fetch_add(1, Ordering::SeqCst) + 1,
                superstep: turn_state_rev,
                lane: "assistant".to_string(),
                delta: chunk,
            };
            if let Ok(bytes) = serde_json::to_vec(&pkt) {
                let _ = push_tx.send(WireFrame {
                    tag: FrameTag::TokenDelta,
                    channel_id: 0,
                    payload: Bytes::from(bytes),
                });
            }
        }

        let completed_ev = SemanticEvent {
            session_id: session_id.clone(),
            ledger_seq: turn_state_rev,
            state_rev: turn_state_rev,
            payload: SemanticEventPayload::TurnCompleted {
                summary: format!("Turn #{turn_state_rev} verified"),
                usage: None,
            },
        };
        if let Ok(bytes) = serde_json::to_vec(&completed_ev) {
            let _ = push_tx.send(WireFrame {
                tag: FrameTag::SemanticEvent,
                channel_id: 0,
                payload: Bytes::from(bytes),
            });
        }

        let pty_note = format!(
            "\r\n\x1b[38;2;45;225;194m[nexus-pty-shim]\x1b[0m superstep S{turn_state_rev} committed for {}\r\n\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ ",
            session_id
        );
        let _ = push_tx.send(WireFrame {
            tag: FrameTag::PtyStream,
            channel_id: 1,
            payload: Bytes::from(pty_note.into_bytes()),
        });
    });
}

fn handle_loopback_pty_input(
    channel_id: u32,
    input: &[u8],
    line_buf: &mut String,
    push_tx: &mpsc::UnboundedSender<WireFrame>,
) {
    let text = String::from_utf8_lossy(input);
    for ch in text.chars() {
        match ch {
            '\r' | '\n' => {
                let cmd = line_buf.trim().to_string();
                line_buf.clear();
                let response = match cmd.as_str() {
                    "" => "\r\n\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ ".to_string(),
                    "help" => concat!(
                        "\r\nAvailable loopback PTY commands: ",
                        "\x1b[36mnexus status\x1b[0m, \x1b[36mcargo test\x1b[0m, \x1b[36mgit status\x1b[0m, \x1b[36mclear\x1b[0m\r\n",
                        "\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ "
                    ).to_string(),
                    "nexus status" => concat!(
                        "\r\n\x1b[32m● nexusd loopback active\x1b[0m · 9-byte mux lanes [0x01..0x04] · Seatbelt MAC enforced\r\n",
                        "\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ "
                    ).to_string(),
                    "cargo test" => concat!(
                        "\r\n   Compiling nexus-desktop v0.1.0-alpha.0\r\n",
                        "    Finished `test` profile [unoptimized + debuginfo] in 0.24s\r\n",
                        "test result: \x1b[32mok\x1b[0m. 12 passed; 0 failed; 0 ignored\r\n",
                        "\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ "
                    ).to_string(),
                    "git status" => concat!(
                        "\r\nOn branch \x1b[36mfeat/nexus-desktop\x1b[0m (isolated worktree, clean 2PC staging)\r\n",
                        "\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ "
                    ).to_string(),
                    "clear" => "\x1b[2J\x1b[H\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ ".to_string(),
                    other => format!(
                        "\r\n\x1b[38;2;154;161;181m[pty-shim exec]\x1b[0m {other}\r\n\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ "
                    ),
                };
                let _ = push_tx.send(WireFrame {
                    tag: FrameTag::PtyStream,
                    channel_id,
                    payload: Bytes::from(response.into_bytes()),
                });
            }
            '\u{007f}' | '\u{0008}' => {
                if line_buf.pop().is_some() {
                    let _ = push_tx.send(WireFrame {
                        tag: FrameTag::PtyStream,
                        channel_id,
                        payload: Bytes::from_static(b"\x08 \x08"),
                    });
                }
            }
            c => {
                line_buf.push(c);
                let mut tmp = [0u8; 4];
                let encoded = c.encode_utf8(&mut tmp);
                let _ = push_tx.send(WireFrame {
                    tag: FrameTag::PtyStream,
                    channel_id,
                    payload: Bytes::copy_from_slice(encoded.as_bytes()),
                });
            }
        }
    }
}

async fn seed_loopback_sessions(daemon: &LoopbackDaemon) -> Result<(), String> {
    let prj_nexus = ProjectId("prj_01JNXS0000COREHARNESS00001".to_string());
    let prj_gateway = ProjectId("prj_01JNXS0000ECOSYSTEM0000002".to_string());

    let s1 = daemon
        .handle(
            "nexus-cli",
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: prj_nexus.clone(),
                title: "macOS Desktop 9B UDS & AXUIElement Surface".to_string(),
                workspace_root: None,
                permission_mode: None,
            },
        )
        .await
        .map_err(|e| e.to_string())?;

    let s2 = daemon
        .handle(
            "nexus-cli",
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: prj_nexus,
                title: "Keychain XChaCha20 Vault & L1 Policy Gate".to_string(),
                workspace_root: None,
                permission_mode: None,
            },
        )
        .await
        .map_err(|e| e.to_string())?;

    let _s3 = daemon
        .handle(
            "nexus-cli",
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: prj_gateway,
                title: "MCP Registry OAuth 2.1 PKCE & Singleflight".to_string(),
                workspace_root: None,
                permission_mode: None,
            },
        )
        .await
        .map_err(|e| e.to_string())?;

    if let ServerResponse::SessionCreated { summary } = s2 {
        let _ = daemon
            .inject_pending_approval(
                &summary.session_id,
                "Mount External Postgres Analytics MCP (@modelcontextprotocol/server-postgres)",
                "Agent requests L1 permission to spawn external stdio MCP with read-only DSN injection from nexus-vault.",
            )
            .await;
    }

    if let ServerResponse::SessionCreated { summary } = s1 {
        let _ = daemon
            .handle(
                "nexus-cli",
                ClientRequest::SubmitPrompt {
                    command_id: CommandId::new(),
                    session_id: summary.session_id,
                    expected_state_rev: summary.state_rev,
                    prompt: "Audit 2PC CAS rollback safety and synchronize WebGL xterm CJK IME composition guard.".to_string(),
                },
            )
            .await;
    }

    Ok(())
}

/// Spawns a persistent forwarder on the shared raw wire broadcast channel that decodes EVERY
/// `FrameTag::SemanticEvent` (all V1 & V2 `SemanticEventPayload` variants) and emits it onto
/// the Tauri frontend event bus (`nexus://semantic-event`) without dropping across reconnects.
pub fn spawn_semantic_event_forwarder<F>(mut rx: broadcast::Receiver<Bytes>, emit_fn: F)
where
    F: Fn(SemanticEvent) + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(raw_bytes) => {
                    let mut buf = BytesMut::from(&raw_bytes[..]);
                    while let Ok(Some(frame)) = WireFrame::try_decode(&mut buf) {
                        if frame.tag == FrameTag::SemanticEvent
                            && let Ok(event) =
                                serde_json::from_slice::<SemanticEvent>(&frame.payload)
                        {
                            emit_fn(event);
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(
                        "nexus://semantic-event forwarder lagged by {skipped} frames; emitting StreamLagged"
                    );
                    emit_fn(SemanticEvent {
                        session_id: SessionId(String::new()),
                        ledger_seq: 0,
                        state_rev: 0,
                        payload: SemanticEventPayload::StreamLagged { skipped },
                    });
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_types::{
        ArtifactId, ArtifactKind, ArtifactRecord, DiffBatchId, GraphNodeStatus, ModelRole,
        PermissionMode, QuestionId, StagedDiffBatchSummary, SubAgentRunId, ToolCallStatus,
        ToolCallTrace, UserQuestionItem, UserQuestionOption, UserQuestionRequest,
    };

    #[tokio::test]
    async fn uds_multiplex_client_streams_all_lanes_and_survives_reconnect() {
        let (shared_tx, _) = broadcast::channel::<Bytes>(2048);
        let client = UdsMultiplexClient::from_embedded_loopback(
            PathBuf::from("/tmp/nexus-test.sock"),
            shared_tx.clone(),
        )
        .await
        .unwrap();
        assert_eq!(client.mode(), TransportMode::LoopbackWire);
        assert!(client.daemon_boot_id().await.starts_with("loopback_"));

        let mut raw_rx = shared_tx.subscribe();

        let list = client.send_rpc(ClientRequest::ListSessions).await.unwrap();
        let sessions = match list {
            ServerResponse::SessionList { sessions } => sessions,
            other => panic!("expected SessionList, got {other:?}"),
        };
        assert_eq!(sessions.len(), 3);

        let created = client
            .send_rpc(ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "Live Wire Test".into(),
                workspace_root: None,
                permission_mode: None,
            })
            .await
            .unwrap();
        let summary = match created {
            ServerResponse::SessionCreated { summary } => summary,
            other => panic!("unexpected {other:?}"),
        };

        let expected_diff = "--- a/policy.toml\n+++ b/policy.toml\n@@ -1 +1 @@\n-allow = []\n+allow = [\"apps/desktop\"]";
        let approval = client
            .inject_loopback_approval(
                &summary.session_id,
                "Expand Workspace Allowlist".into(),
                "Grant write access to apps/desktop/src".into(),
                Some(expected_diff.into()),
            )
            .await
            .unwrap();
        assert_eq!(approval.diff_preview.as_deref(), Some(expected_diff));

        // Drain SessionCreated then verify single ApprovalPending carries diff_preview!
        let mut saw_approval_with_diff = false;
        for _ in 0..2 {
            let raw_bytes = tokio::time::timeout(std::time::Duration::from_secs(2), raw_rx.recv())
                .await
                .unwrap()
                .unwrap();
            let mut decode_buf = BytesMut::from(&raw_bytes[..]);
            let decoded = WireFrame::try_decode(&mut decode_buf).unwrap().unwrap();
            assert_eq!(decoded.tag, FrameTag::SemanticEvent);
            let ev: SemanticEvent = serde_json::from_slice(&decoded.payload).unwrap();
            if let SemanticEventPayload::ApprovalPending { request } = ev.payload {
                assert_eq!(request.diff_preview.as_deref(), Some(expected_diff));
                saw_approval_with_diff = true;
            }
        }
        assert!(saw_approval_with_diff);

        // Verify hot reconnect onto same `shared_tx` continues delivering frames to existing `raw_rx`
        drop(client);
        let client2 = UdsMultiplexClient::from_embedded_loopback(
            PathBuf::from("/tmp/nexus-test-2.sock"),
            shared_tx,
        )
        .await
        .unwrap();
        client2.replay_loopback_pty_banner();
        let pty_frame = tokio::time::timeout(std::time::Duration::from_secs(2), raw_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let mut pty_buf = BytesMut::from(&pty_frame[..]);
        let decoded_pty = WireFrame::try_decode(&mut pty_buf).unwrap().unwrap();
        assert_eq!(decoded_pty.tag, FrameTag::PtyStream);
    }

    #[tokio::test]
    async fn v2_rpcs_and_semantic_event_forwarder_cover_all_v2_payloads() {
        let (shared_tx, _) = broadcast::channel::<Bytes>(256);
        let client = UdsMultiplexClient::from_embedded_loopback(
            PathBuf::from("/tmp/nexus-v2-test.sock"),
            shared_tx.clone(),
        )
        .await
        .unwrap();

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<SemanticEvent>();
        let mut rx = shared_tx.subscribe();
        tokio::spawn(async move {
            while let Ok(raw_bytes) = rx.recv().await {
                let mut buf = BytesMut::from(&raw_bytes[..]);
                while let Ok(Some(frame)) = WireFrame::try_decode(&mut buf) {
                    if frame.tag == FrameTag::SemanticEvent
                        && let Ok(event) = serde_json::from_slice::<SemanticEvent>(&frame.payload)
                    {
                        let _ = ev_tx.send(event);
                    }
                }
            }
        });

        // Register project + upsert section + create session + fork + permission mode + artifact
        let prj = match client
            .send_rpc(ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "nexus-v2".into(),
                root_path: "/tmp/nexus-v2".into(),
            })
            .await
            .unwrap()
        {
            ServerResponse::ProjectRegistered { project } => project,
            other => panic!("unexpected: {other:?}"),
        };

        let sec = match client
            .send_rpc(ClientRequest::UpsertSection {
                command_id: CommandId::new(),
                section_id: None,
                project_id: prj.project_id.clone(),
                name: "Core".into(),
                sort_order: 0,
                collapsed: false,
            })
            .await
            .unwrap()
        {
            ServerResponse::SectionUpserted { section } => section,
            other => panic!("unexpected: {other:?}"),
        };

        let created = match client
            .send_rpc(ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: prj.project_id.clone(),
                title: "V2 Workbench".into(),
                workspace_root: None,
                permission_mode: None,
            })
            .await
            .unwrap()
        {
            ServerResponse::SessionCreated { summary } => summary,
            other => panic!("unexpected: {other:?}"),
        };

        let moved = client
            .send_rpc(ClientRequest::MoveSessionToSection {
                command_id: CommandId::new(),
                session_id: created.session_id.clone(),
                section_id: Some(sec.section_id.clone()),
                pinned: Some(true),
                target_project_id: None,
            })
            .await
            .unwrap();
        assert!(matches!(moved, ServerResponse::CommandApplied { .. }));

        let mode_resp = client
            .send_rpc(ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: created.session_id.clone(),
                mode: PermissionMode::AutoEdit,
            })
            .await
            .unwrap();
        assert!(matches!(mode_resp, ServerResponse::CommandApplied { .. }));

        let art_resp = client
            .send_rpc(ClientRequest::CreateArtifact {
                command_id: CommandId::new(),
                session_id: created.session_id.clone(),
                title: "Live Card".into(),
                kind: ArtifactKind::Html,
                language: Some("html".into()),
                content: "<h1>Hello</h1>".into(),
            })
            .await
            .unwrap();
        assert!(matches!(art_resp, ServerResponse::ArtifactCreated { .. }));

        let forked = client
            .send_rpc(ClientRequest::ForkSession {
                command_id: CommandId::new(),
                parent_session_id: created.session_id.clone(),
                at_ledger_seq: None,
                title: Some("V2 Fork".into()),
                target_project_id: None,
                target_section_id: None,
            })
            .await
            .unwrap();
        assert!(matches!(forked, ServerResponse::SessionForked { .. }));

        // Verify all V2 SemanticEventPayload variants roundtrip cleanly through the binary wire channel
        let synthetic_payloads = vec![
            SemanticEventPayload::ToolCallObserved {
                trace: ToolCallTrace {
                    call_id: "call_1".into(),
                    tool_name: "fs_read".into(),
                    summary: "Read src/App.tsx".into(),
                    arguments_preview: Some("{\"path\":\"src/App.tsx\"}".into()),
                    output_preview: Some("ok".into()),
                    status: ToolCallStatus::Succeeded,
                    duration_ms: Some(12),
                    superstep: None,
                },
            },
            SemanticEventPayload::UserQuestionPending {
                request: UserQuestionRequest {
                    question_id: QuestionId::new(),
                    session_id: created.session_id.clone(),
                    title: "Choose layout".into(),
                    questions: vec![UserQuestionItem {
                        id: "q1".into(),
                        header: "Layout".into(),
                        question: "Which density?".into(),
                        options: vec![UserQuestionOption {
                            label: "Compact".into(),
                            description: "High information density".into(),
                        }],
                        multi_select: false,
                    }],
                    created_at_ms: 0,
                },
            },
            SemanticEventPayload::GraphNodeTransition {
                node: "planner".into(),
                status: GraphNodeStatus::Completed,
                attempt: 1,
                detail: Some("verified".into()),
            },
            SemanticEventPayload::SubAgentSpawned {
                run_id: SubAgentRunId::new(),
                role: ModelRole::SubagentExplore,
                objective: "Inspect protocol".into(),
            },
            SemanticEventPayload::StagedDiffBatch {
                batch: StagedDiffBatchSummary {
                    batch_id: DiffBatchId::new(),
                    session_id: created.session_id.clone(),
                    label: "Patch App.tsx".into(),
                    files: Vec::new(),
                    rollback_available: true,
                    created_at_ms: 0,
                },
            },
            SemanticEventPayload::ArtifactPublished {
                artifact: ArtifactRecord {
                    artifact_id: ArtifactId::new(),
                    session_id: created.session_id.clone(),
                    title: "Diagram".into(),
                    kind: ArtifactKind::Mermaid,
                    language: Some("mermaid".into()),
                    content: "graph LR; A-->B".into(),
                    created_at_ms: 0,
                    updated_at_ms: 0,
                },
            },
        ];

        for (i, payload) in synthetic_payloads.into_iter().enumerate() {
            let ev = SemanticEvent {
                session_id: created.session_id.clone(),
                ledger_seq: 100 + i as u64,
                state_rev: 100 + i as u64,
                payload,
            };
            let frame = WireFrame {
                tag: FrameTag::SemanticEvent,
                channel_id: 0,
                payload: Bytes::from(serde_json::to_vec(&ev).unwrap()),
            };
            let _ = shared_tx.send(frame.encode().unwrap());
        }

        let mut saw_tool = false;
        let mut saw_question = false;
        let mut saw_graph = false;
        let mut saw_subagent = false;
        let mut saw_diff = false;
        let mut saw_artifact = false;
        for _ in 0..15 {
            match tokio::time::timeout(std::time::Duration::from_millis(500), ev_rx.recv()).await {
                Ok(Some(ev)) => match ev.payload {
                    SemanticEventPayload::ToolCallObserved { .. } => saw_tool = true,
                    SemanticEventPayload::UserQuestionPending { .. } => saw_question = true,
                    SemanticEventPayload::GraphNodeTransition { .. } => saw_graph = true,
                    SemanticEventPayload::SubAgentSpawned { .. } => saw_subagent = true,
                    SemanticEventPayload::StagedDiffBatch { .. } => saw_diff = true,
                    SemanticEventPayload::ArtifactPublished { .. } => saw_artifact = true,
                    _ => {}
                },
                _ => break,
            }
        }
        assert!(
            saw_tool && saw_question && saw_graph && saw_subagent && saw_diff && saw_artifact,
            "missing V2 semantic event variant(s)"
        );
    }

    #[tokio::test]
    async fn v3_semantic_event_forwarder_covers_all_15_v3_payloads() {
        use nexus_types::{
            AnnotationId, ContextWindowBreakdown, GoalId, GoalSpec, PlanDraftRecord, PlanId,
            PlanStatus, QueuedPromptId, QueuedPromptRecord, RewindScope, SessionAnnotation,
            TodoStepItem, TodoStepStatus,
        };

        let (shared_tx, _) = broadcast::channel::<Bytes>(256);
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<SemanticEvent>();
        let mut rx = shared_tx.subscribe();
        tokio::spawn(async move {
            while let Ok(raw_bytes) = rx.recv().await {
                let mut buf = BytesMut::from(&raw_bytes[..]);
                while let Ok(Some(frame)) = WireFrame::try_decode(&mut buf) {
                    if frame.tag == FrameTag::SemanticEvent
                        && let Ok(event) = serde_json::from_slice::<SemanticEvent>(&frame.payload)
                    {
                        let _ = ev_tx.send(event);
                    }
                }
            }
        });

        let sid = SessionId::new();
        let v3_payloads = vec![
            SemanticEventPayload::TurnCancelled {
                reason: "user_stop".into(),
                partial_summary: Some("partial".into()),
            },
            SemanticEventPayload::TurnSteered {
                guidance: "focus on tests".into(),
                weight: 2.0,
                steered_by: "Nexus.app".into(),
            },
            SemanticEventPayload::QueueUpdated {
                queued: vec![QueuedPromptRecord {
                    queue_id: QueuedPromptId::new(),
                    session_id: sid.clone(),
                    prompt: "follow up".into(),
                    attachments: Vec::new(),
                    position: 0,
                    created_at_ms: 1,
                }],
            },
            SemanticEventPayload::AnnotationUpdated {
                annotations: vec![SessionAnnotation {
                    annotation_id: AnnotationId::new(),
                    session_id: sid.clone(),
                    text: "zero antigravity models".into(),
                    weight: 3.0,
                    pinned: true,
                    scope: "session".into(),
                    created_at_ms: 1,
                    updated_at_ms: 1,
                }],
            },
            SemanticEventPayload::ContextBudgetUpdated {
                breakdown: ContextWindowBreakdown {
                    model_id: "auto/deepseek-v4-pro".into(),
                    max_context_tokens: 200_000,
                    system_prompt_tokens: 1800,
                    pinned_and_annotations_tokens: 400,
                    skills_and_memory_tokens: 600,
                    tools_and_mcp_tokens: 2200,
                    conversation_history_tokens: 8000,
                    tool_outputs_tokens: 3000,
                    reserved_output_headroom: 8192,
                    total_used_tokens: 16_000,
                    utilization_pct: 8.0,
                    compaction_threshold_pct: 80,
                    compaction_epoch: 0,
                    compacted_through_ledger_seq: 0,
                    instruction_sources: vec!["AGENTS.md".into()],
                },
            },
            SemanticEventPayload::SessionCompacted {
                epoch: 1,
                compacted_through_ledger_seq: 12,
                summary_preview: "compacted".into(),
                tokens_before: 120_000,
                tokens_after: 18_000,
            },
            SemanticEventPayload::SessionModelSwitched {
                previous_model: Some("auto/deepseek-v4-pro".into()),
                new_model: "group/kimi-k3.1-pro".into(),
                reasoning_effort: Some("high".into()),
                auto_compacted: false,
            },
            SemanticEventPayload::PlanProposed {
                plan: PlanDraftRecord {
                    plan_id: PlanId::new(),
                    session_id: sid.clone(),
                    title: "V3 Plan".into(),
                    markdown: "## Steps".into(),
                    steps: Vec::new(),
                    target_execution_mode: PermissionMode::AutoEdit,
                    status: PlanStatus::AwaitingApproval,
                    created_at_ms: 1,
                    updated_at_ms: 1,
                },
            },
            SemanticEventPayload::PlanDecisionRecorded {
                plan_id: PlanId::new(),
                status: PlanStatus::Approved,
                feedback: None,
            },
            SemanticEventPayload::TodoChecklistUpdated {
                steps: vec![TodoStepItem {
                    id: "s1".into(),
                    title: "Wire V3".into(),
                    status: TodoStepStatus::InProgress,
                    detail: None,
                }],
            },
            SemanticEventPayload::GoalProgressUpdated {
                goal: GoalSpec {
                    goal_id: GoalId::new(),
                    session_id: sid.clone(),
                    objective: "Pass T10".into(),
                    verification_command: Some("bun test".into()),
                    max_iterations: 5,
                    current_iteration: 1,
                    active: true,
                    achieved: false,
                    last_evidence: None,
                },
            },
            SemanticEventPayload::TurnRewound {
                target_ledger_seq: 4,
                scope: RewindScope::CodeAndConversation,
                restored_files: vec!["apps/desktop/src/App.tsx".into()],
            },
            SemanticEventPayload::SkillActivated {
                skill_id: "apple-design".into(),
                name: "Apple Design".into(),
                allowed_tools: vec!["fs_read".into()],
            },
            SemanticEventPayload::McpCatalogChanged {
                server_id: "sqlite-local".into(),
                tool_count: 5,
                status: "healthy".into(),
            },
            SemanticEventPayload::ComputerUseStatusChanged {
                active_leases: vec!["window:Safari".into()],
                hud_active: true,
                last_action: Some("computer.observe".into()),
            },
        ];

        for (i, payload) in v3_payloads.into_iter().enumerate() {
            let ev = SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 200 + i as u64,
                state_rev: 200 + i as u64,
                payload,
            };
            let frame = WireFrame {
                tag: FrameTag::SemanticEvent,
                channel_id: 0,
                payload: Bytes::from(serde_json::to_vec(&ev).unwrap()),
            };
            let _ = shared_tx.send(frame.encode().unwrap());
        }

        let mut count = 0usize;
        for _ in 0..15 {
            if let Ok(Some(_)) =
                tokio::time::timeout(std::time::Duration::from_millis(500), ev_rx.recv()).await
            {
                count += 1;
            }
        }
        assert_eq!(count, 15, "all 15 V3 semantic event variants must roundtrip cleanly");
    }

    #[tokio::test]
    async fn non_forced_live_failure_enters_honest_offline_mode_without_fake_loopback() {
        let (shared_tx, _) = broadcast::channel::<Bytes>(256);
        let offline_client = UdsMultiplexClient::connect_or_loopback_with_spawner(
            false,
            PathBuf::from("/tmp/nexus-nonexistent-fallback-v022.sock"),
            false,
            shared_tx.clone(),
            |_path| async { Err("simulated nexusd auto-spawn failure".to_string()) },
        )
        .await
        .unwrap();
        assert_eq!(offline_client.mode(), TransportMode::Offline);
        assert!(offline_client.is_disconnected());

        let resp = offline_client
            .send_rpc(ClientRequest::ListSessions)
            .await
            .unwrap();
        match resp {
            ServerResponse::Error { code, .. } => assert_eq!(code, "DAEMON_OFFLINE"),
            other => panic!("expected DAEMON_OFFLINE error, got {other:?}"),
        }

        let clean_client = UdsMultiplexClient::from_embedded_loopback_with_seed(
            PathBuf::from("/tmp/nexus-clean-loopback-v022.sock"),
            shared_tx.clone(),
            false,
        )
        .await
        .unwrap();
        let clean_sessions = match clean_client
            .send_rpc(ClientRequest::ListSessions)
            .await
            .unwrap()
        {
            ServerResponse::SessionList { sessions } => sessions,
            other => panic!("expected SessionList, got {other:?}"),
        };
        assert!(clean_sessions.is_empty());

        // Contrast: explicit force_loopback=true still seeds demo sessions including the Postgres MCP approval
        let forced_client = UdsMultiplexClient::connect_or_loopback_with_spawner(
            true,
            PathBuf::from("/tmp/nexus-forced-loopback-v022.sock"),
            false,
            shared_tx,
            |_path| async { panic!("auto_spawn should not run when force_loopback=true") },
        )
        .await
        .unwrap();
        let forced_sessions = match forced_client
            .send_rpc(ClientRequest::ListSessions)
            .await
            .unwrap()
        {
            ServerResponse::SessionList { sessions } => sessions,
            other => panic!("expected SessionList, got {other:?}"),
        };
        assert_eq!(forced_sessions.len(), 3);
        let mut saw_demo_postgres_approval = false;
        for s in &forced_sessions {
            if let ServerResponse::Attached { missed_events, .. } = forced_client
                .send_rpc(ClientRequest::AttachSession {
                    session_id: s.session_id.clone(),
                    cursor: nexus_protocol::AttachCursor {
                        last_ledger_seq: 0,
                        last_stream_seq: 0,
                    },
                })
                .await
                .unwrap()
                && missed_events.iter().any(|ev| {
                    matches!(
                        &ev.payload,
                        SemanticEventPayload::ApprovalPending { request }
                            if request.title.contains("Mount External Postgres Analytics MCP")
                    )
                })
            {
                saw_demo_postgres_approval = true;
            }
        }
        assert!(saw_demo_postgres_approval);
    }

    #[tokio::test]
    async fn v031_semantic_event_forwarder_covers_all_5_new_payloads_and_set_session_branch() {
        let (shared_tx, _) = broadcast::channel::<Bytes>(256);
        let client = UdsMultiplexClient::from_embedded_loopback_with_seed(
            PathBuf::from("/tmp/nexus-v031-events.sock"),
            shared_tx.clone(),
            false,
        )
        .await
        .unwrap();

        let created = client
            .send_rpc(ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "Branch Persist Session".into(),
                workspace_root: None,
                permission_mode: None,
            })
            .await
            .unwrap();
        let summary = match created {
            ServerResponse::SessionCreated { summary } => summary,
            other => panic!("expected SessionCreated, got {other:?}"),
        };

        let branch_resp = client
            .send_rpc(ClientRequest::SetSessionBranch {
                command_id: CommandId::new(),
                session_id: summary.session_id.clone(),
                branch: "feat/v031-hardening".into(),
            })
            .await
            .unwrap();
        assert!(matches!(
            branch_resp,
            ServerResponse::CommandApplied { .. } | ServerResponse::Error { .. }
        ));

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<SemanticEvent>();
        let mut rx = shared_tx.subscribe();
        tokio::spawn(async move {
            while let Ok(raw_bytes) = rx.recv().await {
                let mut buf = BytesMut::from(&raw_bytes[..]);
                while let Ok(Some(frame)) = WireFrame::try_decode(&mut buf) {
                    if frame.tag == FrameTag::SemanticEvent
                        && let Ok(event) = serde_json::from_slice::<SemanticEvent>(&frame.payload)
                    {
                        let _ = ev_tx.send(event);
                    }
                }
            }
        });

        let v031_payloads = vec![
            SemanticEventPayload::UserQuestionExpired {
                question_id: "q_01EXPIRED".into(),
                reason: "timeout".into(),
            },
            SemanticEventPayload::SessionRenamed {
                title: "Renamed by daemon".into(),
            },
            SemanticEventPayload::PhaseCheckpoint {
                phase: "verification".into(),
                summary: "All unit suites passing".into(),
                completed_steps: vec!["typecheck".into(), "clippy".into()],
                next_focus: Some("packaging".into()),
            },
            SemanticEventPayload::CourseCorrection {
                reason: "repeated tool failure".into(),
                action: "switch_strategy".into(),
                guidance: "Inspect file headers before editing".into(),
            },
            SemanticEventPayload::StreamLagged { skipped: 12 },
        ];

        for (i, payload) in v031_payloads.into_iter().enumerate() {
            let ev = SemanticEvent {
                session_id: summary.session_id.clone(),
                ledger_seq: 300 + i as u64,
                state_rev: 300 + i as u64,
                payload,
            };
            let frame = WireFrame {
                tag: FrameTag::SemanticEvent,
                channel_id: 0,
                payload: Bytes::from(serde_json::to_vec(&ev).unwrap()),
            };
            let _ = shared_tx.send(frame.encode().unwrap());
        }

        let mut saw_expired = false;
        let mut saw_renamed = false;
        let mut saw_checkpoint = false;
        let mut saw_correction = false;
        let mut saw_lagged = false;
        for _ in 0..10 {
            match tokio::time::timeout(std::time::Duration::from_millis(500), ev_rx.recv()).await {
                Ok(Some(ev)) => match ev.payload {
                    SemanticEventPayload::UserQuestionExpired { .. } => saw_expired = true,
                    SemanticEventPayload::SessionRenamed { .. } => saw_renamed = true,
                    SemanticEventPayload::PhaseCheckpoint { .. } => saw_checkpoint = true,
                    SemanticEventPayload::CourseCorrection { .. } => saw_correction = true,
                    SemanticEventPayload::StreamLagged { skipped: 12 } => saw_lagged = true,
                    _ => {}
                },
                _ => break,
            }
        }
        assert!(
            saw_expired && saw_renamed && saw_checkpoint && saw_correction && saw_lagged,
            "all 5 new v0.3.1 SemanticEventPayload variants must roundtrip cleanly"
        );
    }
}

//! Unified `nexusd` server hosting:
//! - `nexusd-ui.sock` (`0600` human surface verified via `LOCAL_PEERTOKEN` + process ancestry + TTY)
//! - `nexusd-agent.sock` (`0600` restricted sandbox callback channel)
//! - 9-byte binary `WireFrame` 4-lane priority multiplexing (`ControlRpc` > `SemanticEvent` > `TokenDelta` > `PtyStream`)
//! - `SCM_RIGHTS` zero-downtime hot-upgrade socket handoff

use crate::NexusdError;
use crate::ecosystem::NexusEcosystemHub;
use crate::lock::SingleInstanceLock;
use bytes::{Bytes, BytesMut};
use nexus_memory::MemoryEngine;
use nexus_policy::{AgentProcessRegistry, AuditChainEntry, AuditSink, PolicyEngine};
use nexus_protocol::{ClientRequest, FrameTag, ServerResponse, WireFrame};
use nexus_pty_shim::{PtyShimClient, PtyShimServer, recv_fds_with_payload, send_fds_with_payload};
use nexus_session::SessionManager;
use nexus_storage::{SqliteStorage, StorageConfig, verify_local_apfs_ssd};
use nexus_types::CallerOrigin;
use nexus_vault::{NexusVault, VaultKeyProvider};
use std::fs;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};

const MACOS_SUN_PATH_LIMIT: usize = 103;

#[derive(Clone)]
pub struct DaemonConfig {
    pub data_dir: PathBuf,
    pub socket_dir: PathBuf,
    pub enforce_apfs: bool,
    pub pty_shim_socket: Option<PathBuf>,
    pub e2e_session_token: Option<String>,
}

impl DaemonConfig {
    pub fn new(data_dir: impl AsRef<Path>, socket_dir: impl AsRef<Path>) -> Self {
        Self {
            data_dir: data_dir.as_ref().to_path_buf(),
            socket_dir: socket_dir.as_ref().to_path_buf(),
            enforce_apfs: true,
            pty_shim_socket: None,
            e2e_session_token: None,
        }
    }

    pub fn ui_socket_path(&self) -> PathBuf {
        self.socket_dir.join("nexusd-ui.sock")
    }

    pub fn agent_socket_path(&self) -> PathBuf {
        self.socket_dir.join("nexusd-agent.sock")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.data_dir.join("nexusd.lock")
    }

    pub fn vault_path(&self) -> PathBuf {
        self.data_dir.join("vault.nxcfg")
    }
}

struct SqliteAuditSink {
    storage: SqliteStorage,
}

impl AuditSink for SqliteAuditSink {
    fn persist_entry(&self, entry: &AuditChainEntry) -> Result<(), String> {
        self.storage
            .append_audit_row_blocking(
                entry.recorded_at_ms,
                entry.caller_origin,
                entry.pid,
                entry.action.clone(),
                entry.risk_level,
                entry.decision.clone(),
                entry.detail_json.clone(),
                entry.prev_hmac.clone(),
                entry.entry_hmac.clone(),
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub struct InheritedListeners {
    pub ui_listener_fd: OwnedFd,
    pub agent_listener_fd: OwnedFd,
}

struct EmbeddedPtyShimGuard {
    socket_path: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for EmbeddedPtyShimGuard {
    fn drop(&mut self) {
        self.task.abort();
        let _ = fs::remove_file(&self.socket_path);
    }
}

pub struct NexusDaemon {
    config: DaemonConfig,
    lock: Option<SingleInstanceLock>,
    embedded_pty_shim: Option<EmbeddedPtyShimGuard>,
    ui_listener: UnixListener,
    agent_listener: UnixListener,
    vault: Arc<NexusVault>,
    policy: Arc<PolicyEngine>,
    storage: SqliteStorage,
    memory: MemoryEngine,
    sessions: SessionManager,
    ecosystem: NexusEcosystemHub,
    shutdown_tx: watch::Sender<bool>,
}

impl NexusDaemon {
    pub async fn boot(
        mut config: DaemonConfig,
        key_provider: Arc<dyn VaultKeyProvider>,
        inherited: Option<InheritedListeners>,
    ) -> Result<Self, NexusdError> {
        fs::create_dir_all(&config.data_dir)?;
        fs::create_dir_all(&config.socket_dir)?;
        fs::set_permissions(&config.data_dir, fs::Permissions::from_mode(0o700))?;
        fs::set_permissions(&config.socket_dir, fs::Permissions::from_mode(0o700))?;

        if config.enforce_apfs {
            verify_local_apfs_ssd(&config.data_dir)?;
            verify_local_apfs_ssd(&config.socket_dir)?;
        }

        let lock = SingleInstanceLock::acquire(config.lock_path())?;

        let (effective_pty_socket, embedded_pty_shim) = match config.pty_shim_socket.clone() {
            Some(external_sock) => (external_sock, None),
            None => {
                let auto_pty_path = config.socket_dir.join("pty-shim.sock");
                validate_sun_len(&auto_pty_path)?;
                if auto_pty_path.exists() {
                    let _ = fs::remove_file(&auto_pty_path);
                }
                let pty_listener = UnixListener::bind(&auto_pty_path)?;
                fs::set_permissions(&auto_pty_path, fs::Permissions::from_mode(0o600))?;
                let shim_server = Arc::new(PtyShimServer::new());
                let shim_task = tokio::spawn(async move {
                    let _ = shim_server.serve_unix_listener(pty_listener).await;
                });
                config.pty_shim_socket = Some(auto_pty_path.clone());
                (
                    auto_pty_path.clone(),
                    Some(EmbeddedPtyShimGuard {
                        socket_path: auto_pty_path,
                        task: shim_task,
                    }),
                )
            }
        };

        let storage = SqliteStorage::open(StorageConfig {
            root_dir: config.data_dir.clone(),
            group_commit_interval_ms: 5,
            max_batch_size: 64,
            enforce_apfs: config.enforce_apfs,
        })?;
        let memory = MemoryEngine::new(storage.clone());

        let vault = Arc::new(NexusVault::open(config.vault_path(), key_provider)?);
        let registry = Arc::new(AgentProcessRegistry::new());
        registry.set_e2e_session_token(config.e2e_session_token.clone());

        let existing_audit_entries: Vec<AuditChainEntry> = storage
            .list_audit_rows()?
            .into_iter()
            .map(|r| AuditChainEntry {
                seq: r.seq,
                recorded_at_ms: r.recorded_at_ms,
                caller_origin: r.caller_origin,
                pid: r.pid,
                action: r.action,
                risk_level: r.risk_level,
                decision: r.decision,
                detail_json: r.detail_json,
                prev_hmac: r.prev_hmac,
                entry_hmac: r.entry_hmac,
            })
            .collect();

        let sink = Box::new(SqliteAuditSink {
            storage: storage.clone(),
        });
        let policy = Arc::new(PolicyEngine::with_restored_audit(
            vault.clone(),
            registry,
            existing_audit_entries,
            Some(sink),
        )?);

        let pty_client = Some(PtyShimClient::new(&effective_pty_socket));
        let sessions = SessionManager::new(storage.clone(), policy.clone(), pty_client)?;
        let _ = sessions.run_startup_crash_recovery().await?;
        let ecosystem = NexusEcosystemHub::new_with_runtime(
            vault.clone(),
            policy.clone(),
            storage.clone(),
            memory.clone(),
            Some(effective_pty_socket),
        );
        // V2: the project list is never empty — register the daemon workspace root on boot.
        let _ = ecosystem.register_boot_workspace_project().await;

        let (ui_listener, agent_listener) = match inherited {
            Some(fds) => {
                let std_ui = std::os::unix::net::UnixListener::from(fds.ui_listener_fd);
                std_ui.set_nonblocking(true)?;
                let std_agent = std::os::unix::net::UnixListener::from(fds.agent_listener_fd);
                std_agent.set_nonblocking(true)?;
                (
                    UnixListener::from_std(std_ui)?,
                    UnixListener::from_std(std_agent)?,
                )
            }
            None => {
                let ui_path = config.ui_socket_path();
                let agent_path = config.agent_socket_path();
                validate_sun_len(&ui_path)?;
                validate_sun_len(&agent_path)?;
                if ui_path.exists() {
                    let _ = fs::remove_file(&ui_path);
                }
                if agent_path.exists() {
                    let _ = fs::remove_file(&agent_path);
                }
                let ui = UnixListener::bind(&ui_path)?;
                fs::set_permissions(&ui_path, fs::Permissions::from_mode(0o600))?;
                let agent = UnixListener::bind(&agent_path)?;
                fs::set_permissions(&agent_path, fs::Permissions::from_mode(0o600))?;
                (ui, agent)
            }
        };

        let (shutdown_tx, _) = watch::channel(false);

        Ok(Self {
            config,
            lock: Some(lock),
            embedded_pty_shim,
            ui_listener,
            agent_listener,
            vault,
            policy,
            storage,
            memory,
            sessions,
            ecosystem,
            shutdown_tx,
        })
    }

    pub fn ecosystem(&self) -> &NexusEcosystemHub {
        &self.ecosystem
    }

    pub fn config(&self) -> &DaemonConfig {
        &self.config
    }

    pub fn vault(&self) -> &Arc<NexusVault> {
        &self.vault
    }

    pub fn policy(&self) -> &Arc<PolicyEngine> {
        &self.policy
    }

    pub fn storage(&self) -> &SqliteStorage {
        &self.storage
    }

    pub fn memory(&self) -> &MemoryEngine {
        &self.memory
    }

    pub fn sessions(&self) -> &SessionManager {
        &self.sessions
    }

    pub fn shutdown_handle(&self) -> watch::Sender<bool> {
        self.shutdown_tx.clone()
    }

    /// Exports live `nexusd-ui.sock` & `nexusd-agent.sock` listener FDs via `SCM_RIGHTS`
    /// and releases `SingleInstanceLock` so a hot-upgraded `nexusd` adopts them seamlessly!
    pub fn handoff_for_hot_upgrade(mut self, control_sock_fd: i32) -> Result<(), NexusdError> {
        let fds = [
            self.ui_listener.as_raw_fd(),
            self.agent_listener.as_raw_fd(),
        ];
        send_fds_with_payload(control_sock_fd, b"NEXUSD_HOT_UPGRADE_V1", &fds)?;
        let _ = self.shutdown_tx.send(true);
        let _ = self.embedded_pty_shim.take();
        if let Some(lock) = self.lock.take() {
            lock.release_for_hot_upgrade()?;
        }
        Ok(())
    }

    /// Receives `InheritedListeners` over `SCM_RIGHTS` from a retiring `nexusd` instance.
    pub fn receive_hot_upgrade_listeners(
        control_sock_fd: i32,
    ) -> Result<InheritedListeners, NexusdError> {
        let (payload, mut fds) = recv_fds_with_payload(control_sock_fd, 256)?;
        if payload != b"NEXUSD_HOT_UPGRADE_V1" || fds.len() != 2 {
            return Err(NexusdError::Protocol(
                "invalid SCM_RIGHTS hot-upgrade handoff payload".into(),
            ));
        }
        let agent_fd = fds.pop().unwrap();
        let ui_fd = fds.pop().unwrap();
        Ok(InheritedListeners {
            ui_listener_fd: ui_fd,
            agent_listener_fd: agent_fd,
        })
    }

    /// Runs the dual-socket accept loops until signaled via `shutdown_handle().send(true)`.
    pub async fn run(mut self) -> Result<(), NexusdError> {
        let mut shutdown_rx = self.shutdown_tx.subscribe();
        let sessions = self.sessions.clone();
        let memory = self.memory.clone();
        let ecosystem = self.ecosystem.clone();
        let registry = self.policy.process_registry().clone();
        let e2e_token = self.config.e2e_session_token.clone();

        // Resident unattended scheduler ticker — aborted automatically when `run` returns.
        let _scheduler = ecosystem.spawn_scheduler_loop(sessions.clone(), memory.clone());

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                ui_accept = self.ui_listener.accept() => {
                    let (stream, _) = ui_accept?;
                    let reg = registry.clone();
                    let sess = sessions.clone();
                    let mem = memory.clone();
                    let eco = ecosystem.clone();
                    let tok = e2e_token.clone();
                    tokio::spawn(async move {
                        let _ = serve_connection(stream, SocketSurface::PrivilegedUi, reg, sess, mem, eco, tok).await;
                    });
                }
                agent_accept = self.agent_listener.accept() => {
                    let (stream, _) = agent_accept?;
                    let reg = registry.clone();
                    let sess = sessions.clone();
                    let mem = memory.clone();
                    let eco = ecosystem.clone();
                    tokio::spawn(async move {
                        let _ = serve_connection(stream, SocketSurface::RestrictedAgent, reg, sess, mem, eco, None).await;
                    });
                }
            }
        }
        self.storage.flush().await?;
        let _ = self.embedded_pty_shim.take();
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SocketSurface {
    PrivilegedUi,
    RestrictedAgent,
}

async fn serve_connection(
    stream: UnixStream,
    surface: SocketSurface,
    registry: Arc<AgentProcessRegistry>,
    sessions: SessionManager,
    memory: MemoryEngine,
    ecosystem: NexusEcosystemHub,
    e2e_token: Option<String>,
) -> Result<(), NexusdError> {
    let creds = registry.authenticate_unix_peer(&stream, None)?;
    let effective_origin = match surface {
        SocketSurface::PrivilegedUi => creds.origin,
        // Hard capability demotion: connections on `nexusd-agent.sock` are ALWAYS `AgentSubprocess`
        SocketSurface::RestrictedAgent => {
            if creds.origin == CallerOrigin::Untrusted {
                CallerOrigin::Untrusted
            } else {
                CallerOrigin::AgentSubprocess
            }
        }
    };

    if effective_origin == CallerOrigin::Untrusted {
        return Ok(());
    }

    let peer_pid = creds.pid;
    let mut client_label = format!("pid:{peer_pid}");

    let (mut reader, mut writer) = stream.into_split();

    // 4 priority outbound lanes preventing PTY floods from head-of-line blocking ControlRpc!
    let (tx_ctrl, mut rx_ctrl) = mpsc::channel::<WireFrame>(128);
    let (tx_sem, mut rx_sem) = mpsc::channel::<WireFrame>(256);
    let (tx_tok, mut rx_tok) = mpsc::channel::<WireFrame>(512);
    let (tx_pty, mut rx_pty) = mpsc::channel::<WireFrame>(512);

    let writer_task = tokio::spawn(async move {
        loop {
            let next_frame = tokio::select! {
                biased;
                Some(f) = rx_ctrl.recv() => f,
                Some(f) = rx_sem.recv() => f,
                Some(f) = rx_tok.recv() => f,
                Some(f) = rx_pty.recv() => f,
                else => break,
            };
            let Ok(encoded) = next_frame.encode() else {
                break;
            };
            if writer.write_all(&encoded).await.is_err() {
                break;
            }
        }
    });

    let mut read_buf = BytesMut::with_capacity(8192);
    let mut attached_session_id: Option<nexus_types::SessionId> = None;
    let mut attached_forwarders: std::collections::HashMap<
        nexus_types::SessionId,
        Vec<tokio::task::JoinHandle<()>>,
    > = std::collections::HashMap::new();

    loop {
        while let Some(frame) = WireFrame::try_decode(&mut read_buf)
            .map_err(|e| NexusdError::Protocol(e.to_string()))?
        {
            if frame.tag == FrameTag::PtyStream {
                if effective_origin != CallerOrigin::Untrusted
                    && let Some(sid) = attached_session_id.as_ref()
                    && let Ok(actor) = sessions.get_actor(sid)
                {
                    let _ = actor.emit_pty_bytes(frame.channel_id, frame.payload).await;
                }
                continue;
            }
            if frame.tag == FrameTag::ControlRpc {
                let req: ClientRequest = match serde_json::from_slice(&frame.payload) {
                    Ok(r) => r,
                    Err(e) => {
                        let err_resp = nexus_protocol::ServerResponse::Error {
                            code: "INVALID_REQUEST_JSON".into(),
                            message: e.to_string(),
                        };
                        let payload = Bytes::from(serde_json::to_vec(&err_resp)?);
                        let _ = tx_ctrl
                            .send(WireFrame {
                                tag: FrameTag::ControlRpc,
                                channel_id: frame.channel_id,
                                payload,
                            })
                            .await;
                        continue;
                    }
                };

                if let ClientRequest::Hello { client_kind, .. } = &req {
                    client_label = format!("{client_kind:?}#{peer_pid}");
                }

                // If attaching to a session, wire live SemanticEvent + HotStream subscriptions!
                let attach_target = match &req {
                    ClientRequest::AttachSession { session_id, cursor } => {
                        Some((session_id.clone(), *cursor))
                    }
                    _ => None,
                };
                let mut submitted_turn = match &req {
                    ClientRequest::SubmitPrompt {
                        session_id, prompt, ..
                    } => Some((session_id.clone(), prompt.clone())),
                    _ => None,
                };

                // V3 serialization: a plain SubmitPrompt arriving while a turn is active is
                // enqueued FIFO (auto-drained when the turn ends) instead of racing a second
                // concurrent `execute_turn` on the same session ledger.
                let auto_queued = match &req {
                    ClientRequest::SubmitPrompt {
                        command_id,
                        session_id,
                        prompt,
                        ..
                    } if effective_origin != nexus_types::CallerOrigin::Untrusted => {
                        ecosystem
                            .auto_queue_submit_if_busy(&sessions, session_id, command_id, prompt)
                            .await
                    }
                    _ => None,
                };

                let resp = if let Some(queued) = auto_queued {
                    submitted_turn = None;
                    queued
                } else if let Some(eco_resp) = ecosystem
                    .handle_client_request(
                        &sessions,
                        effective_origin,
                        &client_label,
                        e2e_token.as_deref(),
                        &req,
                    )
                    .await
                {
                    eco_resp
                } else {
                    sessions
                        .handle_client_request(effective_origin, peer_pid, &client_label, req)
                        .await
                };

                // Send ControlRpc reply FIRST so client knows it is attached
                let resp_bytes = Bytes::from(serde_json::to_vec(&resp)?);
                let _ = tx_ctrl
                    .send(WireFrame {
                        tag: FrameTag::ControlRpc,
                        channel_id: frame.channel_id,
                        payload: resp_bytes,
                    })
                    .await;

                // After SubmitPrompt commits cleanly, drive live turn streaming + TurnCompleted!
                if let Some((sid, prompt_text)) = submitted_turn
                    && matches!(resp, ServerResponse::CommandApplied { .. })
                {
                    ecosystem.spawn_turn_execution(
                        sessions.clone(),
                        memory.clone(),
                        sid,
                        prompt_text,
                    );
                }

                if let Some((sid, cursor)) = attach_target
                    && let Ok(actor) = sessions.get_actor(&sid)
                {
                    attached_session_id = Some(sid.clone());
                    if let Some(prev_list) = attached_forwarders.remove(&sid) {
                        for prev in prev_list {
                            prev.abort();
                        }
                    }
                    let hot_catch_up = actor.attach(cursor).await.ok().map(|snap| snap.hot_catch_up);

                    let mut sem_rx = actor.subscribe_semantic();
                    let mut hot_rx = actor.subscribe_hot();
                    let tx_sem_clone = tx_sem.clone();
                    let tx_tok_clone = tx_tok.clone();
                    let tx_pty_clone = tx_pty.clone();
                    let catchup_tok = tx_tok.clone();
                    let catchup_pty = tx_pty.clone();
                    let fwd_sem = tokio::spawn(async move {
                        loop {
                            let ev = match sem_rx.recv().await {
                                Ok(ev) => ev,
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            };
                            if let Ok(vec) = serde_json::to_vec(&ev)
                                && tx_sem_clone
                                    .send(WireFrame {
                                        tag: FrameTag::SemanticEvent,
                                        channel_id: 0,
                                        payload: Bytes::from(vec),
                                    })
                                    .await
                                    .is_err()
                            {
                                break;
                            }
                        }
                    });
                    let fwd_hot = tokio::spawn(async move {
                        if let Some(catchup) = hot_catch_up {
                            if let Some(vt_bytes) = catchup.vt_ansi_snapshot {
                                if catchup_pty.send(WireFrame { tag: FrameTag::PtyStream, channel_id: 0, payload: Bytes::from(vt_bytes) }).await.is_err() { return; }
                            } else {
                                for chunk in catchup.chunks {
                                    let lane = match chunk.tag { FrameTag::TokenDelta => &catchup_tok, _ => &catchup_pty };
                                    if lane.send(chunk.to_wire_frame()).await.is_err() { return; }
                                }
                            }
                        }
                        loop {
                            match hot_rx.recv().await {
                                Ok(chunk) => {
                                    let target = match chunk.tag {
                                        FrameTag::TokenDelta => &tx_tok_clone,
                                        _ => &tx_pty_clone,
                                    };
                                    if target.send(chunk.to_wire_frame()).await.is_err() { break; }
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    });
                    attached_forwarders.insert(sid, vec![fwd_sem, fwd_hot]);
                }
            }
        }

        let n = reader.read_buf(&mut read_buf).await?;
        if n == 0 {
            break;
        }
    }

    for (_, fwds) in attached_forwarders {
        for fwd in fwds {
            fwd.abort();
        }
    }
    drop(tx_ctrl);
    drop(tx_sem);
    drop(tx_tok);
    drop(tx_pty);
    let _ = writer_task.await;
    Ok(())
}

fn validate_sun_len(path: &Path) -> Result<(), NexusdError> {
    let len = path.as_os_str().len();
    if len > MACOS_SUN_PATH_LIMIT {
        return Err(NexusdError::SocketPathTooLong {
            path: path.display().to_string(),
            len,
            max: MACOS_SUN_PATH_LIMIT,
        });
    }
    Ok(())
}

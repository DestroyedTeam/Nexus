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
const MAX_CONCURRENT_UDS_CONNECTIONS: usize = 128;
const MAX_CONCURRENT_RPCS_PER_CONN: usize = 16;
const RPC_HANDLER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const WRITER_FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Effective cold-start daemon configuration resolved at boot from CLI/ENV overrides
/// falling back to persisted `vault.nxcfg` values (`telemetry.otlp_endpoint`, `network.proxy_url`,
/// `daemon.enforce_apfs`, `daemon.socket_dir`, `daemon.pty_shim_socket`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonColdConfig {
    pub otlp_endpoint: Option<String>,
    pub proxy_url: Option<String>,
    pub enforce_apfs: bool,
    pub socket_dir: PathBuf,
    pub pty_shim_socket: Option<PathBuf>,
}

#[derive(Clone)]
pub struct DaemonConfig {
    pub data_dir: PathBuf,
    pub socket_dir: PathBuf,
    pub enforce_apfs: bool,
    pub pty_shim_socket: Option<PathBuf>,
    pub e2e_session_token: Option<String>,
    /// True when `socket_dir` was explicitly supplied via CLI/ENV (prevents vault override).
    pub socket_dir_overridden: bool,
    /// True when `enforce_apfs` was explicitly supplied via CLI/ENV (prevents vault override).
    pub enforce_apfs_overridden: bool,
    /// True when `pty_shim_socket` was explicitly supplied via CLI/ENV (prevents vault override).
    pub pty_shim_socket_overridden: bool,
    /// Optional explicit CLI/ENV OTLP endpoint override; falls back to vault `telemetry.otlp_endpoint`.
    pub otlp_endpoint: Option<String>,
    /// Optional explicit CLI/ENV proxy URL override; falls back to vault `network.proxy_url`.
    pub proxy_url: Option<String>,
}

impl DaemonConfig {
    pub fn new(data_dir: impl AsRef<Path>, socket_dir: impl AsRef<Path>) -> Self {
        Self {
            data_dir: data_dir.as_ref().to_path_buf(),
            socket_dir: socket_dir.as_ref().to_path_buf(),
            enforce_apfs: true,
            pty_shim_socket: None,
            e2e_session_token: None,
            socket_dir_overridden: false,
            enforce_apfs_overridden: false,
            pty_shim_socket_overridden: false,
            otlp_endpoint: None,
            proxy_url: None,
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
    server: Arc<PtyShimServer>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for EmbeddedPtyShimGuard {
    fn drop(&mut self) {
        self.task.abort();
        self.server.manager().kill_all();
        let _ = fs::remove_file(&self.socket_path);
    }
}

struct ExternalMcpAutostartGuard {
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ExternalMcpAutostartGuard {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct NexusDaemon {
    config: DaemonConfig,
    cold_config: DaemonColdConfig,
    lock: Option<SingleInstanceLock>,
    embedded_pty_shim: Option<EmbeddedPtyShimGuard>,
    external_mcp_autostart: Option<ExternalMcpAutostartGuard>,
    ui_listener: UnixListener,
    agent_listener: UnixListener,
    vault: Arc<NexusVault>,
    policy: Arc<PolicyEngine>,
    storage: SqliteStorage,
    memory: MemoryEngine,
    sessions: SessionManager,
    ecosystem: NexusEcosystemHub,
    shutdown_tx: watch::Sender<bool>,
    handed_off_for_hot_upgrade: bool,
}

impl Drop for NexusDaemon {
    fn drop(&mut self) {
        if !self.handed_off_for_hot_upgrade {
            let _ = fs::remove_file(self.config.ui_socket_path());
            let _ = fs::remove_file(self.config.agent_socket_path());
        }
    }
}

fn read_vault_non_empty_string(vault: &NexusVault, path: &[&str]) -> Option<String> {
    let segs: Vec<String> = path.iter().map(|s| (*s).to_string()).collect();
    vault
        .get_redacted_field(&segs)
        .ok()
        .and_then(|(val, _, _, _)| val.as_str().map(str::trim).map(str::to_string))
        .filter(|s| !s.is_empty())
}

fn read_vault_bool(vault: &NexusVault, path: &[&str]) -> Option<bool> {
    let segs: Vec<String> = path.iter().map(|s| (*s).to_string()).collect();
    vault
        .get_redacted_field(&segs)
        .ok()
        .and_then(|(val, _, _, _)| val.as_bool())
}

fn expand_cold_path(raw: &str) -> Result<PathBuf, NexusdError> {
    crate::kernel::rpc::expand_tilde_path(raw)
        .map_err(|msg| NexusdError::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, msg)))
}

fn env_is_non_empty(keys: &[&str]) -> bool {
    keys.iter().any(|key| {
        std::env::var(key)
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
    })
}

static COLD_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Propagates resolved cold-start `otlp_endpoint` and `proxy_url` into standard process
/// environment variables when not already populated, so downstream `reqwest` HTTP clients
/// and OpenTelemetry exporters honor persisted `vault.nxcfg` values automatically.
fn propagate_cold_config_env(cold_config: &DaemonColdConfig) {
    let _guard = COLD_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ref endpoint) = cold_config.otlp_endpoint {
        if !env_is_non_empty(&["OTEL_EXPORTER_OTLP_ENDPOINT"]) {
            // SAFETY: Serialized under `COLD_ENV_LOCK` during daemon cold-start boot.
            unsafe {
                std::env::set_var("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint);
            }
        }
        if !env_is_non_empty(&["NEXUS_OTLP_ENDPOINT"]) {
            // SAFETY: Serialized under `COLD_ENV_LOCK` during daemon cold-start boot.
            unsafe {
                std::env::set_var("NEXUS_OTLP_ENDPOINT", endpoint);
            }
        }
    }
    if let Some(ref proxy) = cold_config.proxy_url {
        if !env_is_non_empty(&["HTTPS_PROXY", "https_proxy"]) {
            // SAFETY: Serialized under `COLD_ENV_LOCK` during daemon cold-start boot.
            unsafe {
                std::env::set_var("HTTPS_PROXY", proxy);
            }
        }
        if !env_is_non_empty(&["HTTP_PROXY", "http_proxy"]) {
            // SAFETY: Serialized under `COLD_ENV_LOCK` during daemon cold-start boot.
            unsafe {
                std::env::set_var("HTTP_PROXY", proxy);
            }
        }
    }
}

impl NexusDaemon {
    pub async fn boot(
        mut config: DaemonConfig,
        key_provider: Arc<dyn VaultKeyProvider>,
        inherited: Option<InheritedListeners>,
    ) -> Result<Self, NexusdError> {
        fs::create_dir_all(&config.data_dir)?;
        fs::set_permissions(&config.data_dir, fs::Permissions::from_mode(0o700))?;

        let lock = SingleInstanceLock::acquire(config.lock_path())?;
        let vault = Arc::new(NexusVault::open(config.vault_path(), key_provider)?);

        // M4-B1 / v0.2.1: Consume persisted cold-start settings from `vault.nxcfg` when not
        // explicitly overridden via CLI/ENV flags, with `~` home-directory expansion.
        if !config.enforce_apfs_overridden
            && config.enforce_apfs
            && let Some(vault_enforce_apfs) = read_vault_bool(&vault, &["daemon", "enforce_apfs"])
        {
            config.enforce_apfs = vault_enforce_apfs;
        }
        if !config.socket_dir_overridden
            && let Some(vault_socket_dir) =
                read_vault_non_empty_string(&vault, &["daemon", "socket_dir"])
        {
            config.socket_dir = expand_cold_path(&vault_socket_dir)?;
        } else {
            let raw_socket_dir = config.socket_dir.to_string_lossy().into_owned();
            if raw_socket_dir.trim_start().starts_with('~') {
                config.socket_dir = expand_cold_path(&raw_socket_dir)?;
            }
        }
        if !config.pty_shim_socket_overridden
            && config.pty_shim_socket.is_none()
            && let Some(vault_pty_sock) =
                read_vault_non_empty_string(&vault, &["daemon", "pty_shim_socket"])
        {
            config.pty_shim_socket = Some(expand_cold_path(&vault_pty_sock)?);
        } else if let Some(ref pty_path) = config.pty_shim_socket {
            let raw_pty = pty_path.to_string_lossy().into_owned();
            if raw_pty.trim_start().starts_with('~') {
                config.pty_shim_socket = Some(expand_cold_path(&raw_pty)?);
            }
        }

        let resolved_otlp_endpoint = config
            .otlp_endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| read_vault_non_empty_string(&vault, &["telemetry", "otlp_endpoint"]));
        let resolved_proxy_url = config
            .proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| read_vault_non_empty_string(&vault, &["network", "proxy_url"]));

        config.otlp_endpoint = resolved_otlp_endpoint.clone();
        config.proxy_url = resolved_proxy_url.clone();

        fs::create_dir_all(&config.socket_dir)?;
        fs::set_permissions(&config.socket_dir, fs::Permissions::from_mode(0o700))?;

        if config.enforce_apfs {
            verify_local_apfs_ssd(&config.data_dir)?;
            verify_local_apfs_ssd(&config.socket_dir)?;
        }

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
                let shim_for_task = shim_server.clone();
                let shim_task = tokio::spawn(async move {
                    let _ = shim_for_task.serve_unix_listener(pty_listener).await;
                });
                config.pty_shim_socket = Some(auto_pty_path.clone());
                (
                    auto_pty_path.clone(),
                    Some(EmbeddedPtyShimGuard {
                        socket_path: auto_pty_path,
                        server: shim_server,
                        task: shim_task,
                    }),
                )
            }
        };

        let cold_config = DaemonColdConfig {
            otlp_endpoint: resolved_otlp_endpoint,
            proxy_url: resolved_proxy_url,
            enforce_apfs: config.enforce_apfs,
            socket_dir: config.socket_dir.clone(),
            pty_shim_socket: config.pty_shim_socket.clone(),
        };
        propagate_cold_config_env(&cold_config);
        let redacted_proxy = cold_config
            .proxy_url
            .as_deref()
            .map(nexus_storage::redact_secrets);
        let redacted_otlp = cold_config
            .otlp_endpoint
            .as_deref()
            .map(nexus_storage::redact_secrets);
        tracing::info!(
            otlp_endpoint = ?redacted_otlp,
            proxy_url = ?redacted_proxy,
            enforce_apfs = cold_config.enforce_apfs,
            socket_dir = %cold_config.socket_dir.display(),
            pty_shim_socket = ?cold_config.pty_shim_socket,
            "nexusd cold-start configuration resolved"
        );

        let storage = SqliteStorage::open(StorageConfig {
            root_dir: config.data_dir.clone(),
            group_commit_interval_ms: 5,
            max_batch_size: 64,
            enforce_apfs: config.enforce_apfs,
        })?;
        let memory = MemoryEngine::new(storage.clone());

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
        // Auto-start all persisted enabled external MCP servers in the background so their tools
        // (e.g. Magpie's memory/web-search tools) are immediately live after daemon restart.
        let external_mcp_autostart = Some(ExternalMcpAutostartGuard {
            task: ecosystem.spawn_external_mcp_autostart(),
        });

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
            cold_config,
            lock: Some(lock),
            embedded_pty_shim,
            external_mcp_autostart,
            ui_listener,
            agent_listener,
            vault,
            policy,
            storage,
            memory,
            sessions,
            ecosystem,
            shutdown_tx,
            handed_off_for_hot_upgrade: false,
        })
    }

    pub fn ecosystem(&self) -> &NexusEcosystemHub {
        &self.ecosystem
    }

    pub fn config(&self) -> &DaemonConfig {
        &self.config
    }

    pub fn cold_config(&self) -> &DaemonColdConfig {
        &self.cold_config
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
        self.handed_off_for_hot_upgrade = true;
        let fds = [
            self.ui_listener.as_raw_fd(),
            self.agent_listener.as_raw_fd(),
        ];
        send_fds_with_payload(control_sock_fd, b"NEXUSD_HOT_UPGRADE_V1", &fds)?;
        let _ = self.shutdown_tx.send(true);
        let _ = self.external_mcp_autostart.take();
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
        let policy = self.policy.clone();
        let registry = self.policy.process_registry().clone();
        let e2e_token = self.config.e2e_session_token.clone();

        // Resident unattended scheduler ticker — aborted automatically when `run` returns.
        let _scheduler = ecosystem.spawn_scheduler_loop(sessions.clone(), memory.clone());
        let conn_sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_UDS_CONNECTIONS));

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                ui_accept = self.ui_listener.accept() => {
                    let (stream, _) = match ui_accept {
                        Ok(pair) => pair,
                        Err(err) if is_transient_accept_error(&err) => {
                            tracing::warn!(%err, "transient ui_listener.accept error; backing off");
                            if is_fd_exhaustion_error(&err) {
                                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                            }
                            continue;
                        }
                        Err(err) => return Err(err.into()),
                    };
                    let Ok(permit) = conn_sem.clone().try_acquire_owned() else {
                        tracing::warn!("max concurrent UDS connections reached; rejecting ui peer");
                        drop(stream);
                        continue;
                    };
                    let reg = registry.clone();
                    let pol = policy.clone();
                    let sess = sessions.clone();
                    let mem = memory.clone();
                    let eco = ecosystem.clone();
                    let tok = e2e_token.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        if let Err(err) = serve_connection(stream, SocketSurface::PrivilegedUi, reg, pol, sess, mem, eco, tok).await {
                            tracing::warn!(%err, "ui connection ended with error");
                        }
                    });
                }
                agent_accept = self.agent_listener.accept() => {
                    let (stream, _) = match agent_accept {
                        Ok(pair) => pair,
                        Err(err) if is_transient_accept_error(&err) => {
                            tracing::warn!(%err, "transient agent_listener.accept error; backing off");
                            if is_fd_exhaustion_error(&err) {
                                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                            }
                            continue;
                        }
                        Err(err) => return Err(err.into()),
                    };
                    let Ok(permit) = conn_sem.clone().try_acquire_owned() else {
                        tracing::warn!("max concurrent UDS connections reached; rejecting agent peer");
                        drop(stream);
                        continue;
                    };
                    let reg = registry.clone();
                    let pol = policy.clone();
                    let sess = sessions.clone();
                    let mem = memory.clone();
                    let eco = ecosystem.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        if let Err(err) = serve_connection(stream, SocketSurface::RestrictedAgent, reg, pol, sess, mem, eco, None).await {
                            tracing::warn!(%err, "agent connection ended with error");
                        }
                    });
                }
            }
        }
        self.storage.flush().await?;
        if let Err(err) = self.storage.checkpoint_wal_truncate().await {
            tracing::warn!(%err, "WAL truncate checkpoint failed during shutdown");
        }
        let _ = self.external_mcp_autostart.take();
        let _ = self.embedded_pty_shim.take();
        Ok(())
    }
}

fn is_fd_exhaustion_error(err: &std::io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::EMFILE | libc::ENFILE | libc::ENOBUFS | libc::ENOMEM)
    )
}

fn is_transient_accept_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
    ) || is_fd_exhaustion_error(err)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SocketSurface {
    PrivilegedUi,
    RestrictedAgent,
}

/// Explicit default-deny RPC allowlist for `CallerOrigin::AgentSubprocess` (and all peers on
/// `nexusd-agent.sock`). Returns `Ok(())` only for explicitly permitted read-only / policy-gated
/// callbacks, or `Err((error_code, reason))` otherwise.
fn check_agent_rpc_policy(
    surface: SocketSurface,
    origin: CallerOrigin,
    req: &ClientRequest,
) -> Result<(), (&'static str, String)> {
    if origin != CallerOrigin::AgentSubprocess && surface != SocketSurface::RestrictedAgent {
        return Ok(());
    }

    let allowed = matches!(
        req,
        ClientRequest::Hello { .. }
            | ClientRequest::ProposeConfigPatch { .. }
            | ClientRequest::GetConfig { .. }
            | ClientRequest::ExplainConfig { .. }
            | ClientRequest::GetConfigCatalog
            | ClientRequest::ConfigHistory { .. }
            | ClientRequest::ListSettingsPresets
            | ClientRequest::ListSecretSidecars
            | ClientRequest::ListModelCapabilities
            | ClientRequest::ListAvailableModels { .. }
            | ClientRequest::ProviderHealthStatus
            | ClientRequest::ListToolIcons
            | ClientRequest::ResolveToolIcon { .. }
            | ClientRequest::ListMcpServers
            | ClientRequest::ListPlugins { .. }
            | ClientRequest::ListSkills
            | ClientRequest::ListProjects
            | ClientRequest::ListSections { .. }
            | ClientRequest::ListSessions
            | ClientRequest::ListSessionMeta { .. }
            | ClientRequest::GetSessionTimelineMeta { .. }
            | ClientRequest::SearchSessions { .. }
            | ClientRequest::ListArtifacts { .. }
            | ClientRequest::ListPermissionRules
            | ClientRequest::ListQueuedPrompts { .. }
            | ClientRequest::ListAnnotations { .. }
            | ClientRequest::ListPendingQuestions { .. }
            | ClientRequest::GetContextBudget { .. }
            | ClientRequest::GetSessionCost { .. }
            | ClientRequest::GetSessionPlan { .. }
            | ClientRequest::ListBackgroundTasks { .. }
            | ClientRequest::ReadBackgroundTask { .. }
            | ClientRequest::ListSubAgents { .. }
            | ClientRequest::ListSubAgentTree { .. }
            | ClientRequest::GetSubAgentGovernance
            | ClientRequest::RagStatus
            | ClientRequest::RagQuery { .. }
            | ClientRequest::ListScheduledTasks
            | ClientRequest::ListScheduledTasksEx { .. }
            | ClientRequest::UsageLeaderboard { .. }
            | ClientRequest::GetDaemonRestartStatus
            | ClientRequest::ComputerUseStatus
            | ClientRequest::CollectDiagnostics { .. }
            | ClientRequest::SubmitFeedbackIssue { dry_run: true, .. }
    );
    if allowed {
        return Ok(());
    }

    // Preserve canonical `ERR_ORIGIN_FORBIDDEN` for ExternalMcp demoted peers on ui.sock calling
    // control-plane writes tested by phase4_control_plane, while `nexusd-agent.sock` and all other
    // blocked agent RPCs fail closed with `ERR_AGENT_PRIVILEGE_DENIED`.
    let is_origin_forbidden_write = matches!(
        req,
        ClientRequest::RollbackConfig { .. }
            | ClientRequest::ApplySettingsPreset { .. }
            | ClientRequest::GitMergeWorktree { .. }
            | ClientRequest::GitPruneMergedBranches { .. }
            | ClientRequest::PrCreate { .. }
            | ClientRequest::IssueCreate { .. }
            | ClientRequest::PrComment { .. }
            | ClientRequest::PrLinkSession { .. }
            | ClientRequest::PrCheckoutWorktree { .. }
            | ClientRequest::IssueComment { .. }
            | ClientRequest::IssueSetState { .. }
            | ClientRequest::IssueOpenWorktreeSession { .. }
            | ClientRequest::SetSubAgentGovernance { .. }
            | ClientRequest::KillSubAgentTree { .. }
            | ClientRequest::GitCreateWorktree { .. }
            | ClientRequest::GitPushBranch { .. }
            | ClientRequest::SubmitFeedbackIssue { dry_run: false, .. }
    );

    if surface == SocketSurface::PrivilegedUi && is_origin_forbidden_write {
        Err((
            "ERR_ORIGIN_FORBIDDEN",
            "privileged control-plane mutation requires a verified human surface".to_string(),
        ))
    } else {
        Err((
            "ERR_AGENT_PRIVILEGE_DENIED",
            "RPC method is not permitted for restricted AgentSubprocess / nexusd-agent.sock peers"
                .to_string(),
        ))
    }
}

struct ConnectionForwarders {
    attached_session_id: Option<nexus_types::SessionId>,
    attached_forwarders:
        std::collections::HashMap<nexus_types::SessionId, Vec<tokio::task::JoinHandle<()>>>,
    desktop_lifecycle_forwarder: Option<tokio::task::JoinHandle<()>>,
}

impl ConnectionForwarders {
    fn new() -> Self {
        Self {
            attached_session_id: None,
            attached_forwarders: std::collections::HashMap::new(),
            desktop_lifecycle_forwarder: None,
        }
    }

    fn detach_all(&mut self) {
        if let Some(fwd) = self.desktop_lifecycle_forwarder.take() {
            fwd.abort();
        }
        for (_, fwds) in self.attached_forwarders.drain() {
            for fwd in fwds {
                fwd.abort();
            }
        }
        self.attached_session_id = None;
    }

    fn detach_session(&mut self, sid: &nexus_types::SessionId) {
        if let Some(prev_list) = self.attached_forwarders.remove(sid) {
            for prev in prev_list {
                prev.abort();
            }
        }
        if self.attached_session_id.as_ref() == Some(sid) {
            self.attached_session_id = None;
        }
    }

    /// Aborts and removes forwarders for any session OTHER than `keep_sid` so switching sessions
    /// never leaks tasks or bleeds raw `PtyStream` frames across sessions.
    fn detach_other_sessions(&mut self, keep_sid: &nexus_types::SessionId) {
        let stale: Vec<nexus_types::SessionId> = self
            .attached_forwarders
            .keys()
            .filter(|k| *k != keep_sid)
            .cloned()
            .collect();
        for old_sid in stale {
            if let Some(fwds) = self.attached_forwarders.remove(&old_sid) {
                for fwd in fwds {
                    fwd.abort();
                }
            }
        }
    }
}

impl Drop for ConnectionForwarders {
    fn drop(&mut self) {
        self.detach_all();
    }
}

#[allow(clippy::too_many_arguments)]
async fn serve_connection(
    stream: UnixStream,
    surface: SocketSurface,
    registry: Arc<AgentProcessRegistry>,
    policy: Arc<PolicyEngine>,
    sessions: SessionManager,
    memory: MemoryEngine,
    ecosystem: NexusEcosystemHub,
    e2e_token: Option<String>,
) -> Result<(), NexusdError> {
    // Run peer credential / ancestry inspection on a blocking worker thread so Tokio executors
    // never stall on `proc_pidinfo` retries.
    let std_stream = stream.into_std()?;
    let reg_for_auth = registry.clone();
    let (std_stream, creds_res) = tokio::task::spawn_blocking(move || {
        let res = reg_for_auth.authenticate_unix_peer(&std_stream, None);
        (std_stream, res)
    })
    .await
    .map_err(|e| NexusdError::Io(std::io::Error::other(e.to_string())))?;
    let creds = creds_res?;
    std_stream.set_nonblocking(true)?;
    let stream = UnixStream::from_std(std_stream)?;

    let mut effective_origin = match surface {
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
        tracing::warn!(
            pid = creds.pid,
            euid = creds.euid,
            ancestry_len = creds.ancestry.len(),
            ?surface,
            "rejecting untrusted UDS peer"
        );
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
            match tokio::time::timeout(WRITER_FRAME_TIMEOUT, writer.write_all(&encoded)).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) | Err(_) => break,
            }
        }
    });

    let mut read_buf = BytesMut::with_capacity(8192);
    let forwarders = Arc::new(tokio::sync::Mutex::new(ConnectionForwarders::new()));
    let mut is_desktop_client = false;
    let rpc_sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_RPCS_PER_CONN));

    'conn: loop {
        while let Some(frame) = WireFrame::try_decode(&mut read_buf)
            .map_err(|e| NexusdError::Protocol(e.to_string()))?
        {
            if tx_ctrl.is_closed() {
                break 'conn;
            }
            if frame.tag == FrameTag::PtyStream {
                // Only verified human surfaces may emit raw PtyStream frames.
                if matches!(
                    effective_origin,
                    CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
                ) {
                    let sid_opt = forwarders.lock().await.attached_session_id.clone();
                    if let Some(sid) = sid_opt.as_ref()
                        && let Ok(actor) = sessions.get_actor(sid)
                    {
                        let _ = actor.emit_pty_bytes(frame.channel_id, frame.payload).await;
                    }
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
                        if tx_ctrl
                            .send(WireFrame {
                                tag: FrameTag::ControlRpc,
                                channel_id: frame.channel_id,
                                payload,
                            })
                            .await
                            .is_err()
                        {
                            break 'conn;
                        }
                        continue;
                    }
                };

                // `Hello` mutates connection identity/origin synchronously before later frames run.
                if let ClientRequest::Hello { client_kind, .. } = &req {
                    client_label = format!("{client_kind:?}#{peer_pid}");
                    if *client_kind == nexus_protocol::ClientKind::MacOsDesktop {
                        is_desktop_client = true;
                    }
                    if *client_kind == nexus_protocol::ClientKind::ExternalMcp
                        && effective_origin != CallerOrigin::Untrusted
                    {
                        // M4-B2: External MCP hosts are monotonically demoted to non-human
                        // `AgentSubprocess` unless explicitly launched with `--privileged-ui-socket`.
                        effective_origin = CallerOrigin::AgentSubprocess;
                    }
                    let resp = if let Some(eco_resp) = ecosystem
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
                    let resp_bytes = Bytes::from(serde_json::to_vec(&resp)?);
                    if tx_ctrl
                        .send(WireFrame {
                            tag: FrameTag::ControlRpc,
                            channel_id: frame.channel_id,
                            payload: resp_bytes,
                        })
                        .await
                        .is_err()
                    {
                        break 'conn;
                    }
                    continue;
                }

                // Hard default-deny RPC allowlist for `nexusd-agent.sock` / `AgentSubprocess`
                // with cryptographic HMAC audit trail on every blocked escalation attempt.
                if let Err((code, message)) = check_agent_rpc_policy(surface, effective_origin, &req)
                {
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    let _ = policy.audit_chain().append(
                        now_ms,
                        effective_origin,
                        peer_pid,
                        "agent_rpc_allowlist_block",
                        nexus_types::ConfigRiskLevel::L1Sensitive,
                        format!("denied:{code}"),
                        serde_json::json!({
                            "surface": format!("{surface:?}"),
                            "client": client_label,
                            "code": code,
                        })
                        .to_string(),
                    );
                    let err_resp = ServerResponse::Error {
                        code: code.to_string(),
                        message,
                    };
                    let payload = Bytes::from(serde_json::to_vec(&err_resp)?);
                    if tx_ctrl
                        .send(WireFrame {
                            tag: FrameTag::ControlRpc,
                            channel_id: frame.channel_id,
                            payload,
                        })
                        .await
                        .is_err()
                    {
                        break 'conn;
                    }
                    continue;
                }

                if matches!(&req, ClientRequest::ListSessions)
                    && is_desktop_client
                    && matches!(
                        effective_origin,
                        CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
                    )
                {
                    let mut fwds = forwarders.lock().await;
                    if fwds.desktop_lifecycle_forwarder.is_none() {
                        let mut all_sem = sessions.subscribe_all_semantic_events();
                        let tx_life = tx_sem.clone();
                        fwds.desktop_lifecycle_forwarder = Some(tokio::spawn(async move {
                            loop {
                                match all_sem.recv().await {
                                    Ok(ev) => {
                                        if matches!(
                                            ev.payload,
                                            nexus_protocol::SemanticEventPayload::SessionCreated { .. }
                                        ) && let Ok(bytes) = serde_json::to_vec(&ev)
                                            && tx_life
                                                .send(WireFrame {
                                                    tag: FrameTag::SemanticEvent,
                                                    channel_id: 0,
                                                    payload: Bytes::from(bytes),
                                                })
                                                .await
                                                .is_err()
                                        {
                                            break;
                                        }
                                    }
                                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                                        tracing::warn!(skipped, "desktop lifecycle forwarder lagged");
                                        let lag_ev = nexus_protocol::SemanticEvent {
                                            session_id: nexus_types::SessionId(String::new()),
                                            ledger_seq: 0,
                                            state_rev: 0,
                                            payload: nexus_protocol::SemanticEventPayload::StreamLagged {
                                                skipped,
                                            },
                                        };
                                        if let Ok(bytes) = serde_json::to_vec(&lag_ev)
                                            && tx_life
                                                .send(WireFrame {
                                                    tag: FrameTag::SemanticEvent,
                                                    channel_id: 0,
                                                    payload: Bytes::from(bytes),
                                                })
                                                .await
                                                .is_err()
                                        {
                                            break;
                                        }
                                        continue;
                                    }
                                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                                }
                            }
                        }));
                    }
                }

                // Concurrent per-RPC dispatch bounded by `rpc_sem` eliminates head-of-line blocking
                // so fast `CancelTurn`/`ResolveApproval`/`WriteSessionPtyStdin` never stall behind
                // slow git/LLM/RAG RPCs.
                let Ok(permit) = rpc_sem.clone().acquire_owned().await else {
                    break 'conn;
                };
                let channel_id = frame.channel_id;
                let sessions_c = sessions.clone();
                let memory_c = memory.clone();
                let ecosystem_c = ecosystem.clone();
                let e2e_token_c = e2e_token.clone();
                let client_label_c = client_label.clone();
                let forwarders_c = forwarders.clone();
                let tx_ctrl_c = tx_ctrl.clone();
                let tx_sem_c = tx_sem.clone();
                let tx_tok_c = tx_tok.clone();
                let tx_pty_c = tx_pty.clone();

                tokio::spawn(async move {
                    let _permit = permit;
                    let is_human = matches!(
                        effective_origin,
                        CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
                    );

                    let attach_target = match &req {
                        ClientRequest::AttachSession { session_id, cursor } => {
                            Some((session_id.clone(), *cursor))
                        }
                        _ => None,
                    };
                    let deleted_target = match &req {
                        ClientRequest::DeleteSession { session_id, .. } => Some(session_id.clone()),
                        _ => None,
                    };

                    // Pre-subscribe hot-stream forwarder for `SpawnSessionPty` ONLY AFTER
                    // verifying human origin so unauthenticated peers cannot sniff PTYs.
                    if is_human && let ClientRequest::SpawnSessionPty { session_id } = &req {
                        let mut fwds = forwarders_c.lock().await;
                        ensure_session_forwarders(
                            session_id,
                            None,
                            false,
                            &sessions_c,
                            &mut fwds,
                            &tx_sem_c,
                            &tx_tok_c,
                            &tx_pty_c,
                        )
                        .await;
                    }

                    let mut submitted_turn = match &req {
                        ClientRequest::SubmitPrompt {
                            session_id, prompt, ..
                        } => Some((session_id.clone(), prompt.clone())),
                        _ => None,
                    };

                    // V3 serialization: only auto-queue for verified human surfaces AND when
                    // `expected_state_rev` does not conflict with the actor's live `state_rev`.
                    let auto_queued = match &req {
                        ClientRequest::SubmitPrompt {
                            command_id,
                            session_id,
                            expected_state_rev,
                            prompt,
                        } if is_human => {
                            let rev_ok = if *expected_state_rev == 0 {
                                true
                            } else if let Ok(actor) = sessions_c.get_actor(session_id)
                                && let Ok(summary) = actor.summary().await
                            {
                                summary.state_rev == *expected_state_rev
                            } else {
                                false
                            };
                            if rev_ok {
                                ecosystem_c
                                    .auto_queue_submit_if_busy(
                                        &sessions_c,
                                        session_id,
                                        command_id,
                                        prompt,
                                    )
                                    .await
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };

                    let resp = if let Some(queued) = auto_queued {
                        submitted_turn = None;
                        queued
                    } else {
                        match tokio::time::timeout(RPC_HANDLER_TIMEOUT, async {
                            if let Some(eco_resp) = ecosystem_c
                                .handle_client_request(
                                    &sessions_c,
                                    effective_origin,
                                    &client_label_c,
                                    e2e_token_c.as_deref(),
                                    &req,
                                )
                                .await
                            {
                                eco_resp
                            } else {
                                sessions_c
                                    .handle_client_request(
                                        effective_origin,
                                        peer_pid,
                                        &client_label_c,
                                        req,
                                    )
                                    .await
                            }
                        })
                        .await
                        {
                            Ok(r) => r,
                            Err(_) => ServerResponse::Error {
                                code: "ERR_RPC_TIMEOUT".into(),
                                message: format!(
                                    "ControlRpc handler timed out after {}s",
                                    RPC_HANDLER_TIMEOUT.as_secs()
                                ),
                            },
                        }
                    };

                    if let Ok(resp_vec) = serde_json::to_vec(&resp) {
                        let _ = tx_ctrl_c
                            .send(WireFrame {
                                tag: FrameTag::ControlRpc,
                                channel_id,
                                payload: Bytes::from(resp_vec),
                            })
                            .await;
                    }

                    // After SubmitPrompt commits cleanly, drive live turn streaming + TurnCompleted!
                    if let Some((sid, prompt_text)) = submitted_turn
                        && matches!(resp, ServerResponse::CommandApplied { .. })
                    {
                        ecosystem_c.spawn_turn_execution(
                            sessions_c.clone(),
                            memory_c.clone(),
                            sid,
                            prompt_text,
                        );
                    }

                    // Wire forwarders ONLY AFTER authorization & successful response!
                    if let Some((sid, cursor)) = attach_target {
                        if is_human && matches!(resp, ServerResponse::Attached { .. }) {
                            let mut fwds = forwarders_c.lock().await;
                            ensure_session_forwarders(
                                &sid,
                                Some(cursor),
                                true,
                                &sessions_c,
                                &mut fwds,
                                &tx_sem_c,
                                &tx_tok_c,
                                &tx_pty_c,
                            )
                            .await;
                        }
                    } else {
                        match &resp {
                            ServerResponse::SessionCreated { summary }
                            | ServerResponse::SessionForked { summary, .. }
                                if is_human =>
                            {
                                let mut fwds = forwarders_c.lock().await;
                                ensure_session_forwarders(
                                    &summary.session_id,
                                    None,
                                    false,
                                    &sessions_c,
                                    &mut fwds,
                                    &tx_sem_c,
                                    &tx_tok_c,
                                    &tx_pty_c,
                                )
                                .await;
                            }
                            ServerResponse::SessionPtySpawned { session_id, .. } if is_human => {
                                let mut fwds = forwarders_c.lock().await;
                                ensure_session_forwarders(
                                    session_id,
                                    None,
                                    false,
                                    &sessions_c,
                                    &mut fwds,
                                    &tx_sem_c,
                                    &tx_tok_c,
                                    &tx_pty_c,
                                )
                                .await;
                            }
                            ServerResponse::CommandApplied { .. } => {
                                if let Some(sid) = deleted_target {
                                    forwarders_c.lock().await.detach_session(&sid);
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }
        }

        // Prevent long-lived connections from retaining up to 16 MiB capacity after a large frame.
        if read_buf.is_empty() && read_buf.capacity() > 64 * 1024 {
            read_buf = BytesMut::with_capacity(8192);
        }

        let n = reader.read_buf(&mut read_buf).await?;
        if n == 0 {
            break;
        }
    }

    forwarders.lock().await.detach_all();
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

/// Ensures the current UDS connection has active `SemanticEvent` + hot-stream (`PtyStream` /
/// `TokenDelta`) forwarder tasks strictly for `sid`, detaching any prior session's forwarders
/// so switching sessions never leaks tasks or bleeds PTY frames across sessions.
#[allow(clippy::too_many_arguments)]
async fn ensure_session_forwarders(
    sid: &nexus_types::SessionId,
    catchup_cursor: Option<nexus_protocol::AttachCursor>,
    replace_existing: bool,
    sessions: &SessionManager,
    fwds: &mut ConnectionForwarders,
    tx_sem: &mpsc::Sender<WireFrame>,
    tx_tok: &mpsc::Sender<WireFrame>,
    tx_pty: &mpsc::Sender<WireFrame>,
) {
    // Always detach forwarders for any OTHER session to prevent cross-session PTY bleed!
    fwds.detach_other_sessions(sid);

    if !replace_existing && fwds.attached_forwarders.contains_key(sid) {
        fwds.attached_session_id = Some(sid.clone());
        return;
    }
    let Ok(actor) = sessions.get_actor(sid) else {
        return;
    };
    fwds.attached_session_id = Some(sid.clone());
    if let Some(prev_list) = fwds.attached_forwarders.remove(sid) {
        for prev in prev_list {
            prev.abort();
        }
    }

    // Subscribe BEFORE fetching hot catch-up so zero chunks can fall in the gap.
    let mut sem_rx = actor.subscribe_semantic();
    let mut hot_rx = actor.subscribe_hot();
    let hot_catch_up = match catchup_cursor {
        Some(cursor) => actor.attach(cursor).await.ok().map(|snap| snap.hot_catch_up),
        None => None,
    };

    let tx_sem_clone = tx_sem.clone();
    let tx_sem_hot = tx_sem.clone();
    let tx_tok_clone = tx_tok.clone();
    let tx_pty_clone = tx_pty.clone();
    let catchup_tok = tx_tok.clone();
    let catchup_pty = tx_pty.clone();
    let sid_for_sem = sid.clone();
    let sid_for_hot = sid.clone();

    let fwd_sem = tokio::spawn(async move {
        loop {
            let ev = match sem_rx.recv().await {
                Ok(ev) => ev,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(session_id = %sid_for_sem, skipped, "semantic event forwarder lagged");
                    let lag_ev = nexus_protocol::SemanticEvent {
                        session_id: sid_for_sem.clone(),
                        ledger_seq: 0,
                        state_rev: 0,
                        payload: nexus_protocol::SemanticEventPayload::StreamLagged { skipped },
                    };
                    if let Ok(vec) = serde_json::to_vec(&lag_ev)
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
                    continue;
                }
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
        let mut last_catchup_seq = 0u64;
        if let Some(catchup) = hot_catch_up {
            last_catchup_seq = catchup.last_stream_seq;
            if let Some(vt_bytes) = catchup.vt_ansi_snapshot {
                if catchup_pty
                    .send(WireFrame {
                        tag: FrameTag::PtyStream,
                        channel_id: 0,
                        payload: Bytes::from(vt_bytes),
                    })
                    .await
                    .is_err()
                {
                    return;
                }
            } else {
                for chunk in catchup.chunks {
                    let lane = match chunk.tag {
                        FrameTag::TokenDelta => &catchup_tok,
                        _ => &catchup_pty,
                    };
                    if lane.send(chunk.to_wire_frame()).await.is_err() {
                        return;
                    }
                }
            }
        }
        loop {
            match hot_rx.recv().await {
                Ok(chunk) => {
                    if chunk.stream_seq <= last_catchup_seq {
                        continue;
                    }
                    let target = match chunk.tag {
                        FrameTag::TokenDelta => &tx_tok_clone,
                        _ => &tx_pty_clone,
                    };
                    if target.send(chunk.to_wire_frame()).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(session_id = %sid_for_hot, skipped, "hot stream forwarder lagged");
                    let lag_ev = nexus_protocol::SemanticEvent {
                        session_id: sid_for_hot.clone(),
                        ledger_seq: 0,
                        state_rev: 0,
                        payload: nexus_protocol::SemanticEventPayload::StreamLagged { skipped },
                    };
                    if let Ok(vec) = serde_json::to_vec(&lag_ev)
                        && tx_sem_hot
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
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    fwds.attached_forwarders
        .insert(sid.clone(), vec![fwd_sem, fwd_hot]);
}

#[cfg(test)]
mod lifecycle_and_pty_wire_tests {
    use super::*;
    use nexus_protocol::ClientKind;
    use nexus_types::{CommandId, ProjectId};
    use nexus_vault::InMemoryKeyProvider;
    use std::process::Command as StdCommand;
    use std::time::Duration;
    use tempfile::TempDir;

    async fn send_rpc_on_uds(
        stream: &mut UnixStream,
        read_buf: &mut BytesMut,
        channel_id: u32,
        req: &ClientRequest,
        pty_out: &mut Vec<u8>,
    ) -> ServerResponse {
        let frame = WireFrame {
            tag: FrameTag::ControlRpc,
            channel_id,
            payload: Bytes::from(serde_json::to_vec(req).unwrap()),
        };
        stream.write_all(&frame.encode().unwrap()).await.unwrap();
        let mut scratch = [0u8; 8192];
        loop {
            while let Some(f) = WireFrame::try_decode(read_buf).unwrap() {
                match f.tag {
                    FrameTag::ControlRpc if f.channel_id == channel_id => {
                        return serde_json::from_slice(&f.payload).unwrap();
                    }
                    FrameTag::PtyStream => {
                        pty_out.extend_from_slice(&f.payload);
                    }
                    _ => {}
                }
            }
            let n = stream.read(&mut scratch).await.unwrap();
            assert!(n > 0, "UDS connection closed unexpectedly");
            read_buf.extend_from_slice(&scratch[..n]);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn b2_uds_create_and_spawn_pty_forwards_pty_stream_without_attach() {
        let data_dir = TempDir::new().unwrap();
        let sock_dir = TempDir::new_in("/tmp").unwrap();
        let mut cfg = DaemonConfig::new(data_dir.path(), sock_dir.path());
        cfg.enforce_apfs = false;
        let ui_sock = cfg.ui_socket_path();

        let daemon = NexusDaemon::boot(
            cfg,
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let shutdown = daemon.shutdown_handle();
        let server_task = tokio::spawn(async move {
            let _ = daemon.run().await;
        });

        let mut stream = UnixStream::connect(&ui_sock).await.unwrap();
        let mut read_buf = BytesMut::with_capacity(8192);
        let mut pty_out = Vec::new();

        let hello = send_rpc_on_uds(
            &mut stream,
            &mut read_buf,
            1,
            &ClientRequest::Hello {
                protocol_version: nexus_types::PROTOCOL_VERSION,
                client_kind: ClientKind::MacOsDesktop,
                client_version: "0.1.0-test".into(),
            },
            &mut pty_out,
        )
        .await;
        assert!(matches!(hello, ServerResponse::HelloAck { .. }));

        // CreateSession WITHOUT calling AttachSession afterwards
        let created = send_rpc_on_uds(
            &mut stream,
            &mut read_buf,
            2,
            &ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "B2 PTY Wire Proof".into(),
                workspace_root: Some(data_dir.path().to_path_buf()),
                permission_mode: None,
            },
            &mut pty_out,
        )
        .await;
        let session_id = match created {
            ServerResponse::SessionCreated { summary } => summary.session_id,
            other => panic!("expected SessionCreated, got {other:?}"),
        };

        let spawned = send_rpc_on_uds(
            &mut stream,
            &mut read_buf,
            3,
            &ClientRequest::SpawnSessionPty {
                session_id: session_id.clone(),
            },
            &mut pty_out,
        )
        .await;
        let pty_id = match spawned {
            ServerResponse::SessionPtySpawned { pty_id, .. } => pty_id,
            other => panic!("expected SessionPtySpawned, got {other:?}"),
        };

        let written = send_rpc_on_uds(
            &mut stream,
            &mut read_buf,
            4,
            &ClientRequest::WriteSessionPtyStdin {
                session_id: session_id.clone(),
                pty_id,
                data: "printf 'B2_UDS_PTY_ECHO_PROOF\\n'\r".into(),
            },
            &mut pty_out,
        )
        .await;
        assert!(matches!(written, ServerResponse::CommandApplied { .. }));

        tokio::time::timeout(Duration::from_secs(4), async {
            let mut scratch = [0u8; 8192];
            while !String::from_utf8_lossy(&pty_out).contains("B2_UDS_PTY_ECHO_PROOF") {
                while let Some(f) = WireFrame::try_decode(&mut read_buf).unwrap() {
                    if f.tag == FrameTag::PtyStream {
                        pty_out.extend_from_slice(&f.payload);
                    }
                }
                if String::from_utf8_lossy(&pty_out).contains("B2_UDS_PTY_ECHO_PROOF") {
                    break;
                }
                let n = stream.read(&mut scratch).await.unwrap();
                assert!(n > 0, "UDS closed before PTY output arrived");
                read_buf.extend_from_slice(&scratch[..n]);
            }
        })
        .await
        .expect("PTY output must stream over live UDS without prior AttachSession");

        let _ = send_rpc_on_uds(
            &mut stream,
            &mut read_buf,
            5,
            &ClientRequest::CloseSessionPty { session_id, pty_id },
            &mut pty_out,
        )
        .await;
        let _ = shutdown.send(true);
        let _ = server_task.await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn session_lifecycle_and_git_worktree_rpcs_end_to_end() {
        let data_dir = TempDir::new().unwrap();
        let sock_dir = TempDir::new_in("/tmp").unwrap();
        let repo_dir = TempDir::new().unwrap();
        let wt_parent = TempDir::new().unwrap();

        let mut cfg = DaemonConfig::new(data_dir.path(), sock_dir.path());
        cfg.enforce_apfs = false;
        let daemon = NexusDaemon::boot(
            cfg,
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();

        let call = |req: ClientRequest| {
            let eco = daemon.ecosystem().clone();
            let sess = daemon.sessions().clone();
            async move {
                if let Some(r) = eco
                    .handle_client_request(
                        &sess,
                        CallerOrigin::VerifiedHumanSurface,
                        "test-human",
                        None,
                        &req,
                    )
                    .await
                {
                    r
                } else {
                    sess.handle_client_request(
                        CallerOrigin::VerifiedHumanSurface,
                        1,
                        "test-human",
                        req,
                    )
                    .await
                }
            }
        };

        // 1. Register two projects + section in project B
        let p_a = match call(ClientRequest::RegisterProject {
            command_id: CommandId::new(),
            name: "ProjA".into(),
            root_path: data_dir.path().to_string_lossy().into_owned(),
        })
        .await
        {
            ServerResponse::ProjectRegistered { project } => project,
            other => panic!("unexpected: {other:?}"),
        };
        let p_b = match call(ClientRequest::RegisterProject {
            command_id: CommandId::new(),
            name: "ProjB".into(),
            root_path: repo_dir.path().to_string_lossy().into_owned(),
        })
        .await
        {
            ServerResponse::ProjectRegistered { project } => project,
            other => panic!("unexpected: {other:?}"),
        };
        let sec_b = match call(ClientRequest::UpsertSection {
            command_id: CommandId::new(),
            section_id: None,
            project_id: p_b.project_id.clone(),
            name: "SecB".into(),
            sort_order: 1,
            collapsed: false,
        })
        .await
        {
            ServerResponse::SectionUpserted { section } => section,
            other => panic!("unexpected: {other:?}"),
        };

        // 2. Create session in ProjA, archive it, move it to ProjB + SecB, fork into ProjA
        let ses = match call(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: p_a.project_id.clone(),
            title: "Original".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        {
            ServerResponse::SessionCreated { summary } => summary,
            other => panic!("unexpected: {other:?}"),
        };

        assert!(matches!(
            call(ClientRequest::ArchiveSession {
                command_id: CommandId::new(),
                session_id: ses.session_id.clone(),
                archived: true,
            })
            .await,
            ServerResponse::CommandApplied { .. }
        ));
        let meta_after_archive = match call(ClientRequest::ListSessionMeta { project_id: None }).await {
            ServerResponse::SessionMetaList { items } => items
                .into_iter()
                .find(|m| m.session_id == ses.session_id)
                .unwrap(),
            other => panic!("unexpected: {other:?}"),
        };
        assert!(meta_after_archive.archived);

        assert!(matches!(
            call(ClientRequest::MoveSessionToSection {
                command_id: CommandId::new(),
                session_id: ses.session_id.clone(),
                section_id: Some(sec_b.section_id.clone()),
                pinned: Some(true),
                target_project_id: Some(p_b.project_id.clone()),
            })
            .await,
            ServerResponse::CommandApplied { .. }
        ));
        let moved_actor = daemon.sessions().get_actor(&ses.session_id).unwrap();
        assert_eq!(moved_actor.summary().await.unwrap().project_id, p_b.project_id);

        let (fork_sum, fork_meta) = match call(ClientRequest::ForkSession {
            command_id: CommandId::new(),
            parent_session_id: ses.session_id.clone(),
            at_ledger_seq: None,
            title: Some("Forked Into B".into()),
            target_project_id: Some(p_b.project_id.clone()),
            target_section_id: Some(sec_b.section_id.as_str().to_string()),
        })
        .await
        {
            ServerResponse::SessionForked { summary, meta } => (summary, meta),
            other => panic!("unexpected: {other:?}"),
        };
        assert_eq!(fork_sum.project_id, p_b.project_id);
        assert_eq!(fork_meta.section_id.as_ref(), Some(&sec_b.section_id));

        assert!(matches!(
            call(ClientRequest::DeleteSession {
                command_id: CommandId::new(),
                session_id: ses.session_id.clone(),
            })
            .await,
            ServerResponse::CommandApplied { .. }
        ));
        assert!(daemon.sessions().get_actor(&ses.session_id).is_err());
        assert!(daemon.storage().get_session(&ses.session_id).unwrap().is_none());

        // 3. Real Git & Worktree RPCs
        StdCommand::new("git").args(["init", "-b", "main"]).current_dir(repo_dir.path()).output().unwrap();
        StdCommand::new("git").args(["config", "user.name", "Nexus Test"]).current_dir(repo_dir.path()).output().unwrap();
        StdCommand::new("git").args(["config", "user.email", "test@nexus.local"]).current_dir(repo_dir.path()).output().unwrap();
        fs::write(repo_dir.path().join("README.md"), "# init\n").unwrap();

        assert!(matches!(
            call(ClientRequest::GitStageAndCommit {
                command_id: CommandId::new(),
                workspace_root: repo_dir.path().to_path_buf(),
                paths: vec!["README.md".into()],
                message: "initial commit".into(),
            })
            .await,
            ServerResponse::CommandApplied { .. }
        ));

        fs::write(repo_dir.path().join("dirty.txt"), "hello\n").unwrap();
        let st = match call(ClientRequest::GitStatus {
            workspace_root: repo_dir.path().to_path_buf(),
        })
        .await
        {
            ServerResponse::GitStatusResult { status } => status,
            other => panic!("expected GitStatusResult, got {other:?}"),
        };
        assert!(st.is_git_repo);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert!(st.is_dirty);
        assert_eq!(st.untracked_count, 1);
        assert!(st.branches.iter().any(|b| b.name == "main" && b.is_current));
        assert_eq!(st.worktrees.len(), 1);
        assert!(st.worktrees[0].is_main);

        assert!(matches!(
            call(ClientRequest::GitCheckoutBranch {
                command_id: CommandId::new(),
                workspace_root: repo_dir.path().to_path_buf(),
                branch: "feat/demo".into(),
                create: true,
            })
            .await,
            ServerResponse::CommandApplied { .. }
        ));

        let wt_path = wt_parent.path().join("wt-sub");
        assert!(matches!(
            call(ClientRequest::GitCreateWorktree {
                command_id: CommandId::new(),
                workspace_root: repo_dir.path().to_path_buf(),
                worktree_path: wt_path.clone(),
                branch: "feat/wt".into(),
                base_ref: Some("main".into()),
            })
            .await,
            ServerResponse::CommandApplied { .. }
        ));

        let st2 = match call(ClientRequest::GitStatus {
            workspace_root: repo_dir.path().to_path_buf(),
        })
        .await
        {
            ServerResponse::GitStatusResult { status } => status,
            other => panic!("unexpected: {other:?}"),
        };
        assert_eq!(st2.branch.as_deref(), Some("feat/demo"));
        assert_eq!(st2.worktrees.len(), 2);

        assert!(matches!(
            call(ClientRequest::GitRemoveWorktree {
                command_id: CommandId::new(),
                workspace_root: repo_dir.path().to_path_buf(),
                worktree_path: wt_path,
                force: true,
            })
            .await,
            ServerResponse::CommandApplied { .. }
        ));
    }

    #[test]
    fn v021_cold_config_tilde_expansion_and_env_propagation() {
        let home = std::env::var("HOME").expect("HOME must be set on macOS/Unix");
        let expanded_dir = expand_cold_path("~/.nexus/run").expect("expand ~/ socket_dir");
        assert_eq!(expanded_dir, PathBuf::from(&home).join(".nexus/run"));
        let expanded_pty =
            expand_cold_path("~/.nexus/pty-shim.sock").expect("expand ~/ pty_shim_socket");
        assert_eq!(
            expanded_pty,
            PathBuf::from(&home).join(".nexus/pty-shim.sock")
        );
        assert!(expand_cold_path("~otheruser/run").is_err());

        let cold = DaemonColdConfig {
            otlp_endpoint: Some("http://127.0.0.1:4318".into()),
            proxy_url: Some("http://127.0.0.1:7890".into()),
            enforce_apfs: false,
            socket_dir: expanded_dir,
            pty_shim_socket: Some(expanded_pty),
        };
        let prev_otel = std::env::var_os("OTEL_EXPORTER_OTLP_ENDPOINT");
        let prev_nexus_otlp = std::env::var_os("NEXUS_OTLP_ENDPOINT");
        let prev_https = std::env::var_os("HTTPS_PROXY");
        let prev_https_l = std::env::var_os("https_proxy");
        let prev_http = std::env::var_os("HTTP_PROXY");
        let prev_http_l = std::env::var_os("http_proxy");
        {
            let _guard = COLD_ENV_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            unsafe {
                std::env::remove_var("OTEL_EXPORTER_OTLP_ENDPOINT");
                std::env::remove_var("NEXUS_OTLP_ENDPOINT");
                std::env::remove_var("HTTPS_PROXY");
                std::env::remove_var("https_proxy");
                std::env::remove_var("HTTP_PROXY");
                std::env::remove_var("http_proxy");
            }
        }
        propagate_cold_config_env(&cold);
        assert_eq!(
            std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT").ok().as_deref(),
            Some("http://127.0.0.1:4318")
        );
        assert_eq!(
            std::env::var("NEXUS_OTLP_ENDPOINT").ok().as_deref(),
            Some("http://127.0.0.1:4318")
        );
        assert_eq!(
            std::env::var("HTTPS_PROXY").ok().as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            std::env::var("HTTP_PROXY").ok().as_deref(),
            Some("http://127.0.0.1:7890")
        );
        // Restore prior env cleanly so other tests in this process are unaffected
        {
            let _guard = COLD_ENV_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for (k, prev) in [
                ("OTEL_EXPORTER_OTLP_ENDPOINT", prev_otel),
                ("NEXUS_OTLP_ENDPOINT", prev_nexus_otlp),
                ("HTTPS_PROXY", prev_https),
                ("https_proxy", prev_https_l),
                ("HTTP_PROXY", prev_http),
                ("http_proxy", prev_http_l),
            ] {
                unsafe {
                    match prev {
                        Some(v) => std::env::set_var(k, v),
                        None => std::env::remove_var(k),
                    }
                }
            }
        }
    }
}

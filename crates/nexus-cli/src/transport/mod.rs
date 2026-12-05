//! Unified `nexus-protocol` thin client supporting both real Unix Domain Sockets
//! (`nexusd-ui.sock`) and in-memory `LoopbackDaemon` (`--loopback`).

pub mod framing;
pub mod loopback_bridge;
pub mod spawner;
pub mod uds;

use nexus_protocol::{
    AttachCursor, ClientKind, ClientRequest, LoopbackDaemon, ProtocolError, ServerResponse,
};
use nexus_types::{PROTOCOL_VERSION, SessionId};
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::broadcast;

pub use framing::{
    ClientStreamItem, ConnectionStatus, PtyStreamEvent, SubAgentCapsule, TelemetrySnapshot,
    TokenDeltaEvent, TokenLane,
};
pub use loopback_bridge::{LoopbackTransportClient, LoopbackUdsServer, seed_loopback_showcase};
pub use spawner::{
    FsHealthReport, SpawnOptions, default_agent_socket_path, default_app_support_dir,
    default_ui_socket_path, ensure_daemon_and_connect, inspect_filesystem, startup_lock_path_for,
};
pub use uds::{UdsClientConfig, UdsTransportClient};

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("socket unavailable at {path}: {hint}")]
    SocketUnavailable { path: String, hint: String },
    #[error("failed to spawn nexusd ({bin}): {source}")]
    DaemonSpawnFailed {
        bin: String,
        source: std::io::Error,
    },
    #[error("timed out after {waited_ms}ms waiting for nexusd socket at {path}")]
    StartupTimeout { path: String, waited_ms: u64 },
    #[error("protocol version mismatch: client v{client} vs server v{server}")]
    ProtocolMismatch { client: u32, server: u32 },
    #[error("server error [{code}]: {message}")]
    ServerError { code: String, message: String },
    #[error("unexpected server response: {0}")]
    UnexpectedResponse(String),
    #[error("RPC timed out after {0}ms")]
    RpcTimeout(u64),
    #[error("transport disconnected: {0}")]
    Disconnected(String),
}

#[derive(Debug, Clone)]
pub struct ConnectConfig {
    pub loopback: bool,
    pub socket_path: PathBuf,
    pub client_kind: ClientKind,
    pub auto_spawn: bool,
}

impl Default for ConnectConfig {
    fn default() -> Self {
        Self {
            loopback: false,
            socket_path: default_ui_socket_path(),
            client_kind: ClientKind::CliHeadless,
            auto_spawn: true,
        }
    }
}

#[derive(Clone)]
pub enum NexusClient {
    Uds(UdsTransportClient),
    Loopback(LoopbackTransportClient),
}

impl NexusClient {
    pub async fn connect(cfg: ConnectConfig) -> Result<Self, TransportError> {
        if cfg.loopback {
            let daemon = Arc::new(LoopbackDaemon::new());
            Self::from_loopback(daemon, cfg.client_kind).await
        } else {
            let uds_cfg = UdsClientConfig {
                socket_path: cfg.socket_path,
                client_kind: cfg.client_kind,
                client_label: match cfg.client_kind {
                    ClientKind::CliTui => "nexus-cli".to_string(),
                    ClientKind::CliHeadless => "nexus-cli-headless".to_string(),
                    ClientKind::MacOsDesktop => "Nexus.app".to_string(),
                    ClientKind::E2eHarness => "nexus-e2e".to_string(),
                    ClientKind::ExternalMcp => "nexus-mcp-external".to_string(),
                },
                spawn: SpawnOptions {
                    auto_spawn: cfg.auto_spawn,
                    ..SpawnOptions::default()
                },
                ..UdsClientConfig::default()
            };
            Ok(Self::Uds(UdsTransportClient::connect(uds_cfg).await?))
        }
    }

    pub async fn from_loopback(
        daemon: Arc<LoopbackDaemon>,
        client_kind: ClientKind,
    ) -> Result<Self, TransportError> {
        let label = match client_kind {
            ClientKind::CliTui => "nexus-cli",
            ClientKind::CliHeadless => "nexus-cli-headless",
            ClientKind::MacOsDesktop => "Nexus.app",
            ClientKind::E2eHarness => "nexus-e2e",
            ClientKind::ExternalMcp => "nexus-mcp-external",
        };
        let client = LoopbackTransportClient::new(daemon, label);
        let _ = client
            .request(ClientRequest::Hello {
                protocol_version: PROTOCOL_VERSION,
                client_kind,
                client_version: env!("CARGO_PKG_VERSION").to_string(),
            })
            .await?;
        Ok(Self::Loopback(client))
    }

    pub fn is_loopback(&self) -> bool {
        matches!(self, Self::Loopback(_))
    }

    pub fn as_loopback(&self) -> Option<&LoopbackTransportClient> {
        match self {
            Self::Loopback(c) => Some(c),
            Self::Uds(_) => None,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ClientStreamItem> {
        match self {
            Self::Uds(c) => c.subscribe(),
            Self::Loopback(c) => c.subscribe(),
        }
    }

    pub fn connection_status(&self) -> ConnectionStatus {
        match self {
            Self::Uds(c) => c.status(),
            Self::Loopback(_) => ConnectionStatus::Connected {
                mode: "loopback".to_string(),
                daemon_boot_id: "in-memory-loopback".to_string(),
                daemon_version: env!("CARGO_PKG_VERSION").to_string(),
                catchup_events: 0,
            },
        }
    }

    pub async fn cursor_snapshot(&self) -> (Option<SessionId>, AttachCursor, u64) {
        match self {
            Self::Uds(c) => c.cursor_snapshot().await,
            Self::Loopback(c) => c.cursor_snapshot().await,
        }
    }

    pub async fn request(&self, req: ClientRequest) -> Result<ServerResponse, TransportError> {
        match self {
            Self::Uds(c) => c.request(req).await,
            Self::Loopback(c) => c.request(req).await,
        }
    }

    pub async fn send_pty_stdin(
        &self,
        channel_id: u32,
        bytes: impl Into<bytes::Bytes>,
    ) -> Result<(), TransportError> {
        match self {
            Self::Uds(c) => c.send_pty_stdin(channel_id, bytes).await,
            Self::Loopback(c) => c.send_pty_stdin(channel_id, bytes).await,
        }
    }

    pub async fn shutdown(&self) {
        if let Self::Uds(c) = self {
            c.shutdown().await;
        }
    }
}

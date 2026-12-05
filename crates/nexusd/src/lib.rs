//! `nexusd`: Unified Rust daemon driving both `nexus-cli` (`T3`) and `Nexus.app` macOS Desktop (`T4`).

pub mod client;
pub mod ecosystem;
pub(crate) mod external_mcp;
pub(crate) mod kernel;
pub mod lock;
pub mod server;

pub use client::NexusUdsClient;
pub use ecosystem::NexusEcosystemHub;
#[cfg(target_os = "macos")]
pub use lock::enable_macos_pt_deny_attach;
pub use lock::SingleInstanceLock;
pub use server::{DaemonColdConfig, DaemonConfig, InheritedListeners, NexusDaemon};
#[doc(hidden)]
pub use kernel::v4_scheduler::SchedulerLoopGuard;

use nexus_memory::MemoryError;
use nexus_policy::PolicyError;
use nexus_session::SessionError;
use nexus_storage::StorageError;
use nexus_vault::VaultError;
use thiserror::Error;

pub const CRATE_NAME: &str = "nexusd";

#[derive(Debug, Error)]
pub enum NexusdError {
    #[error("nexusd is already running (lock held at {lock_path})")]
    AlreadyRunning { lock_path: String },

    #[error("Unix socket path '{path}' ({len} bytes) exceeds macOS SUN_LEN limit ({max} bytes)")]
    SocketPathTooLong {
        path: String,
        len: usize,
        max: usize,
    },

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("vault error: {0}")]
    Vault(#[from] VaultError),

    #[error("policy error: {0}")]
    Policy(#[from] PolicyError),

    #[error("storage error: {0}")]
    Storage(#[from] StorageError),

    #[error("memory error: {0}")]
    Memory(#[from] MemoryError),

    #[error("session error: {0}")]
    Session(#[from] SessionError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Serde(#[from] serde_json::Error),
}

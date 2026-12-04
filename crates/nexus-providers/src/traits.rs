//! Core provider traits (`ModelProvider`, `SubscriptionConnector`, `SecretEnvelopeResolver`)
//! and structured error taxonomy (`ProviderError`) for `nexusd` M2 integration.

use crate::ir::{CanonicalRequest, CanonicalStreamChunk};
use async_trait::async_trait;
use futures_util::Stream;
use nexus_types::ModelRole;
use parking_lot::RwLock;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::pin::Pin;
use thiserror::Error;
use zeroize::Zeroizing;

/// Track A (direct HTTP API with metered/local keys) vs Track B (compliant subscription connector).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderTrack {
    TrackADirectHttp,
    TrackBSubscriptionConnector,
}

/// Network locality classification enforced by `offline_local_only` hard privacy locks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderLocality {
    RemoteCloud,
    LocalLoopback,
}

/// Compliant Track B official subscription bridge kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionKind {
    CodexAppServerPkce,
    ClaudeOfficialAcp,
}

impl SubscriptionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CodexAppServerPkce => "codex_app_server_pkce",
            Self::ClaudeOfficialAcp => "claude_official_acp",
        }
    }
}

/// Short-lived OAuth PKCE / official CLI session lease coordinated by `SingleflightRefreshGroup`.
/// Never prints raw bearer tokens in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthLease {
    pub account_fingerprint: String,
    pub session_handle: Zeroizing<String>,
    pub expires_at_epoch_ms: u64,
    pub generation: u64,
}

impl fmt::Debug for AuthLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthLease")
            .field("account_fingerprint", &self.account_fingerprint)
            .field("session_handle", &"[REDACTED]")
            .field("expires_at_epoch_ms", &self.expires_at_epoch_ms)
            .field("generation", &self.generation)
            .finish()
    }
}

/// Unified provider & routing error taxonomy.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "error_kind", rename_all = "snake_case")]
pub enum ProviderError {
    #[error("rate limited (retry_after_ms={retry_after_ms:?}): {message}")]
    RateLimited {
        retry_after_ms: Option<u64>,
        message: String,
    },
    #[error("upstream HTTP {status}: {message}")]
    Upstream5xx {
        status: u16,
        message: String,
    },
    #[error("first token timed out after {timeout_ms}ms")]
    FirstTokenTimeout {
        timeout_ms: u64,
    },
    #[error("offline_local_only privacy lock rejected remote cloud provider '{provider_id}' ({endpoint})")]
    OfflinePrivacyLockViolation {
        provider_id: String,
        endpoint: String,
    },
    #[error("local inference endpoint must strictly bind to loopback (127.0.0.1, ::1, or localhost): '{endpoint}'")]
    NonLoopbackLocalEndpoint {
        endpoint: String,
    },
    #[error("duplicate subscription account snapshot '{fingerprint}' already mounted by connector '{existing_connector_id}'")]
    DuplicateSubscriptionSnapshot {
        fingerprint: String,
        existing_connector_id: String,
    },
    #[error("authentication or token refresh failed: {0}")]
    AuthRefreshFailed(String),
    #[error("provider wire protocol error: {0}")]
    Protocol(String),
    #[error("provider transport error: {0}")]
    Transport(String),
    #[error("no healthy provider available for model role {role:?}")]
    NoHealthyProviderForRole {
        role: ModelRole,
    },
}

impl ProviderError {
    /// Returns `true` when an error occurring prior to content emission should put the node
    /// into `SinkState` exponential backoff and fail over to the next candidate in the pool.
    pub fn should_sink_and_failover(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. }
                | Self::Upstream5xx { .. }
                | Self::FirstTokenTimeout { .. }
                | Self::Transport(_)
        )
    }
}

/// Boxed `Send` stream of [`CanonicalStreamChunk`] items returned by every provider.
pub type ProviderStream =
    Pin<Box<dyn Stream<Item = Result<CanonicalStreamChunk, ProviderError>> + Send>>;

/// Clean M2 seam for `nexus-vault` envelope decryption at HTTPS request time without keeping
/// plaintext API keys in provider configuration structs at rest.
#[async_trait]
pub trait SecretEnvelopeResolver: Send + Sync {
    async fn resolve_secret(&self, cred_id: &str) -> Result<Zeroizing<String>, ProviderError>;
}

/// Thread-safe zeroizing secret resolver for local tests and M2 bootstrap harnesses.
#[derive(Default)]
pub struct InMemorySecretResolver {
    secrets: RwLock<BTreeMap<String, Zeroizing<String>>>,
}

impl InMemorySecretResolver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, cred_id: impl Into<String>, secret: impl Into<String>) {
        self.secrets
            .write()
            .insert(cred_id.into(), Zeroizing::new(secret.into()));
    }
}

#[async_trait]
impl SecretEnvelopeResolver for InMemorySecretResolver {
    async fn resolve_secret(&self, cred_id: &str) -> Result<Zeroizing<String>, ProviderError> {
        self.secrets
            .read()
            .get(cred_id)
            .cloned()
            .ok_or_else(|| {
                ProviderError::AuthRefreshFailed(format!("missing secret envelope for '{cred_id}'"))
            })
    }
}

/// Unified async model provider interface across Track A HTTP drivers and Track B subscription adapters.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn id(&self) -> &str;
    fn model_id(&self) -> &str;
    fn model_family(&self) -> &str;
    fn track(&self) -> ProviderTrack;
    fn locality(&self) -> ProviderLocality;

    /// Endpoint identifier used for diagnostics and `OfflinePrivacyLockViolation` reporting.
    fn endpoint(&self) -> &str {
        ""
    }

    async fn stream_completion(&self, req: CanonicalRequest) -> Result<ProviderStream, ProviderError>;

    async fn health_probe(&self) -> Result<(), ProviderError>;
}

/// Compliant Track B subscription connector interface (`codex app-server` JSON-RPC / PKCE and
/// unmodified official `claude` CLI / ACP bridge).
#[async_trait]
pub trait SubscriptionConnector: Send + Sync {
    fn connector_id(&self) -> &str;
    fn subscription_kind(&self) -> SubscriptionKind;
    fn auth_fingerprint(&self) -> &str;
    async fn ensure_fresh_lease(&self) -> Result<AuthLease, ProviderError>;
    async fn stream_via_connector(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError>;
}

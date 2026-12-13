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
use std::sync::Arc;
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
    #[error("upstream HTTP {status} (retry after {retry_after_ms}ms): {message}")]
    UpstreamBackoff { status: u16, retry_after_ms: u64, message: String },
    #[error("provider quota exhausted: {0}")]
    QuotaExhausted(String),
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
    pub fn retry_after_ms(&self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after_ms, .. } => *retry_after_ms,
            Self::UpstreamBackoff { retry_after_ms, .. } => Some(*retry_after_ms),
            _ => None,
        }
    }

    pub(crate) fn candidate_rejected(&self) -> bool {
        matches!(self, Self::AuthRefreshFailed(_) | Self::QuotaExhausted(_))
    }

    /// Returns `true` when an error occurring prior to content emission should put the node
    /// into `SinkState` exponential backoff and fail over to the next candidate in the pool.
    pub fn should_sink_and_failover(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. }
                | Self::Upstream5xx { .. }
                | Self::UpstreamBackoff { .. }
                | Self::AuthRefreshFailed(_)
                | Self::QuotaExhausted(_)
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

/// Callback signature invoked by [`LayeredSecretResolver`] to unseal a secret from `NexusVault`
/// into a short-lived zeroizing buffer without holding plaintext at rest.
pub type SecretLookupFn = Arc<dyn Fn(&str) -> Option<Zeroizing<String>> + Send + Sync>;

/// Flexible layered secret resolver that queries an injected `NexusVault` callback first
/// (across canonical `cred_id`, `providers.<vendor>.api_key`, and `<vendor>.api_key` aliases)
/// and cleanly falls back to standard provider environment variables (`OPENAI_API_KEY`,
/// `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `GOOGLE_API_KEY`, `DEEPSEEK_API_KEY`,
/// `OPENROUTER_API_KEY`, `MAGPIE_API_KEY`).
#[derive(Clone)]
pub struct LayeredSecretResolver {
    callback: Option<SecretLookupFn>,
    env_override: Option<SecretLookupFn>,
    allow_env_fallback: bool,
}

/// Ergonomic alias for [`LayeredSecretResolver`].
pub type FnSecretResolver = LayeredSecretResolver;

/// Ergonomic alias for [`LayeredSecretResolver`].
pub type EnvAndCallbackSecretResolver = LayeredSecretResolver;

impl Default for LayeredSecretResolver {
    fn default() -> Self {
        Self::env_only()
    }
}

impl LayeredSecretResolver {
    pub fn new(callback: SecretLookupFn) -> Self {
        Self {
            callback: Some(callback),
            env_override: None,
            allow_env_fallback: true,
        }
    }

    pub fn from_fn<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<Zeroizing<String>> + Send + Sync + 'static,
    {
        Self::new(Arc::new(lookup))
    }

    pub fn env_only() -> Self {
        Self {
            callback: None,
            env_override: None,
            allow_env_fallback: true,
        }
    }

    pub fn with_env_fallback(mut self, allow: bool) -> Self {
        self.allow_env_fallback = allow;
        self
    }

    /// Supplies a deterministic environment lookup closure (used in parallel unit tests to avoid
    /// mutating process-global environment variables).
    pub fn with_env_lookup<F>(mut self, env_lookup: F) -> Self
    where
        F: Fn(&str) -> Option<Zeroizing<String>> + Send + Sync + 'static,
    {
        self.env_override = Some(Arc::new(env_lookup));
        self
    }

    /// Expands `cred_id` into deduplicated Vault credential ID candidates in lookup priority order
    /// (exact `cred_id`, `<vendor>.api_key`, and `providers.<vendor>.api_key`).
    pub fn candidate_cred_ids(cred_id: &str) -> Vec<String> {
        let trimmed = cred_id.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(4);
        let push_unique = |list: &mut Vec<String>, item: String| {
            if !item.is_empty() && !list.iter().any(|existing| existing == &item) {
                list.push(item);
            }
        };

        push_unique(&mut out, trimmed.to_string());

        if let Some(vendor) = Self::canonical_vendor(trimmed) {
            push_unique(&mut out, format!("{vendor}.api_key"));
            push_unique(&mut out, format!("providers.{vendor}.api_key"));
            if vendor == "gemini" {
                push_unique(&mut out, "google.api_key".to_string());
                push_unique(&mut out, "providers.google.api_key".to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("providers.") {
            push_unique(&mut out, rest.to_string());
        } else if trimmed.ends_with(".api_key") {
            push_unique(&mut out, format!("providers.{trimmed}"));
        }

        out
    }

    /// Maps a `cred_id` (or vendor/env identifier) onto standard upstream environment variable names.
    pub fn env_var_candidates(cred_id: &str) -> &'static [&'static str] {
        match Self::canonical_vendor(cred_id) {
            Some("openai") => &["OPENAI_API_KEY"],
            Some("anthropic") => &["ANTHROPIC_API_KEY"],
            Some("gemini") => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
            Some("deepseek") => &["DEEPSEEK_API_KEY"],
            Some("openrouter") => &["OPENROUTER_API_KEY"],
            Some("magpie") => &["MAGPIE_API_KEY"],
            _ => &[],
        }
    }

    fn canonical_vendor(cred_id: &str) -> Option<&'static str> {
        let lower = cred_id.trim().to_ascii_lowercase();
        match lower.as_str() {
            "openai"
            | "openai.api_key"
            | "providers.openai.api_key"
            | "credentials.openai.api_key"
            | "openai_api_key" => Some("openai"),
            "anthropic"
            | "claude"
            | "anthropic.api_key"
            | "claude.api_key"
            | "providers.anthropic.api_key"
            | "providers.claude.api_key"
            | "credentials.anthropic.api_key"
            | "anthropic_api_key" => Some("anthropic"),
            "gemini"
            | "google"
            | "gemini.api_key"
            | "google.api_key"
            | "providers.gemini.api_key"
            | "providers.google.api_key"
            | "credentials.gemini.api_key"
            | "gemini_api_key"
            | "google_api_key" => Some("gemini"),
            "deepseek"
            | "deepseek.api_key"
            | "providers.deepseek.api_key"
            | "credentials.deepseek.api_key"
            | "deepseek_api_key" => Some("deepseek"),
            "openrouter"
            | "openrouter.api_key"
            | "providers.openrouter.api_key"
            | "credentials.openrouter.api_key"
            | "openrouter_api_key" => Some("openrouter"),
            "magpie"
            | "magpie.api_key"
            | "providers.magpie.api_key"
            | "credentials.magpie.api_key"
            | "magpie_api_key" => Some("magpie"),
            _ => None,
        }
    }

    fn lookup_env_var(&self, var_name: &str) -> Option<Zeroizing<String>> {
        if let Some(ref override_fn) = self.env_override {
            return override_fn(var_name).filter(|v| !v.trim().is_empty());
        }
        std::env::var(var_name)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(Zeroizing::new)
    }

    /// Synchronously probes the callback layer first and environment variable layer second,
    /// returning `Some(Zeroizing<String>)` when a non-empty credential is available.
    pub fn probe_secret(&self, cred_id: &str) -> Option<Zeroizing<String>> {
        if let Some(ref cb) = self.callback {
            for candidate in Self::candidate_cred_ids(cred_id) {
                if let Some(secret) = cb(&candidate)
                    && !secret.trim().is_empty()
                {
                    return Some(secret);
                }
            }
        }

        if self.allow_env_fallback {
            for &env_name in Self::env_var_candidates(cred_id) {
                if let Some(secret) = self.lookup_env_var(env_name) {
                    return Some(secret);
                }
            }
            let raw = cred_id.trim();
            if !raw.is_empty()
                && raw
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && let Some(secret) = self.lookup_env_var(raw)
            {
                return Some(secret);
            }
        }

        None
    }
}

#[async_trait]
impl SecretEnvelopeResolver for LayeredSecretResolver {
    async fn resolve_secret(&self, cred_id: &str) -> Result<Zeroizing<String>, ProviderError> {
        self.probe_secret(cred_id).ok_or_else(|| {
            ProviderError::AuthRefreshFailed(format!(
                "missing secret envelope or environment variable for '{cred_id}'"
            ))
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

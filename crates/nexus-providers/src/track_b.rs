//! Track B Compliant Subscription Connectors, `SingleflightRefreshGroup`, and
//! `DuplicateAuthSnapshotRegistry`.
//!
//! ### Compliance Architecture
//! - **Codex App-Server Connector (`CodexAppServerConnector`)**: communicates strictly via the
//!   compliant `codex app-server` JSON-RPC 2.0 / standard OAuth PKCE transport seam.
//! - **Claude Official ACP Connector (`ClaudeOfficialAcpConnector`)**: communicates strictly via
//!   the unmodified official `claude` CLI / Agent Client Protocol (ACP) bridge and explicitly
//!   forbids any spoofed browser or private first-party HTTP headers.

use crate::ir::{CanonicalRequest, CanonicalStreamChunk};
use crate::traits::{
    AuthLease, ModelProvider, ProviderError, ProviderLocality, ProviderStream, ProviderTrack,
    SubscriptionConnector, SubscriptionKind,
};
use async_trait::async_trait;
use futures_util::Stream;
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ============================================================================
// 1. `SingleflightRefreshGroup`
// ============================================================================

struct InflightCall {
    tx: watch::Sender<Option<Result<AuthLease, ProviderError>>>,
    rx: watch::Receiver<Option<Result<AuthLease, ProviderError>>>,
}

#[derive(Default)]
struct SingleflightState {
    leases: HashMap<String, AuthLease>,
    inflight: HashMap<String, Arc<InflightCall>>,
}

struct DetachedLeaderCleanupGuard {
    state: Arc<Mutex<SingleflightState>>,
    key: String,
    call: Arc<InflightCall>,
    completed: bool,
}

impl Drop for DetachedLeaderCleanupGuard {
    fn drop(&mut self) {
        if !self.completed {
            let mut state = self.state.lock();
            if state
                .inflight
                .get(&self.key)
                .is_some_and(|current| Arc::ptr_eq(current, &self.call))
            {
                state.inflight.remove(&self.key);
            }
            let _ = self.call.tx.send(Some(Err(ProviderError::AuthRefreshFailed(
                "singleflight refresh background task aborted".to_string(),
            ))));
        }
    }
}

/// Coalesces concurrent OAuth / CLI session refreshes per `account_fingerprint` so that when `N`
/// concurrent tasks encounter an expired lease simultaneously, **strictly 1** upstream refresh
/// executes while the remaining `N - 1` tasks await the shared outcome—eliminating OAuth
/// `refresh_token_reused` token family revocations.
#[derive(Clone, Default)]
pub struct SingleflightRefreshGroup {
    state: Arc<Mutex<SingleflightState>>,
}

impl SingleflightRefreshGroup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-populates or updates a lease in the freshness cache (e.g. initial bootstrap or tests).
    pub fn seed_lease(&self, lease: AuthLease) {
        self.state
            .lock()
            .leases
            .insert(lease.account_fingerprint.clone(), lease);
    }

    /// Evicts a cached lease so the next request forces a singleflight refresh.
    pub fn invalidate(&self, account_fingerprint: &str) {
        self.state.lock().leases.remove(account_fingerprint);
    }

    /// Inspects the currently cached lease for `account_fingerprint`, if any.
    pub fn cached_lease(&self, account_fingerprint: &str) -> Option<AuthLease> {
        self.state.lock().leases.get(account_fingerprint).cloned()
    }

    /// Double-checked freshness lease lookup + detached singleflight coalesced refresh execution.
    ///
    /// Spawns the leader refresh onto `tokio::spawn` so timing out or cancelling the leader
    /// caller's future never aborts an in-flight OAuth PKCE single-use `refresh_token` rotation
    /// or fails waiting follower tasks.
    pub async fn refresh_or_join<F, Fut>(
        &self,
        account_fingerprint: &str,
        now_epoch_ms: u64,
        min_ttl_ms: u64,
        refresh_fn: F,
    ) -> Result<AuthLease, ProviderError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<AuthLease, ProviderError>> + Send + 'static,
    {
        let threshold_ms = now_epoch_ms.saturating_add(min_ttl_ms);

        // Check 1 & flight registration under short non-async critical section.
        let (call, is_leader) = {
            let mut state = self.state.lock();
            if let Some(existing) = state.leases.get(account_fingerprint)
                && existing.expires_at_epoch_ms > threshold_ms
            {
                return Ok(existing.clone());
            }

            if let Some(inflight) = state.inflight.get(account_fingerprint) {
                (Arc::clone(inflight), false)
            } else {
                let (tx, rx) = watch::channel(None);
                let call = Arc::new(InflightCall { tx, rx });
                state
                    .inflight
                    .insert(account_fingerprint.to_string(), Arc::clone(&call));
                (call, true)
            }
        };

        if is_leader {
            let state_ref = Arc::clone(&self.state);
            let key = account_fingerprint.to_string();
            let call_for_task = Arc::clone(&call);

            tokio::spawn(async move {
                let mut guard = DetachedLeaderCleanupGuard {
                    state: Arc::clone(&state_ref),
                    key: key.clone(),
                    call: Arc::clone(&call_for_task),
                    completed: false,
                };

                let result = match tokio::spawn(async move { refresh_fn().await }).await {
                    Ok(res) => res,
                    Err(join_err) => {
                        let kind = if join_err.is_panic() {
                            "panicked"
                        } else {
                            "cancelled"
                        };
                        Err(ProviderError::AuthRefreshFailed(format!(
                            "singleflight refresh leader task {kind}: {join_err}"
                        )))
                    }
                };

                {
                    let mut state = state_ref.lock();
                    if state
                        .inflight
                        .get(&key)
                        .is_some_and(|current| Arc::ptr_eq(current, &call_for_task))
                    {
                        state.inflight.remove(&key);
                    }
                    if let Ok(ref lease) = result {
                        state.leases.insert(key.clone(), lease.clone());
                    }
                }

                let _ = call_for_task.tx.send(Some(result));
                guard.completed = true;
            });
        }

        let mut rx = call.rx.clone();
        let waited = rx.wait_for(|opt| opt.is_some()).await;
        match waited {
            Ok(guard) => guard.as_ref().cloned().unwrap_or_else(|| {
                Err(ProviderError::AuthRefreshFailed(
                    "singleflight watch closed without result".to_string(),
                ))
            }),
            Err(_) => Err(ProviderError::AuthRefreshFailed(
                "singleflight leader channel dropped".to_string(),
            )),
        }
    }
}

struct LeaseInvalidatingStream {
    inner: ProviderStream,
    singleflight: Arc<SingleflightRefreshGroup>,
    auth_fingerprint: String,
}

impl Stream for LeaseInvalidatingStream {
    type Item = Result<CanonicalStreamChunk, ProviderError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let poll = self.inner.as_mut().poll_next(cx);
        if let Poll::Ready(Some(Err(ProviderError::AuthRefreshFailed(_)))) = &poll {
            self.singleflight.invalidate(&self.auth_fingerprint);
        }
        poll
    }
}

// ============================================================================
// 2. `DuplicateAuthSnapshotRegistry`
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredSnapshotEntry {
    pub fingerprint: String,
    pub connector_id: String,
    pub subscription_kind: SubscriptionKind,
}

/// Prevents mounting the same underlying subscription account multiple times under distinct
/// connector aliases in an HA pool by tracking deterministic BLAKE3 identity fingerprints
/// (never storing raw OAuth/CLI tokens).
#[derive(Default)]
pub struct DuplicateAuthSnapshotRegistry {
    by_fingerprint: RwLock<BTreeMap<String, RegisteredSnapshotEntry>>,
}

impl DuplicateAuthSnapshotRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes a collision-resistant, length-prefixed BLAKE3 identity fingerprint over
    /// `(provider_kind, issuer, subject_account_id, workspace_id)`.
    pub fn compute_fingerprint(
        provider_kind: SubscriptionKind,
        issuer: &str,
        subject_account_id: &str,
        workspace_id: Option<&str>,
    ) -> String {
        let mut hasher = blake3::Hasher::new();
        Self::feed_len_prefixed(&mut hasher, b"nexus.track_b.auth_snapshot.v1");
        Self::feed_len_prefixed(&mut hasher, provider_kind.as_str().as_bytes());
        Self::feed_len_prefixed(
            &mut hasher,
            issuer.trim().to_ascii_lowercase().as_bytes(),
        );
        Self::feed_len_prefixed(&mut hasher, subject_account_id.trim().as_bytes());
        Self::feed_len_prefixed(&mut hasher, workspace_id.unwrap_or("").trim().as_bytes());
        format!("b3_{}", hasher.finalize().to_hex())
    }

    fn feed_len_prefixed(hasher: &mut blake3::Hasher, field: &[u8]) {
        let len = field.len() as u64;
        hasher.update(&len.to_le_bytes());
        hasher.update(field);
    }

    /// Registers a subscription connector's non-secret identity claims, rejecting duplicates with
    /// [`ProviderError::DuplicateSubscriptionSnapshot`].
    pub fn register(
        &self,
        connector_id: &str,
        provider_kind: SubscriptionKind,
        issuer: &str,
        subject_account_id: &str,
        workspace_id: Option<&str>,
    ) -> Result<String, ProviderError> {
        let fingerprint =
            Self::compute_fingerprint(provider_kind, issuer, subject_account_id, workspace_id);
        let mut guard = self.by_fingerprint.write();

        if let Some(existing) = guard.get(&fingerprint) {
            return Err(ProviderError::DuplicateSubscriptionSnapshot {
                fingerprint,
                existing_connector_id: existing.connector_id.clone(),
            });
        }

        guard.insert(
            fingerprint.clone(),
            RegisteredSnapshotEntry {
                fingerprint: fingerprint.clone(),
                connector_id: connector_id.to_string(),
                subscription_kind: provider_kind,
            },
        );
        Ok(fingerprint)
    }

    pub fn unregister_connector(&self, connector_id: &str) -> bool {
        let mut guard = self.by_fingerprint.write();
        let before = guard.len();
        guard.retain(|_, v| v.connector_id != connector_id);
        guard.len() != before
    }

    pub fn lookup(&self, fingerprint: &str) -> Option<RegisteredSnapshotEntry> {
        self.by_fingerprint.read().get(fingerprint).cloned()
    }
}

// ============================================================================
// 3. Compliant `codex app-server` JSON-RPC / PKCE Connector
// ============================================================================

/// Pluggable transport seam for the official `codex app-server` JSON-RPC 2.0 / OAuth PKCE bridge.
#[async_trait]
pub trait CodexRpcTransport: Send + Sync {
    async fn refresh_pkce_lease(&self, account_fingerprint: &str) -> Result<AuthLease, ProviderError>;

    async fn rpc_turn_stream(
        &self,
        lease: &AuthLease,
        jsonrpc_envelope: Value,
    ) -> Result<ProviderStream, ProviderError>;

    async fn rpc_ping(&self) -> Result<(), ProviderError>;
}

pub struct CodexAppServerConfig {
    pub connector_id: String,
    pub model_id: String,
    pub model_family: String,
    pub issuer: String,
    pub subject_account_id: String,
    pub workspace_id: Option<String>,
    pub min_lease_ttl_ms: u64,
}

/// Compliant OpenAI Codex subscription connector backed by `codex app-server` JSON-RPC / PKCE.
pub struct CodexAppServerConnector {
    connector_id: String,
    model_id: String,
    model_family: String,
    auth_fingerprint: String,
    min_lease_ttl_ms: u64,
    singleflight: Arc<SingleflightRefreshGroup>,
    transport: Arc<dyn CodexRpcTransport>,
}

impl CodexAppServerConnector {
    pub fn register_new(
        cfg: CodexAppServerConfig,
        registry: &DuplicateAuthSnapshotRegistry,
        singleflight: Arc<SingleflightRefreshGroup>,
        transport: Arc<dyn CodexRpcTransport>,
    ) -> Result<Self, ProviderError> {
        let auth_fingerprint = registry.register(
            &cfg.connector_id,
            SubscriptionKind::CodexAppServerPkce,
            &cfg.issuer,
            &cfg.subject_account_id,
            cfg.workspace_id.as_deref(),
        )?;
        Ok(Self {
            connector_id: cfg.connector_id,
            model_id: cfg.model_id,
            model_family: cfg.model_family,
            auth_fingerprint,
            min_lease_ttl_ms: cfg.min_lease_ttl_ms,
            singleflight,
            transport,
        })
    }

    pub fn build_jsonrpc_turn_envelope(&self, req: &CanonicalRequest) -> Value {
        json!({
            "jsonrpc": "2.0",
            "method": "turn/start",
            "params": {
                "model": self.model_id,
                "session_id": req.session_id,
                "reasoning_effort": req.reasoning_effort,
                "messages": req.messages,
                "tools": req.tools,
            }
        })
    }
}

#[async_trait]
impl SubscriptionConnector for CodexAppServerConnector {
    fn connector_id(&self) -> &str {
        &self.connector_id
    }

    fn subscription_kind(&self) -> SubscriptionKind {
        SubscriptionKind::CodexAppServerPkce
    }

    fn auth_fingerprint(&self) -> &str {
        &self.auth_fingerprint
    }

    async fn ensure_fresh_lease(&self) -> Result<AuthLease, ProviderError> {
        let fp = self.auth_fingerprint.clone();
        let transport = Arc::clone(&self.transport);
        self.singleflight
            .refresh_or_join(
                &self.auth_fingerprint,
                current_epoch_ms(),
                self.min_lease_ttl_ms,
                move || async move { transport.refresh_pkce_lease(&fp).await },
            )
            .await
    }

    async fn stream_via_connector(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        if req.offline_local_only {
            return Err(ProviderError::OfflinePrivacyLockViolation {
                provider_id: self.id().to_string(),
                endpoint: self.endpoint().to_string(),
            });
        }
        let lease = self.ensure_fresh_lease().await?;
        let envelope = self.build_jsonrpc_turn_envelope(&req);
        match self.transport.rpc_turn_stream(&lease, envelope).await {
            Ok(stream) => Ok(Box::pin(LeaseInvalidatingStream {
                inner: stream,
                singleflight: Arc::clone(&self.singleflight),
                auth_fingerprint: self.auth_fingerprint.clone(),
            })),
            Err(err) => {
                if matches!(err, ProviderError::AuthRefreshFailed(_)) {
                    self.singleflight.invalidate(&self.auth_fingerprint);
                }
                Err(err)
            }
        }
    }
}

#[async_trait]
impl ModelProvider for CodexAppServerConnector {
    fn id(&self) -> &str {
        &self.connector_id
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn model_family(&self) -> &str {
        &self.model_family
    }

    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackBSubscriptionConnector
    }

    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    fn endpoint(&self) -> &str {
        "codex-app-server://stdio-jsonrpc"
    }

    async fn stream_completion(&self, req: CanonicalRequest) -> Result<ProviderStream, ProviderError> {
        if req.offline_local_only {
            return Err(ProviderError::OfflinePrivacyLockViolation {
                provider_id: self.id().to_string(),
                endpoint: self.endpoint().to_string(),
            });
        }
        self.stream_via_connector(req).await
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        self.transport.rpc_ping().await
    }
}

// ============================================================================
// 4. Compliant Unmodified Official `claude` CLI / ACP Connector
// ============================================================================

/// Pluggable transport seam for the unmodified official `claude` CLI / Agent Client Protocol bridge.
#[async_trait]
pub trait ClaudeAcpTransport: Send + Sync {
    /// Returns any custom HTTP headers injected by the transport. Compliant official CLI / ACP
    /// bridges MUST return an empty slice (`&[]`); any non-empty header override is rejected.
    fn custom_http_headers(&self) -> &[(String, String)] {
        &[]
    }

    async fn verify_cli_lease(&self, account_fingerprint: &str) -> Result<AuthLease, ProviderError>;

    async fn acp_prompt_stream(
        &self,
        lease: &AuthLease,
        acp_envelope: Value,
    ) -> Result<ProviderStream, ProviderError>;

    async fn acp_ping(&self) -> Result<(), ProviderError>;
}

pub struct ClaudeOfficialAcpConfig {
    pub connector_id: String,
    pub model_id: String,
    pub model_family: String,
    pub issuer: String,
    pub subject_account_id: String,
    pub workspace_id: Option<String>,
    pub min_lease_ttl_ms: u64,
}

/// Compliant Claude subscription connector driving the unmodified official `claude` CLI / ACP bridge.
/// Explicitly asserts zero spoofed HTTP headers at registration AND before every prompt invocation.
pub struct ClaudeOfficialAcpConnector {
    connector_id: String,
    model_id: String,
    model_family: String,
    auth_fingerprint: String,
    min_lease_ttl_ms: u64,
    singleflight: Arc<SingleflightRefreshGroup>,
    transport: Arc<dyn ClaudeAcpTransport>,
}

impl ClaudeOfficialAcpConnector {
    pub fn register_new(
        cfg: ClaudeOfficialAcpConfig,
        registry: &DuplicateAuthSnapshotRegistry,
        singleflight: Arc<SingleflightRefreshGroup>,
        transport: Arc<dyn ClaudeAcpTransport>,
    ) -> Result<Self, ProviderError> {
        Self::assert_zero_spoofed_headers(transport.as_ref())?;
        let auth_fingerprint = registry.register(
            &cfg.connector_id,
            SubscriptionKind::ClaudeOfficialAcp,
            &cfg.issuer,
            &cfg.subject_account_id,
            cfg.workspace_id.as_deref(),
        )?;
        Ok(Self {
            connector_id: cfg.connector_id,
            model_id: cfg.model_id,
            model_family: cfg.model_family,
            auth_fingerprint,
            min_lease_ttl_ms: cfg.min_lease_ttl_ms,
            singleflight,
            transport,
        })
    }

    fn assert_zero_spoofed_headers(transport: &dyn ClaudeAcpTransport) -> Result<(), ProviderError> {
        if !transport.custom_http_headers().is_empty() {
            return Err(ProviderError::Protocol(
                "compliance redline violation: ClaudeOfficialAcpConnector forbids custom or spoofed HTTP headers".to_string(),
            ));
        }
        Ok(())
    }

    pub fn build_acp_prompt_envelope(&self, req: &CanonicalRequest) -> Value {
        json!({
            "jsonrpc": "2.0",
            "method": "session/prompt",
            "params": {
                "protocol": "acp/v1",
                "model": self.model_id,
                "session_id": req.session_id,
                "messages": req.messages,
                "tools": req.tools,
            }
        })
    }
}

#[async_trait]
impl SubscriptionConnector for ClaudeOfficialAcpConnector {
    fn connector_id(&self) -> &str {
        &self.connector_id
    }

    fn subscription_kind(&self) -> SubscriptionKind {
        SubscriptionKind::ClaudeOfficialAcp
    }

    fn auth_fingerprint(&self) -> &str {
        &self.auth_fingerprint
    }

    async fn ensure_fresh_lease(&self) -> Result<AuthLease, ProviderError> {
        Self::assert_zero_spoofed_headers(self.transport.as_ref())?;
        let fp = self.auth_fingerprint.clone();
        let transport = Arc::clone(&self.transport);
        self.singleflight
            .refresh_or_join(
                &self.auth_fingerprint,
                current_epoch_ms(),
                self.min_lease_ttl_ms,
                move || async move { transport.verify_cli_lease(&fp).await },
            )
            .await
    }

    async fn stream_via_connector(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        if req.offline_local_only {
            return Err(ProviderError::OfflinePrivacyLockViolation {
                provider_id: self.id().to_string(),
                endpoint: self.endpoint().to_string(),
            });
        }
        Self::assert_zero_spoofed_headers(self.transport.as_ref())?;
        let lease = self.ensure_fresh_lease().await?;
        let envelope = self.build_acp_prompt_envelope(&req);
        match self.transport.acp_prompt_stream(&lease, envelope).await {
            Ok(stream) => Ok(Box::pin(LeaseInvalidatingStream {
                inner: stream,
                singleflight: Arc::clone(&self.singleflight),
                auth_fingerprint: self.auth_fingerprint.clone(),
            })),
            Err(err) => {
                if matches!(err, ProviderError::AuthRefreshFailed(_)) {
                    self.singleflight.invalidate(&self.auth_fingerprint);
                }
                Err(err)
            }
        }
    }
}

#[async_trait]
impl ModelProvider for ClaudeOfficialAcpConnector {
    fn id(&self) -> &str {
        &self.connector_id
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn model_family(&self) -> &str {
        &self.model_family
    }

    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackBSubscriptionConnector
    }

    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    fn endpoint(&self) -> &str {
        "claude-acp://official-cli-stdio"
    }

    async fn stream_completion(&self, req: CanonicalRequest) -> Result<ProviderStream, ProviderError> {
        if req.offline_local_only {
            return Err(ProviderError::OfflinePrivacyLockViolation {
                provider_id: self.id().to_string(),
                endpoint: self.endpoint().to_string(),
            });
        }
        self.stream_via_connector(req).await
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        Self::assert_zero_spoofed_headers(self.transport.as_ref())?;
        self.transport.acp_ping().await
    }
}

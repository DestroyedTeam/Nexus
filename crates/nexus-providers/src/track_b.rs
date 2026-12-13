//! Track B Compliant Subscription Connectors, `SingleflightRefreshGroup`, and
//! `DuplicateAuthSnapshotRegistry`.
//!
//! ### Compliance Architecture
//! - **Codex App-Server Connector (`CodexAppServerConnector`)**: communicates strictly via the
//!   compliant `codex app-server` JSON-RPC 2.0 / standard OAuth PKCE transport seam.
//! - **Claude Official ACP Connector (`ClaudeOfficialAcpConnector`)**: communicates strictly via
//!   the unmodified official `claude` CLI / Agent Client Protocol (ACP) bridge and explicitly
//!   forbids any spoofed browser or private first-party HTTP headers.

use crate::ir::{
    CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole,
    CanonicalStreamChunk, FinishReason, TokenUsage,
};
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
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use zeroize::Zeroizing;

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

    // A delayed rejection from a concurrent request must not evict its replacement.
    fn invalidate_generation(&self, fingerprint: &str, generation: u64) {
        let mut state = self.state.lock();
        if state.leases.get(fingerprint).is_some_and(|lease| lease.generation == generation) {
            state.leases.remove(fingerprint);
        }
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
    generation: u64,
}

impl Stream for LeaseInvalidatingStream {
    type Item = Result<CanonicalStreamChunk, ProviderError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let poll = self.inner.as_mut().poll_next(cx);
        if let Poll::Ready(Some(Err(ProviderError::AuthRefreshFailed(_)))) = &poll {
            self.singleflight.invalidate_generation(&self.auth_fingerprint, self.generation);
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
                generation: lease.generation,
            })),
            Err(err) => {
                if matches!(err, ProviderError::AuthRefreshFailed(_)) {
                    self.singleflight.invalidate_generation(&self.auth_fingerprint, lease.generation);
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
                generation: lease.generation,
            })),
            Err(err) => {
                if matches!(err, ProviderError::AuthRefreshFailed(_)) {
                    self.singleflight.invalidate_generation(&self.auth_fingerprint, lease.generation);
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

// ============================================================================
// 5. Real CLI Subprocess Transports (`CodexCliRpcTransport` & `ClaudeCliAcpTransport`)
// ============================================================================

const DEFAULT_CLI_TURN_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_CLI_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const DEFAULT_CLI_LEASE_TTL_MS: u64 = 300_000;

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_binary_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_os = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_os) {
        let candidate = dir.join(binary_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn home_dir_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn extract_prompt_from_envelope(envelope: &Value) -> String {
    if let Some(s) = envelope
        .pointer("/params/prompt")
        .or_else(|| envelope.get("prompt"))
        .and_then(Value::as_str)
        && !s.trim().is_empty()
    {
        return s.to_string();
    }

    let Some(msgs_val) = envelope.pointer("/params/messages") else {
        return String::new();
    };
    let Ok(messages) = serde_json::from_value::<Vec<CanonicalMessageIR>>(msgs_val.clone()) else {
        return String::new();
    };

    if messages.len() == 1 && messages[0].role == CanonicalRole::User {
        return messages[0].plain_text();
    }

    let mut sections = Vec::with_capacity(messages.len());
    for msg in &messages {
        match msg.role {
            CanonicalRole::System | CanonicalRole::Developer => {
                let txt = msg.plain_text();
                if !txt.trim().is_empty() {
                    sections.push(format!("[System]\n{}", txt.trim()));
                }
            }
            CanonicalRole::User => {
                let txt = msg.plain_text();
                if !txt.trim().is_empty() {
                    sections.push(format!("[User]\n{}", txt.trim()));
                }
            }
            CanonicalRole::Assistant => {
                let mut parts_rendered = Vec::new();
                let txt = msg.plain_text();
                if !txt.trim().is_empty() {
                    parts_rendered.push(txt.trim().to_string());
                }
                for part in &msg.parts {
                    if let CanonicalContentPart::ToolCall {
                        call_id,
                        name,
                        arguments_json,
                    } = part
                    {
                        parts_rendered.push(format!(
                            "ToolCall({call_id}, {name}): {arguments_json}"
                        ));
                    }
                }
                if !parts_rendered.is_empty() {
                    sections.push(format!("[Assistant]\n{}", parts_rendered.join("\n")));
                }
            }
            CanonicalRole::Tool => {
                for part in &msg.parts {
                    if let CanonicalContentPart::ToolResult {
                        call_id,
                        name,
                        content,
                        is_error,
                        ..
                    } = part
                    {
                        let label = name.as_deref().unwrap_or("tool");
                        sections.push(format!(
                            "[ToolResult call_id={call_id} name={label} error={is_error}]\n{content}"
                        ));
                    }
                }
            }
        }
    }
    sections.join("\n\n")
}

#[derive(Clone, Copy)]
enum CliOutputFlavor {
    CodexJsonl,
    ClaudeStreamJson,
}

struct CliStreamParseState {
    flavor: CliOutputFlavor,
    emitted_start: bool,
    emitted_incremental_text: bool,
    emitted_incremental_reasoning: bool,
}

impl CliStreamParseState {
    fn new(flavor: CliOutputFlavor) -> Self {
        Self {
            flavor,
            emitted_start: false,
            emitted_incremental_text: false,
            emitted_incremental_reasoning: false,
        }
    }

    fn ensure_started(&mut self, out: &mut Vec<CanonicalStreamChunk>, msg_id: Option<String>, model: Option<String>) {
        if !self.emitted_start {
            self.emitted_start = true;
            out.push(CanonicalStreamChunk::MessageStart {
                message_id: msg_id,
                model,
                role: CanonicalRole::Assistant,
            });
        }
    }

    fn parse_line(&mut self, line: &str, out: &mut Vec<CanonicalStreamChunk>) -> Result<(), ProviderError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(());
        }

        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            // Plain-text fallback line when CLI prints non-JSON output.
            self.ensure_started(out, None, None);
            out.push(CanonicalStreamChunk::TextDelta {
                index: 0,
                text: format!("{trimmed}\n"),
            });
            return Ok(());
        };

        match self.flavor {
            CliOutputFlavor::CodexJsonl => self.parse_codex_json(&val, out),
            CliOutputFlavor::ClaudeStreamJson => self.parse_claude_json(&val, out),
        }
    }

    fn parse_codex_json(
        &mut self,
        val: &Value,
        out: &mut Vec<CanonicalStreamChunk>,
    ) -> Result<(), ProviderError> {
        let event_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        match event_type {
            "thread.started" | "turn.started" | "message_start" => {
                let msg_id = val
                    .get("thread_id")
                    .or_else(|| val.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let model = val
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.ensure_started(out, msg_id, model);
            }
            "reasoning"
            | "reasoning_delta"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_text.delta" => {
                if let Some(delta) = val
                    .get("delta")
                    .or_else(|| val.get("text"))
                    .and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.ensure_started(out, None, None);
                    self.emitted_incremental_reasoning = true;
                    out.push(CanonicalStreamChunk::ReasoningDelta {
                        index: 0,
                        text: delta.to_string(),
                        signature_delta: None,
                        redacted_payload: None,
                        provider_origin: Some("codex_cli".to_string()),
                    });
                }
            }
            "agent_message_delta" | "text_delta" | "response.output_text.delta" | "message" => {
                if let Some(delta) = val
                    .get("delta")
                    .or_else(|| val.get("text"))
                    .or_else(|| val.get("content"))
                    .and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.ensure_started(out, None, None);
                    self.emitted_incremental_text = true;
                    out.push(CanonicalStreamChunk::TextDelta {
                        index: 1,
                        text: delta.to_string(),
                    });
                }
            }
            "item.completed" | "item.updated" => {
                if let Some(item) = val.get("item") {
                    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                    let item_text = item
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| {
                            item.get("content")
                                .and_then(Value::as_array)
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|p| p.get("text").and_then(Value::as_str))
                                        .collect::<Vec<_>>()
                                        .join("")
                                })
                        })
                        .unwrap_or_default();

                    if !item_text.is_empty() {
                        self.ensure_started(
                            out,
                            item.get("id").and_then(Value::as_str).map(str::to_string),
                            None,
                        );
                        match item_type {
                            "reasoning" if !self.emitted_incremental_reasoning => {
                                out.push(CanonicalStreamChunk::ReasoningDelta {
                                    index: 0,
                                    text: item_text,
                                    signature_delta: None,
                                    redacted_payload: None,
                                    provider_origin: Some("codex_cli".to_string()),
                                });
                            }
                            "agent_message" | "message" if !self.emitted_incremental_text => {
                                out.push(CanonicalStreamChunk::TextDelta {
                                    index: 1,
                                    text: item_text,
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
            "turn.completed" => {
                if let Some(usage_obj) = val.get("usage") {
                    let input_tokens = usage_obj
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let output_tokens = usage_obj
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_read_tokens = usage_obj
                        .get("cached_input_tokens")
                        .or_else(|| usage_obj.get("cache_read_input_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    out.push(CanonicalStreamChunk::UsageDelta {
                        usage: TokenUsage {
                            input_tokens,
                            output_tokens,
                            cache_read_tokens,
                            cache_write_tokens: 0,
                            reasoning_tokens: 0,
                        },
                    });
                }
            }
            "error" | "turn.failed" => {
                let msg = val
                    .get("message")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        val.get("error")
                            .and_then(|e| e.get("message").or(Some(e)))
                            .and_then(Value::as_str)
                    })
                    .unwrap_or("codex CLI reported turn failure");
                return Err(ProviderError::Protocol(format!("codex CLI error: {msg}")));
            }
            _ => {}
        }
        Ok(())
    }

    fn parse_claude_json(
        &mut self,
        val: &Value,
        out: &mut Vec<CanonicalStreamChunk>,
    ) -> Result<(), ProviderError> {
        let event_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        match event_type {
            "system" => {
                let msg_id = val
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let model = val
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.ensure_started(out, msg_id, model);
            }
            "stream_event" => {
                if let Some(ev) = val.get("event") {
                    self.parse_claude_stream_inner(ev, out);
                }
            }
            "content_block_delta" | "message_start" => {
                self.parse_claude_stream_inner(val, out);
            }
            "assistant" => {
                if let Some(msg) = val.get("message") {
                    let msg_id = msg.get("id").and_then(Value::as_str).map(str::to_string);
                    let model = msg
                        .get("model")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    self.ensure_started(out, msg_id, model);

                    if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                        for block in arr {
                            match block.get("type").and_then(Value::as_str).unwrap_or("") {
                                "thinking" if !self.emitted_incremental_reasoning => {
                                    if let Some(t) = block.get("thinking").and_then(Value::as_str)
                                        && !t.is_empty()
                                    {
                                        out.push(CanonicalStreamChunk::ReasoningDelta {
                                            index: 0,
                                            text: t.to_string(),
                                            signature_delta: block
                                                .get("signature")
                                                .and_then(Value::as_str)
                                                .map(str::to_string),
                                            redacted_payload: None,
                                            provider_origin: Some("claude_cli".to_string()),
                                        });
                                    }
                                }
                                "text" if !self.emitted_incremental_text => {
                                    if let Some(t) = block.get("text").and_then(Value::as_str)
                                        && !t.is_empty()
                                    {
                                        self.emitted_incremental_text = true;
                                        out.push(CanonicalStreamChunk::TextDelta {
                                            index: 1,
                                            text: t.to_string(),
                                        });
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            "result" => {
                let is_err = val
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || val.get("subtype").and_then(Value::as_str) == Some("error");
                if is_err {
                    let msg = val
                        .get("result")
                        .or_else(|| val.get("error"))
                        .and_then(Value::as_str)
                        .unwrap_or("claude CLI returned error result");
                    return Err(ProviderError::Protocol(format!("claude CLI error: {msg}")));
                }
                if !self.emitted_incremental_text
                    && let Some(res_txt) = val.get("result").and_then(Value::as_str)
                    && !res_txt.is_empty()
                {
                    self.ensure_started(out, None, None);
                    self.emitted_incremental_text = true;
                    out.push(CanonicalStreamChunk::TextDelta {
                        index: 1,
                        text: res_txt.to_string(),
                    });
                }
                if let Some(usage_obj) = val.get("usage") {
                    let input_tokens = usage_obj
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let output_tokens = usage_obj
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_read_tokens = usage_obj
                        .get("cache_read_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_write_tokens = usage_obj
                        .get("cache_creation_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    out.push(CanonicalStreamChunk::UsageDelta {
                        usage: TokenUsage {
                            input_tokens,
                            output_tokens,
                            cache_read_tokens,
                            cache_write_tokens,
                            reasoning_tokens: 0,
                        },
                    });
                }
            }
            "error" => {
                let msg = val
                    .get("message")
                    .or_else(|| val.pointer("/error/message"))
                    .and_then(Value::as_str)
                    .unwrap_or("claude CLI error");
                return Err(ProviderError::Protocol(format!("claude CLI error: {msg}")));
            }
            _ => {}
        }
        Ok(())
    }

    fn parse_claude_stream_inner(&mut self, ev: &Value, out: &mut Vec<CanonicalStreamChunk>) {
        match ev.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                let msg = ev.get("message").unwrap_or(ev);
                self.ensure_started(
                    out,
                    msg.get("id").and_then(Value::as_str).map(str::to_string),
                    msg.get("model").and_then(Value::as_str).map(str::to_string),
                );
            }
            "content_block_delta" => {
                if let Some(delta) = ev.get("delta") {
                    match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                        "thinking_delta" => {
                            if let Some(t) = delta.get("thinking").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                self.ensure_started(out, None, None);
                                self.emitted_incremental_reasoning = true;
                                out.push(CanonicalStreamChunk::ReasoningDelta {
                                    index: 0,
                                    text: t.to_string(),
                                    signature_delta: None,
                                    redacted_payload: None,
                                    provider_origin: Some("claude_cli".to_string()),
                                });
                            }
                        }
                        "text_delta" => {
                            if let Some(t) = delta.get("text").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                self.ensure_started(out, None, None);
                                self.emitted_incremental_text = true;
                                out.push(CanonicalStreamChunk::TextDelta {
                                    index: 1,
                                    text: t.to_string(),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn spawn_cli_jsonl_stream(
    bin: PathBuf,
    args: Vec<String>,
    flavor: CliOutputFlavor,
    turn_timeout: Duration,
    last_pid: Arc<AtomicU32>,
) -> Result<ProviderStream, ProviderError> {
    let mut cmd = Command::new(&bin);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        ProviderError::Transport(format!(
            "failed to spawn CLI '{}' with args {:?}: {e}",
            bin.display(),
            args
        ))
    })?;

    if let Some(pid) = child.id() {
        last_pid.store(pid, Ordering::SeqCst);
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ProviderError::Transport("failed to capture CLI stdout pipe".into()))?;
    let mut stderr = child.stderr.take();

    let (tx, rx) = mpsc::channel::<Result<CanonicalStreamChunk, ProviderError>>(64);
    let timeout_ms = turn_timeout.as_millis() as u64;

    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        let mut parser = CliStreamParseState::new(flavor);
        let mut pending_chunks = Vec::with_capacity(4);
        let deadline = tokio::time::Instant::now() + turn_timeout;

        loop {
            let line_res = tokio::select! {
                biased;
                _ = tx.closed() => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return;
                }
                _ = tokio::time::sleep_until(deadline) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    let _ = tx.send(Err(ProviderError::FirstTokenTimeout { timeout_ms })).await;
                    return;
                }
                res = lines.next_line() => res,
            };

            match line_res {
                Ok(Some(line)) => {
                    pending_chunks.clear();
                    if let Err(err) = parser.parse_line(&line, &mut pending_chunks) {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        let _ = tx.send(Err(err)).await;
                        return;
                    }
                    for chunk in pending_chunks.drain(..) {
                        if tx.send(Ok(chunk)).await.is_err() {
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                            return;
                        }
                    }
                }
                Ok(None) => break,
                Err(io_err) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    let _ = tx
                        .send(Err(ProviderError::Transport(format!(
                            "CLI stdout read error: {io_err}"
                        ))))
                        .await;
                    return;
                }
            }
        }

        let wait_res = tokio::select! {
            _ = tx.closed() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return;
            }
            _ = tokio::time::sleep_until(deadline) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let _ = tx.send(Err(ProviderError::FirstTokenTimeout { timeout_ms })).await;
                return;
            }
            st = child.wait() => st,
        };

        let mut stderr_buf = String::new();
        if let Some(mut err_pipe) = stderr.take() {
            let _ = err_pipe.read_to_string(&mut stderr_buf).await;
        }

        match wait_res {
            Ok(status) if status.success() => {
                pending_chunks.clear();
                parser.ensure_started(&mut pending_chunks, None, None);
                pending_chunks.push(CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                });
                for chunk in pending_chunks {
                    if tx.send(Ok(chunk)).await.is_err() {
                        return;
                    }
                }
            }
            Ok(status) => {
                let detail = stderr_buf.trim();
                let lower = detail.to_ascii_lowercase();
                let err = if lower.contains("401")
                    || lower.contains("unauthorized")
                    || lower.contains("not logged in")
                    || lower.contains("authentication")
                {
                    ProviderError::AuthRefreshFailed(format!(
                        "CLI exited with {status}: {detail}"
                    ))
                } else {
                    ProviderError::Transport(format!(
                        "CLI subprocess exited with {status}: {detail}"
                    ))
                };
                let _ = tx.send(Err(err)).await;
            }
            Err(wait_err) => {
                let _ = tx
                    .send(Err(ProviderError::Transport(format!(
                        "failed waiting on CLI subprocess: {wait_err}"
                    ))))
                    .await;
            }
        }
    });

    Ok(Box::pin(ReceiverStream::new(rx)))
}

/// Real subprocess implementation of [`CodexRpcTransport`] driving the installed `codex` CLI
/// (`codex exec --json --skip-git-repo-check <prompt>`) with `kill_on_drop(true)`.
pub struct CodexCliRpcTransport {
    bin_override: Option<PathBuf>,
    auth_json_override: Option<PathBuf>,
    turn_timeout: Duration,
    lease_gen: AtomicU64,
    last_spawned_pid: Arc<AtomicU32>,
}

impl Default for CodexCliRpcTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexCliRpcTransport {
    pub fn new() -> Self {
        Self {
            bin_override: None,
            auth_json_override: None,
            turn_timeout: DEFAULT_CLI_TURN_TIMEOUT,
            lease_gen: AtomicU64::new(0),
            last_spawned_pid: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn with_binary_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.bin_override = Some(path.into());
        self
    }

    pub fn with_auth_json_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.auth_json_override = Some(path.into());
        self
    }

    pub fn with_turn_timeout(mut self, timeout: Duration) -> Self {
        self.turn_timeout = timeout;
        self
    }

    /// Returns the OS PID of the most recently spawned `codex` child process (for lifecycle tests).
    pub fn last_spawned_pid(&self) -> u32 {
        self.last_spawned_pid.load(Ordering::SeqCst)
    }

    /// Discovers the `codex` binary across `NEXUS_CODEX_BIN`, `/opt/homebrew/bin/codex`,
    /// `~/.local/bin/codex`, and `PATH`.
    pub fn discover_binary(&self) -> Option<PathBuf> {
        if let Some(ref explicit) = self.bin_override {
            return is_executable_file(explicit).then(|| explicit.clone());
        }
        if let Some(env_bin) = std::env::var_os("NEXUS_CODEX_BIN").map(PathBuf::from)
            && is_executable_file(&env_bin)
        {
            return Some(env_bin);
        }
        let brew = PathBuf::from("/opt/homebrew/bin/codex");
        if is_executable_file(&brew) {
            return Some(brew);
        }
        if let Some(home) = home_dir_path() {
            let local = home.join(".local/bin/codex");
            if is_executable_file(&local) {
                return Some(local);
            }
        }
        find_binary_in_path("codex")
    }

    fn auth_json_exists(&self) -> bool {
        if let Some(ref p) = self.auth_json_override {
            return std::fs::metadata(p).is_ok_and(|m| m.is_file());
        }
        home_dir_path()
            .map(|h| h.join(".codex/auth.json"))
            .and_then(|p| std::fs::metadata(p).ok())
            .is_some_and(|m| m.is_file())
    }

    /// Verifies `codex` CLI presence and auth readiness (`~/.codex/auth.json` stat OR `codex --version`)
    /// without reading or exfiltrating raw credential files, issuing a short-lived metadata [`AuthLease`].
    pub async fn refresh_auth(&self, account_fingerprint: &str) -> Result<AuthLease, ProviderError> {
        let bin = self.discover_binary().ok_or_else(|| {
            ProviderError::AuthRefreshFailed(
                "codex CLI binary not found in NEXUS_CODEX_BIN, /opt/homebrew/bin/codex, ~/.local/bin/codex, or PATH".into(),
            )
        })?;

        if !self.auth_json_exists() {
            let probe = tokio::time::timeout(DEFAULT_CLI_PROBE_TIMEOUT, async {
                Command::new(&bin)
                    .arg("--version")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true)
                    .output()
                    .await
            })
            .await;

            match probe {
                Ok(Ok(out)) if out.status.success() => {}
                Ok(Ok(out)) => {
                    return Err(ProviderError::AuthRefreshFailed(format!(
                        "codex --version failed ({}): {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr).trim()
                    )));
                }
                Ok(Err(e)) => {
                    return Err(ProviderError::AuthRefreshFailed(format!(
                        "failed to invoke codex --version: {e}"
                    )));
                }
                Err(_) => {
                    return Err(ProviderError::AuthRefreshFailed(
                        "codex --version probe timed out".into(),
                    ));
                }
            }
        }

        let generation = self.lease_gen.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(AuthLease {
            account_fingerprint: account_fingerprint.to_string(),
            session_handle: Zeroizing::new(format!("codex-cli-meta-lease:{generation}")),
            expires_at_epoch_ms: current_epoch_ms().saturating_add(DEFAULT_CLI_LEASE_TTL_MS),
            generation,
        })
    }

    /// Streams a prompt turn via `codex exec --json --skip-git-repo-check <prompt>`.
    pub async fn stream_turn(&self, prompt: &str) -> Result<ProviderStream, ProviderError> {
        let bin = self.discover_binary().ok_or_else(|| {
            ProviderError::Transport("codex CLI binary not found for stream_turn".into())
        })?;
        let args = vec![
            "exec".to_string(),
            "--json".to_string(),
            "--skip-git-repo-check".to_string(),
            prompt.to_string(),
        ];
        spawn_cli_jsonl_stream(
            bin,
            args,
            CliOutputFlavor::CodexJsonl,
            self.turn_timeout,
            Arc::clone(&self.last_spawned_pid),
        )
    }
}

#[async_trait]
impl CodexRpcTransport for CodexCliRpcTransport {
    async fn refresh_pkce_lease(&self, account_fingerprint: &str) -> Result<AuthLease, ProviderError> {
        self.refresh_auth(account_fingerprint).await
    }

    async fn rpc_turn_stream(
        &self,
        _lease: &AuthLease,
        jsonrpc_envelope: Value,
    ) -> Result<ProviderStream, ProviderError> {
        let prompt = extract_prompt_from_envelope(&jsonrpc_envelope);
        self.stream_turn(&prompt).await
    }

    async fn rpc_ping(&self) -> Result<(), ProviderError> {
        let _ = self.refresh_auth("ping").await?;
        Ok(())
    }
}

/// Real subprocess implementation of [`ClaudeAcpTransport`] driving the unmodified official
/// `claude` CLI (`claude -p <prompt> --output-format stream-json --verbose`) with `kill_on_drop(true)`.
pub struct ClaudeCliAcpTransport {
    bin_override: Option<PathBuf>,
    turn_timeout: Duration,
    lease_gen: AtomicU64,
    last_spawned_pid: Arc<AtomicU32>,
}

impl Default for ClaudeCliAcpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeCliAcpTransport {
    pub fn new() -> Self {
        Self {
            bin_override: None,
            turn_timeout: DEFAULT_CLI_TURN_TIMEOUT,
            lease_gen: AtomicU64::new(0),
            last_spawned_pid: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn with_binary_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.bin_override = Some(path.into());
        self
    }

    pub fn with_turn_timeout(mut self, timeout: Duration) -> Self {
        self.turn_timeout = timeout;
        self
    }

    /// Returns the OS PID of the most recently spawned `claude` child process (for lifecycle tests).
    pub fn last_spawned_pid(&self) -> u32 {
        self.last_spawned_pid.load(Ordering::SeqCst)
    }

    /// Discovers the `claude` binary across `NEXUS_CLAUDE_BIN`, `~/.local/bin/claude`,
    /// `/opt/homebrew/bin/claude`, and `PATH`.
    pub fn discover_binary(&self) -> Option<PathBuf> {
        if let Some(ref explicit) = self.bin_override {
            return is_executable_file(explicit).then(|| explicit.clone());
        }
        if let Some(env_bin) = std::env::var_os("NEXUS_CLAUDE_BIN").map(PathBuf::from)
            && is_executable_file(&env_bin)
        {
            return Some(env_bin);
        }
        if let Some(home) = home_dir_path() {
            let local = home.join(".local/bin/claude");
            if is_executable_file(&local) {
                return Some(local);
            }
        }
        let brew = PathBuf::from("/opt/homebrew/bin/claude");
        if is_executable_file(&brew) {
            return Some(brew);
        }
        find_binary_in_path("claude")
    }

    /// Verifies unmodified official `claude` CLI readiness via `claude --version` without reading
    /// or exfiltrating raw tokens, returning a short-lived metadata [`AuthLease`].
    pub async fn refresh_auth(&self, account_fingerprint: &str) -> Result<AuthLease, ProviderError> {
        let bin = self.discover_binary().ok_or_else(|| {
            ProviderError::AuthRefreshFailed(
                "claude CLI binary not found in NEXUS_CLAUDE_BIN, ~/.local/bin/claude, /opt/homebrew/bin/claude, or PATH".into(),
            )
        })?;

        let probe = tokio::time::timeout(DEFAULT_CLI_PROBE_TIMEOUT, async {
            Command::new(&bin)
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output()
                .await
        })
        .await;

        match probe {
            Ok(Ok(out)) if out.status.success() => {}
            Ok(Ok(out)) => {
                return Err(ProviderError::AuthRefreshFailed(format!(
                    "claude --version failed ({}): {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            Ok(Err(e)) => {
                return Err(ProviderError::AuthRefreshFailed(format!(
                    "failed to invoke claude --version: {e}"
                )));
            }
            Err(_) => {
                return Err(ProviderError::AuthRefreshFailed(
                    "claude --version probe timed out".into(),
                ));
            }
        }

        let generation = self.lease_gen.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(AuthLease {
            account_fingerprint: account_fingerprint.to_string(),
            session_handle: Zeroizing::new(format!("claude-cli-meta-lease:{generation}")),
            expires_at_epoch_ms: current_epoch_ms().saturating_add(DEFAULT_CLI_LEASE_TTL_MS),
            generation,
        })
    }

    /// Streams a prompt turn via `claude -p <prompt> --output-format stream-json --verbose`.
    pub async fn stream_turn(&self, prompt: &str) -> Result<ProviderStream, ProviderError> {
        let bin = self.discover_binary().ok_or_else(|| {
            ProviderError::Transport("claude CLI binary not found for stream_turn".into())
        })?;
        let args = vec![
            "-p".to_string(),
            prompt.to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--verbose".to_string(),
        ];
        spawn_cli_jsonl_stream(
            bin,
            args,
            CliOutputFlavor::ClaudeStreamJson,
            self.turn_timeout,
            Arc::clone(&self.last_spawned_pid),
        )
    }
}

#[async_trait]
impl ClaudeAcpTransport for ClaudeCliAcpTransport {
    fn custom_http_headers(&self) -> &[(String, String)] {
        &[]
    }

    async fn verify_cli_lease(&self, account_fingerprint: &str) -> Result<AuthLease, ProviderError> {
        self.refresh_auth(account_fingerprint).await
    }

    async fn acp_prompt_stream(
        &self,
        _lease: &AuthLease,
        acp_envelope: Value,
    ) -> Result<ProviderStream, ProviderError> {
        let prompt = extract_prompt_from_envelope(&acp_envelope);
        self.stream_turn(&prompt).await
    }

    async fn acp_ping(&self) -> Result<(), ProviderError> {
        let _ = self.refresh_auth("ping").await?;
        Ok(())
    }
}

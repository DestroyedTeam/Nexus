//! `RoleModelRouter`: 5-Role Model Pool, `offline_local_only` Hard Privacy Lock, Session-Sticky
//! Prompt Cache Routing, `FirstTokenTimeout` (45s default) & `429 / 5xx Sink` Exponential Backoff,
//! `SubagentReview` Cross-Model Heterogeneous Critique Switch, and automatic `BillingLedger` metering.

use crate::billing::{BillingLedger, BillingPrecision, estimate_request_input_tokens, estimate_text_tokens};
use crate::ir::{CanonicalRequest, CanonicalStreamChunk, TokenUsage};
use crate::traits::{
    ModelProvider, ProviderError, ProviderLocality, ProviderStream, ProviderTrack,
};
use futures_util::{Stream, StreamExt};
use nexus_types::{ModelRole, ProjectId, SessionId};
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::time::Instant;

/// Default `FirstTokenTimeout` (45 seconds) enforced across stream startup + first token arrival.
pub const DEFAULT_FIRST_TOKEN_TIMEOUT: Duration = Duration::from_secs(45);

/// Router policy & resilience configuration.
#[derive(Debug, Clone)]
pub struct RouterConfig {
    pub project_offline_local_only: bool,
    pub first_token_timeout: Duration,
    pub base_backoff: Duration,
    pub max_backoff: Duration,
    pub heterogeneous_review: bool,
    /// Per-candidate retries on transient errors (`429` / `5xx` / first-token timeout / transport)
    /// before failing over to the next candidate. `0` preserves legacy immediate failover.
    pub max_retries: u32,
    /// Base delay of the exponential retry schedule (`base * 2^attempt`).
    pub retry_base_delay: Duration,
    /// Upper bound applied to every retry delay (including `retry_after_ms` floors).
    pub retry_max_delay: Duration,
    /// Applies equal jitter (`d/2 + rand(0..=d/2)`) to retry delays when `true`.
    pub retry_jitter: bool,
    /// Consecutive transient failures required before the provider's circuit breaker opens
    /// (cooldown / sink). `1` preserves legacy immediate sink behaviour. Values `< 1` act as `1`.
    pub circuit_breaker_threshold: u32,
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self {
            project_offline_local_only: false,
            first_token_timeout: DEFAULT_FIRST_TOKEN_TIMEOUT,
            base_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(60),
            heterogeneous_review: true,
            max_retries: 0,
            retry_base_delay: Duration::from_millis(250),
            retry_max_delay: Duration::from_secs(8),
            retry_jitter: true,
            circuit_breaker_threshold: 1,
        }
    }
}

impl RouterConfig {
    /// Effective breaker threshold (never below `1`).
    pub fn effective_breaker_threshold(&self) -> u32 {
        self.circuit_breaker_threshold.max(1)
    }

    /// Computes the sleep before retry number `attempt + 1` (`attempt` is 0-based):
    /// `min(retry_max_delay, retry_base_delay * 2^attempt)` with optional equal jitter, floored by a
    /// `Retry-After` hint (still capped by `retry_max_delay`).
    pub fn retry_delay_for(&self, attempt: u32, err: &ProviderError) -> Duration {
        let factor = 1u32.checked_shl(attempt.min(20)).unwrap_or(u32::MAX);
        let exp = self
            .retry_base_delay
            .saturating_mul(factor)
            .min(self.retry_max_delay);
        let jittered = if self.retry_jitter && !exp.is_zero() {
            let half = exp / 2;
            let span_nanos = (exp - half).as_nanos().min(u64::MAX as u128) as u64;
            let extra = if span_nanos == 0 {
                0
            } else {
                jitter_entropy() % (span_nanos + 1)
            };
            half + Duration::from_nanos(extra)
        } else {
            exp
        };
        jittered.max(Duration::from_millis(err.retry_after_ms().unwrap_or(0)))
            .min(self.retry_max_delay)
    }
}

/// Cheap non-cryptographic entropy for retry jitter (`blake3(SystemTime nanos || counter)`).
fn jitter_entropy() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = blake3::Hasher::new();
    hasher.update(&nanos.to_le_bytes());
    hasher.update(&n.to_le_bytes());
    let out = hasher.finalize();
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&out.as_bytes()[..8]);
    u64::from_le_bytes(buf)
}

/// Per-provider durable health counters (keyed by `ModelProvider::id`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderHealthCounters {
    pub consecutive_failures: u32,
    pub total_requests: u64,
    pub total_successes: u64,
    pub total_failures: u64,
    pub last_error: Option<String>,
}

/// Circuit-breaker / sink state recorded when an upstream fails before content emission.
#[derive(Debug, Clone)]
pub struct SinkState {
    pub consecutive_failures: u32,
    pub backoff_duration: Duration,
    pub sink_until: Instant,
    pub last_error: ProviderError,
}

/// Selected provider metadata + active metered stream returned by [`RoleModelRouter::route_stream`].
pub struct RoutedStream {
    pub provider_id: String,
    pub model_id: String,
    pub model_family: String,
    pub track: ProviderTrack,
    pub locality: ProviderLocality,
    /// Number of candidates skipped before the serving provider was reached.
    pub failover_attempts: usize,
    /// Total same-provider retries performed across all candidates during this routing call.
    pub retry_attempts: usize,
    pub stream: ProviderStream,
}

impl RoutedStream {
    /// Polls the next [`CanonicalStreamChunk`] from the metered provider stream.
    pub async fn next_chunk(&mut self) -> Option<Result<CanonicalStreamChunk, ProviderError>> {
        self.stream.next().await
    }
}

impl std::fmt::Debug for RoutedStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoutedStream")
            .field("provider_id", &self.provider_id)
            .field("model_id", &self.model_id)
            .field("model_family", &self.model_family)
            .field("track", &self.track)
            .field("locality", &self.locality)
            .field("failover_attempts", &self.failover_attempts)
            .field("retry_attempts", &self.retry_attempts)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct RouterRuntimeState {
    config: RouterConfig,
    role_pools: BTreeMap<ModelRole, Vec<Arc<dyn ModelProvider>>>,
    providers: HashMap<String, Arc<dyn ModelProvider>>,
    sticky_bindings: HashMap<(SessionId, ModelRole), String>,
    sinks: HashMap<String, SinkState>,
    health: HashMap<String, ProviderHealthCounters>,
}

/// High-availability 5-role model router with sticky Prompt Cache affinity, privacy lock
/// enforcement, exponential sink backoff failover, heterogeneous code review routing, and billing.
#[derive(Clone)]
pub struct RoleModelRouter {
    state: Arc<RwLock<RouterRuntimeState>>,
    billing: Arc<BillingLedger>,
}

impl Default for RoleModelRouter {
    fn default() -> Self {
        Self::new(RouterConfig::default(), Arc::new(BillingLedger::new()))
    }
}

impl RoleModelRouter {
    pub fn new(config: RouterConfig, billing: Arc<BillingLedger>) -> Self {
        Self {
            state: Arc::new(RwLock::new(RouterRuntimeState {
                config,
                role_pools: BTreeMap::new(),
                providers: HashMap::new(),
                sticky_bindings: HashMap::new(),
                sinks: HashMap::new(),
                health: HashMap::new(),
            })),
            billing,
        }
    }

    pub fn billing_ledger(&self) -> &Arc<BillingLedger> {
        &self.billing
    }

    pub fn set_role_pool(&self, role: ModelRole, providers: Vec<Arc<dyn ModelProvider>>) {
        let mut state = self.state.write();
        for provider in &providers {
            state.providers.insert(provider.id().to_string(), Arc::clone(provider));
        }
        state.role_pools.insert(role, providers);
    }

    /// Registers a provider for a single-session preferred route without changing any role pool.
    pub fn register_provider(&self, provider: Arc<dyn ModelProvider>) {
        self.state.write().providers.insert(provider.id().to_string(), provider);
    }

    /// Removes a session's sticky binding so a model switch cannot be overridden by fallback affinity.
    pub fn clear_sticky(&self, session_id: &SessionId, role: ModelRole) {
        self.state.write().sticky_bindings.remove(&(session_id.clone(), role));
    }

    pub fn push_role_candidate(&self, role: ModelRole, provider: Arc<dyn ModelProvider>) {
        self.state
            .write()
            .role_pools
            .entry(role)
            .or_default()
            .push(provider);
    }

    pub fn set_project_offline_local_only(&self, enabled: bool) {
        self.state.write().config.project_offline_local_only = enabled;
    }

    pub fn set_heterogeneous_review(&self, enabled: bool) {
        self.state.write().config.heterogeneous_review = enabled;
    }

    pub fn sticky_provider_for(&self, session_id: &SessionId, role: ModelRole) -> Option<String> {
        self.state
            .read()
            .sticky_bindings
            .get(&(session_id.clone(), role))
            .cloned()
    }

    pub fn sink_state_for(&self, provider_id: &str) -> Option<SinkState> {
        self.state.read().sinks.get(provider_id).cloned()
    }

    /// Snapshot of the live router configuration.
    pub fn config(&self) -> RouterConfig {
        self.state.read().config.clone()
    }

    /// Mutates the live router configuration in place (applies to subsequent routing calls).
    pub fn update_config(&self, f: impl FnOnce(&mut RouterConfig)) {
        f(&mut self.state.write().config);
    }

    /// Ordered provider ids configured for `role`.
    pub fn role_pool_ids(&self, role: ModelRole) -> Vec<String> {
        self.state
            .read()
            .role_pools
            .get(&role)
            .map(|pool| pool.iter().map(|p| p.id().to_string()).collect())
            .unwrap_or_default()
    }

    /// Returns the distinct live provider/model/family tuples from all configured role pools.
    pub fn configured_models(&self) -> Vec<(String, String, String)> {
        let state = self.state.read();
        let mut models = BTreeMap::new();
        for provider in state.role_pools.values().flatten() {
            models.insert(provider.model_id().to_string(), (provider.id().to_string(), provider.model_id().to_string(), provider.model_family().to_string()));
        }
        models.into_values().collect()
    }

    /// Removes every role pool while preserving durable health / sink / sticky state so that a
    /// rebuilt pool with the same provider ids keeps its resilience history.
    pub fn clear_role_pools(&self) {
        self.state.write().role_pools.clear();
    }

    /// Durable health counters for `provider_id` (if it has been attempted at least once).
    pub fn provider_health(&self, provider_id: &str) -> Option<ProviderHealthCounters> {
        self.state.read().health.get(provider_id).cloned()
    }

    /// One [`nexus_types::ProviderHealthEntry`] per `(role, provider)` across all role pools, in
    /// `ModelRole` order then pool order. Token totals come from `BillingLedger` records filtered by
    /// provider id and role.
    pub fn health_snapshot(&self) -> Vec<nexus_types::ProviderHealthEntry> {
        let now = Instant::now();
        let records = self.billing.records();
        let guard = self.state.read();
        let threshold = guard.config.effective_breaker_threshold();
        let mut out = Vec::new();
        for (role, pool) in &guard.role_pools {
            for provider in pool {
                let pid = provider.id();
                let counters = guard.health.get(pid).cloned().unwrap_or_default();
                let (in_cooldown, cooldown_remaining_ms) = match guard.sinks.get(pid) {
                    Some(sink) if now < sink.sink_until => (
                        true,
                        sink.sink_until
                            .saturating_duration_since(now)
                            .as_millis()
                            .min(u64::MAX as u128) as u64,
                    ),
                    _ => (false, 0),
                };
                let (input, output) = records
                    .iter()
                    .filter(|r| r.provider_id == pid && r.role == *role)
                    .fold((0u64, 0u64), |(i, o), r| {
                        (
                            i.saturating_add(r.usage.input_tokens),
                            o.saturating_add(r.usage.output_tokens),
                        )
                    });
                out.push(nexus_types::ProviderHealthEntry {
                    provider_id: pid.to_string(),
                    model_id: provider.model_id().to_string(),
                    role: *role,
                    healthy: !in_cooldown && counters.consecutive_failures < threshold,
                    in_cooldown,
                    cooldown_remaining_ms,
                    consecutive_failures: counters.consecutive_failures,
                    total_requests: counters.total_requests,
                    total_input_tokens: input,
                    total_output_tokens: output,
                    last_error: counters.last_error,
                });
            }
        }
        out
    }

    /// Overall billed USD cost recorded in the attached `BillingLedger`.
    pub fn total_cost_usd(&self) -> f64 {
        self.billing.overall_totals().billed_cost_usd
    }

    /// Routes `req` to the optimal healthy candidate for `req.role`.
    ///
    /// Each ordered candidate gets up to `1 + max_retries` attempts. Transient errors
    /// (`FirstTokenTimeout`, `429 RateLimited`, `Upstream5xx`, pre-token `Transport`) bump the
    /// provider's consecutive-failure counter and are retried on the same provider after an
    /// exponential, jittered delay. Once the provider's retries are exhausted it is skipped
    /// (fail over); if its consecutive failures reached `circuit_breaker_threshold`, its breaker
    /// opens (`SinkState` cooldown + sticky eviction). Non-transient errors return immediately.
    pub async fn route_stream(&self, req: CanonicalRequest) -> Result<RoutedStream, ProviderError> {
        self.route_stream_with_preferred_provider(req, None).await
    }

    /// Routes one call with an optional provider preference, without mutating shared role-pool order.
    pub async fn route_stream_with_preferred_provider(
        &self,
        req: CanonicalRequest,
        preferred_provider_id: Option<&str>,
    ) -> Result<RoutedStream, ProviderError> {
        let (candidates, first_token_timeout) = self.select_ordered_candidates(&req, preferred_provider_id)?;

        if candidates.is_empty() {
            return Err(ProviderError::NoHealthyProviderForRole { role: req.role });
        }

        let cfg = self.config();
        let mut last_error: Option<ProviderError> = None;
        let mut retry_attempts: usize = 0;

        for (candidate_idx, provider) in candidates.into_iter().enumerate() {
            let mut attempt: u32 = 0;
            let mut refreshed = false;
            loop {
                self.record_attempt(&provider);
                match self
                    .attempt_provider_first_token(&provider, &req, first_token_timeout)
                    .await
                {
                    Ok(buffered_and_stream) => {
                        self.record_provider_healthy(&provider, req.session_id.as_ref(), req.role);
                        // Once output has escaped, never replay it. Evict a failing sticky route
                        // so the caller's next request can select the next healthy candidate.
                        let router = self.clone();
                        let serving = Arc::clone(&provider);
                        let watched = buffered_and_stream.1.inspect(move |item| {
                            if let Err(err) = item {
                                let mut state = router.state.write();
                                let counters = state.health.entry(serving.id().to_owned()).or_default();
                                counters.total_successes = counters.total_successes.saturating_sub(1);
                                drop(state);
                                if err.should_sink_and_failover() {
                                    router.record_transient_failure(&serving, err);
                                    router.mark_provider_sink(&serving, err.clone());
                                } else {
                                    router.record_hard_failure(&serving, err);
                                }
                            }
                        });
                        let metered_stream: ProviderStream = Box::pin(BillingMeteredStream::new(
                            buffered_and_stream.0,
                            Box::pin(watched),
                            Arc::clone(&self.billing),
                            provider.id().to_string(),
                            provider.model_id().to_string(),
                            provider.track(),
                            provider.locality(),
                            req.role,
                            req.session_id.clone(),
                            req.project_id.clone(),
                            estimate_request_input_tokens(&req),
                        ));

                        return Ok(RoutedStream {
                            provider_id: provider.id().to_string(),
                            model_id: provider.model_id().to_string(),
                            model_family: provider.model_family().to_string(),
                            track: provider.track(),
                            locality: provider.locality(),
                            failover_attempts: candidate_idx,
                            retry_attempts,
                            stream: metered_stream,
                        });
                    }
                    Err(err) if err.should_sink_and_failover() => {
                        let consecutive = self.record_transient_failure(&provider, &err);
                        // Track B invalidates rejected leases, including errors arriving as
                        // stream items. Give it one fresh lease even with zero generic retries.
                        if !refreshed && provider.track() == ProviderTrack::TrackBSubscriptionConnector
                            && matches!(err, ProviderError::AuthRefreshFailed(_))
                        {
                            refreshed = true;
                            retry_attempts += 1;
                            continue;
                        }
                        if !err.candidate_rejected() && attempt < cfg.max_retries {
                            let delay = cfg.retry_delay_for(attempt, &err);
                            tracing::debug!(
                                provider_id = provider.id(),
                                attempt = attempt + 1,
                                delay_ms = delay.as_millis() as u64,
                                error = %err,
                                "retrying provider after transient error"
                            );
                            if !delay.is_zero() {
                                tokio::time::sleep(delay).await;
                            }
                            attempt += 1;
                            retry_attempts += 1;
                            continue;
                        }
                        if err.candidate_rejected() || consecutive >= cfg.effective_breaker_threshold() {
                            self.mark_provider_sink(&provider, err.clone());
                        }
                        last_error = Some(err);
                        break;
                    }
                    Err(err) => {
                        self.record_hard_failure(&provider, &err);
                        return Err(err);
                    }
                }
            }
        }

        Err(last_error.unwrap_or(ProviderError::NoHealthyProviderForRole { role: req.role }))
    }

    /// Convenience wrapper returning the [`ProviderStream`] directly.
    pub async fn stream_completion(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        Ok(self.route_stream(req).await?.stream)
    }

    fn select_ordered_candidates(
        &self,
        req: &CanonicalRequest,
        preferred_provider_id: Option<&str>,
    ) -> Result<(Vec<Arc<dyn ModelProvider>>, Duration), ProviderError> {
        let now = Instant::now();
        let mut guard = self.state.write();

        let enforce_local_only =
            guard.config.project_offline_local_only || req.offline_local_only;
        let first_token_timeout = guard.config.first_token_timeout;
        let heterogeneous_review = guard.config.heterogeneous_review;

        let mut raw_pool = guard
            .role_pools
            .get(&req.role)
            .cloned()
            .unwrap_or_default();
        if let Some(id) = preferred_provider_id {
            if let Some(pos) = raw_pool.iter().position(|candidate| candidate.id() == id) {
                let preferred = raw_pool.remove(pos);
                raw_pool.insert(0, preferred);
            } else if let Some(provider) = guard.providers.get(id).cloned() {
                raw_pool.insert(0, provider);
            }
        }

        if raw_pool.is_empty() {
            return Err(ProviderError::NoHealthyProviderForRole { role: req.role });
        }

        // Enforce `offline_local_only` hard privacy lock before considering sticky or health state.
        let mut first_rejected_cloud: Option<(String, String)> = None;
        let mut privacy_allowed = Vec::with_capacity(raw_pool.len());

        for p in raw_pool {
            if enforce_local_only && p.locality() != ProviderLocality::LocalLoopback {
                if first_rejected_cloud.is_none() {
                    first_rejected_cloud = Some((p.id().to_string(), p.endpoint().to_string()));
                }
                // Evict any stale sticky binding pointing to a remote cloud node under privacy lock.
                if let Some(ref sid) = req.session_id
                    && guard
                        .sticky_bindings
                        .get(&(sid.clone(), req.role))
                        .is_some_and(|bound| bound == p.id())
                {
                    guard.sticky_bindings.remove(&(sid.clone(), req.role));
                }
                continue;
            }
            privacy_allowed.push(p);
        }

        if privacy_allowed.is_empty() {
            if let Some((provider_id, endpoint)) = first_rejected_cloud {
                return Err(ProviderError::OfflinePrivacyLockViolation {
                    provider_id,
                    endpoint,
                });
            }
            return Err(ProviderError::NoHealthyProviderForRole { role: req.role });
        }

        // Filter out nodes currently inside active `SinkState` backoff window.
        let healthy: Vec<Arc<dyn ModelProvider>> = privacy_allowed
            .into_iter()
            .filter(|p| {
                guard
                    .sinks
                    .get(p.id())
                    .is_none_or(|sink| now >= sink.sink_until)
            })
            .collect();

        if healthy.is_empty() {
            return Err(ProviderError::NoHealthyProviderForRole { role: req.role });
        }

        let sticky_id = req
            .session_id
            .as_ref()
            .and_then(|sid| guard.sticky_bindings.get(&(sid.clone(), req.role)).cloned());

        // Resolve primary model family for `SubagentReview` heterogeneous critique selection.
        let effective_primary_family: Option<String> = if req.role == ModelRole::SubagentReview
            && heterogeneous_review
        {
            req.primary_model_family.clone().or_else(|| {
                let primary_sticky = req.session_id.as_ref().and_then(|sid| {
                    guard
                        .sticky_bindings
                        .get(&(sid.clone(), ModelRole::SessionPrimary))
                        .cloned()
                });
                let primary_pool = guard.role_pools.get(&ModelRole::SessionPrimary)?;
                if let Some(pid) = primary_sticky
                    && let Some(found) = primary_pool.iter().find(|p| p.id() == pid)
                {
                    return Some(found.model_family().to_string());
                }
                primary_pool.first().map(|p| p.model_family().to_string())
            })
        } else {
            None
        };

        let ordered = if let Some(primary_fam) = effective_primary_family {
            let mut hetero = Vec::new();
            let mut same = Vec::new();
            for p in healthy {
                if !p.model_family().eq_ignore_ascii_case(&primary_fam) {
                    hetero.push(p);
                } else {
                    same.push(p);
                }
            }
            if !hetero.is_empty() {
                Self::promote_sticky(&mut hetero, sticky_id.as_deref());
                hetero.extend(same);
                hetero
            } else {
                Self::promote_sticky(&mut same, sticky_id.as_deref());
                same
            }
        } else {
            let mut candidates = healthy;
            Self::promote_sticky(&mut candidates, sticky_id.as_deref());
            candidates
        };

        Ok((ordered, first_token_timeout))
    }

    fn promote_sticky(candidates: &mut Vec<Arc<dyn ModelProvider>>, sticky_id: Option<&str>) {
        if let Some(sid) = sticky_id
            && let Some(pos) = candidates.iter().position(|p| p.id() == sid)
            && pos > 0
        {
            let chosen = candidates.remove(pos);
            candidates.insert(0, chosen);
        }
    }

    async fn attempt_provider_first_token(
        &self,
        provider: &Arc<dyn ModelProvider>,
        req: &CanonicalRequest,
        first_token_timeout: Duration,
    ) -> Result<(VecDeque<CanonicalStreamChunk>, ProviderStream), ProviderError> {
        let timeout_ms = first_token_timeout.as_millis() as u64;
        let mut req_cloned = req.clone();
        crate::strip_foreign_reasoning(&mut req_cloned.messages, provider.model_family());
        let prov = Arc::clone(provider);

        let timed = tokio::time::timeout(first_token_timeout, async move {
            let mut stream = prov.stream_completion(req_cloned).await?;
            let mut buffered = VecDeque::new();

            while let Some(item) = stream.next().await {
                let chunk = item?;
                let is_ready = chunk.is_substantive_or_terminal();
                buffered.push_back(chunk);
                if is_ready {
                    return Ok((buffered, stream));
                }
            }
            Err(ProviderError::Transport("upstream closed before first output".into()))
        })
        .await;

        match timed {
            Ok(inner_res) => inner_res,
            Err(_) => Err(ProviderError::FirstTokenTimeout { timeout_ms }),
        }
    }

    fn record_provider_healthy(
        &self,
        provider: &Arc<dyn ModelProvider>,
        session_id: Option<&SessionId>,
        role: ModelRole,
    ) {
        let mut guard = self.state.write();
        guard.sinks.remove(provider.id());
        let counters = guard.health.entry(provider.id().to_string()).or_default();
        counters.consecutive_failures = 0;
        counters.total_successes = counters.total_successes.saturating_add(1);
        if let Some(sid) = session_id {
            guard
                .sticky_bindings
                .insert((sid.clone(), role), provider.id().to_string());
        }
    }

    fn record_attempt(&self, provider: &Arc<dyn ModelProvider>) {
        let mut guard = self.state.write();
        let counters = guard.health.entry(provider.id().to_string()).or_default();
        counters.total_requests = counters.total_requests.saturating_add(1);
    }

    /// Records a transient failure and returns the updated consecutive-failure count.
    fn record_transient_failure(&self, provider: &Arc<dyn ModelProvider>, err: &ProviderError) -> u32 {
        let mut guard = self.state.write();
        let counters = guard.health.entry(provider.id().to_string()).or_default();
        counters.consecutive_failures = counters.consecutive_failures.saturating_add(1);
        counters.total_failures = counters.total_failures.saturating_add(1);
        counters.last_error = Some(err.to_string());
        counters.consecutive_failures
    }

    /// Records a non-transient failure (request-level error, not provider unhealthiness): bumps
    /// `total_failures` / `last_error` without touching the consecutive breaker counter.
    fn record_hard_failure(&self, provider: &Arc<dyn ModelProvider>, err: &ProviderError) {
        let mut guard = self.state.write();
        let counters = guard.health.entry(provider.id().to_string()).or_default();
        counters.total_failures = counters.total_failures.saturating_add(1);
        counters.last_error = Some(err.to_string());
    }

    fn mark_provider_sink(&self, provider: &Arc<dyn ModelProvider>, err: ProviderError) {
        let now = Instant::now();
        let mut guard = self.state.write();
        let base = guard.config.base_backoff;
        let max_backoff = guard.config.max_backoff;

        let failures = guard
            .sinks
            .get(provider.id())
            .map_or(1, |prev| prev.consecutive_failures.saturating_add(1));

        let shift = failures.saturating_sub(1).min(20);
        let factor = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
        let computed = base.saturating_mul(factor).min(max_backoff);

        let effective_backoff = computed
            .max(Duration::from_millis(err.retry_after_ms().unwrap_or(0)))
            .min(max_backoff);

        guard.sinks.insert(
            provider.id().to_string(),
            SinkState {
                consecutive_failures: failures,
                backoff_duration: effective_backoff,
                sink_until: now + effective_backoff,
                last_error: err,
            },
        );

        // Evict any sticky bindings pointing to this unhealthy node so subsequent turns migrate cleanly.
        let dead_id = provider.id();
        guard
            .sticky_bindings
            .retain(|_, bound_id| bound_id != dead_id);
    }
}

struct BillingMeteredStream {
    buffered: VecDeque<CanonicalStreamChunk>,
    inner: ProviderStream,
    inner_done: bool,
    recorded: bool,
    billing: Arc<BillingLedger>,
    provider_id: String,
    model_id: String,
    track: ProviderTrack,
    locality: ProviderLocality,
    role: ModelRole,
    session_id: Option<SessionId>,
    project_id: Option<ProjectId>,
    estimated_input_tokens: u64,
    saw_exact_usage: bool,
    exact_usage: TokenUsage,
    output_text_acc: String,
    reasoning_text_acc: String,
    saw_any_output: bool,
}

impl BillingMeteredStream {
    #[allow(clippy::too_many_arguments)]
    fn new(
        buffered: VecDeque<CanonicalStreamChunk>,
        inner: ProviderStream,
        billing: Arc<BillingLedger>,
        provider_id: String,
        model_id: String,
        track: ProviderTrack,
        locality: ProviderLocality,
        role: ModelRole,
        session_id: Option<SessionId>,
        project_id: Option<ProjectId>,
        estimated_input_tokens: u64,
    ) -> Self {
        Self {
            buffered,
            inner,
            inner_done: false,
            recorded: false,
            billing,
            provider_id,
            model_id,
            track,
            locality,
            role,
            session_id,
            project_id,
            estimated_input_tokens,
            saw_exact_usage: false,
            exact_usage: TokenUsage::default(),
            output_text_acc: String::new(),
            reasoning_text_acc: String::new(),
            saw_any_output: false,
        }
    }

    fn observe_chunk(&mut self, chunk: &CanonicalStreamChunk) {
        match chunk {
            CanonicalStreamChunk::TextDelta { text, .. } => {
                self.saw_any_output = true;
                self.output_text_acc.push_str(text);
            }
            CanonicalStreamChunk::ReasoningDelta { text, .. } => {
                self.saw_any_output = true;
                self.reasoning_text_acc.push_str(text);
            }
            CanonicalStreamChunk::ToolCallStart { name, .. } => {
                self.saw_any_output = true;
                self.output_text_acc.push_str(name);
            }
            CanonicalStreamChunk::ToolCallArgumentsDelta {
                arguments_delta, ..
            } => {
                self.saw_any_output = true;
                self.output_text_acc.push_str(arguments_delta);
            }
            CanonicalStreamChunk::UsageDelta { usage } => {
                self.saw_exact_usage = true;
                self.exact_usage.merge_turn_snapshot(usage);
            }
            CanonicalStreamChunk::Finish { .. } => {
                self.saw_any_output = true;
            }
            CanonicalStreamChunk::MessageStart { .. } => {}
        }
    }

    fn finalize_once(&mut self) {
        if self.recorded {
            return;
        }
        self.recorded = true;

        let (precision, usage) = if self.saw_exact_usage {
            (BillingPrecision::ExactUsage, self.exact_usage)
        } else {
            (
                BillingPrecision::Estimated,
                TokenUsage {
                    input_tokens: self.estimated_input_tokens,
                    output_tokens: estimate_text_tokens(&self.output_text_acc),
                    cache_read_tokens: 0,
                    cache_write_tokens: 0,
                    reasoning_tokens: estimate_text_tokens(&self.reasoning_text_acc),
                },
            )
        };

        self.billing.record_turn(
            self.provider_id.clone(),
            self.model_id.clone(),
            self.track,
            self.locality,
            self.role,
            self.session_id.clone(),
            self.project_id.clone(),
            precision,
            usage,
        );
    }
}

impl Stream for BillingMeteredStream {
    type Item = Result<CanonicalStreamChunk, ProviderError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();

        if let Some(chunk) = this.buffered.pop_front() {
            this.observe_chunk(&chunk);
            return Poll::Ready(Some(Ok(chunk)));
        }

        if this.inner_done {
            this.finalize_once();
            return Poll::Ready(None);
        }

        match this.inner.as_mut().poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(chunk))) => {
                this.observe_chunk(&chunk);
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(Some(Err(err))) => {
                this.inner_done = true;
                if this.saw_any_output || this.saw_exact_usage {
                    this.finalize_once();
                }
                Poll::Ready(Some(Err(err)))
            }
            Poll::Ready(None) => {
                this.inner_done = true;
                this.finalize_once();
                Poll::Ready(None)
            }
        }
    }
}

impl Drop for BillingMeteredStream {
    fn drop(&mut self) {
        if (self.saw_any_output || self.saw_exact_usage) && !self.recorded {
            // Drain any already-buffered UsageDelta chunks before recording on early drop.
            while let Some(chunk) = self.buffered.pop_front() {
                self.observe_chunk(&chunk);
            }
            self.finalize_once();
        }
    }
}

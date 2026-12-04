//! `RoleModelRouter`: 5-Role Model Pool, `offline_local_only` Hard Privacy Lock, Session-Sticky
//! Prompt Cache Routing, `FirstTokenTimeout` (12s default) & `429 / 5xx Sink` Exponential Backoff,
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
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::time::Instant;

/// Default `FirstTokenTimeout` (12 seconds) enforced across stream startup + first token arrival.
pub const DEFAULT_FIRST_TOKEN_TIMEOUT: Duration = Duration::from_secs(12);

/// Router policy & resilience configuration.
#[derive(Debug, Clone)]
pub struct RouterConfig {
    pub project_offline_local_only: bool,
    pub first_token_timeout: Duration,
    pub base_backoff: Duration,
    pub max_backoff: Duration,
    pub heterogeneous_review: bool,
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self {
            project_offline_local_only: false,
            first_token_timeout: DEFAULT_FIRST_TOKEN_TIMEOUT,
            base_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(60),
            heterogeneous_review: true,
        }
    }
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
    pub failover_attempts: usize,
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
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct RouterRuntimeState {
    config: RouterConfig,
    role_pools: BTreeMap<ModelRole, Vec<Arc<dyn ModelProvider>>>,
    sticky_bindings: HashMap<(SessionId, ModelRole), String>,
    sinks: HashMap<String, SinkState>,
}

/// High-availability 5-role model router with sticky Prompt Cache affinity, privacy lock
/// enforcement, exponential sink backoff failover, heterogeneous code review routing, and billing.
pub struct RoleModelRouter {
    state: RwLock<RouterRuntimeState>,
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
            state: RwLock::new(RouterRuntimeState {
                config,
                role_pools: BTreeMap::new(),
                sticky_bindings: HashMap::new(),
                sinks: HashMap::new(),
            }),
            billing,
        }
    }

    pub fn billing_ledger(&self) -> &Arc<BillingLedger> {
        &self.billing
    }

    pub fn set_role_pool(&self, role: ModelRole, providers: Vec<Arc<dyn ModelProvider>>) {
        self.state.write().role_pools.insert(role, providers);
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

    /// Routes `req` to the optimal healthy candidate for `req.role`, seamlessly failing over on
    /// `FirstTokenTimeout`, `429 RateLimited`, `Upstream5xx`, or pre-token `Transport` errors.
    pub async fn route_stream(&self, req: CanonicalRequest) -> Result<RoutedStream, ProviderError> {
        let (candidates, first_token_timeout) = self.select_ordered_candidates(&req)?;

        if candidates.is_empty() {
            return Err(ProviderError::NoHealthyProviderForRole { role: req.role });
        }

        let mut last_error: Option<ProviderError> = None;

        for (attempt_idx, provider) in candidates.into_iter().enumerate() {
            match self
                .attempt_provider_first_token(&provider, &req, first_token_timeout)
                .await
            {
                Ok(buffered_and_stream) => {
                    self.record_provider_healthy(&provider, req.session_id.as_ref(), req.role);
                    let metered_stream: ProviderStream = Box::pin(BillingMeteredStream::new(
                        buffered_and_stream.0,
                        buffered_and_stream.1,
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
                        failover_attempts: attempt_idx,
                        stream: metered_stream,
                    });
                }
                Err(err) => {
                    if err.should_sink_and_failover() {
                        self.mark_provider_sink(&provider, err.clone());
                        last_error = Some(err);
                        continue;
                    }
                    return Err(err);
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
    ) -> Result<(Vec<Arc<dyn ModelProvider>>, Duration), ProviderError> {
        let now = Instant::now();
        let mut guard = self.state.write();

        let enforce_local_only =
            guard.config.project_offline_local_only || req.offline_local_only;
        let first_token_timeout = guard.config.first_token_timeout;
        let heterogeneous_review = guard.config.heterogeneous_review;

        let raw_pool = guard
            .role_pools
            .get(&req.role)
            .cloned()
            .unwrap_or_default();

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
        let req_cloned = req.clone();
        let prov = Arc::clone(provider);

        let timed = tokio::time::timeout(first_token_timeout, async move {
            let mut stream = prov.stream_completion(req_cloned).await?;
            let mut buffered = VecDeque::new();

            while let Some(item) = stream.next().await {
                let chunk = item?;
                let is_ready = chunk.is_substantive_or_terminal();
                buffered.push_back(chunk);
                if is_ready {
                    break;
                }
            }

            Ok::<_, ProviderError>((buffered, stream))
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
        if let Some(sid) = session_id {
            guard
                .sticky_bindings
                .insert((sid.clone(), role), provider.id().to_string());
        }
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

        let effective_backoff = match &err {
            ProviderError::RateLimited {
                retry_after_ms: Some(ms),
                ..
            } => computed.max(Duration::from_millis(*ms)),
            _ => computed,
        };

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

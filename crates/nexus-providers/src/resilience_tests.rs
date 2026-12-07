//! Resilience router (retry + backoff + jitter, threshold circuit breaker, health counters) and
//! Magpie gateway tests.

use crate::*;
use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::post,
};
use futures_util::StreamExt;
use nexus_types::{ModelRole, SessionId};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use zeroize::Zeroizing;

struct ScriptedProvider {
    id: String,
    model_id: String,
    family: String,
    /// Errors returned by successive calls; once drained every call succeeds.
    script: Mutex<VecDeque<ProviderError>>,
    /// When set, every call fails with this error (after the script drains).
    always_fail: Option<ProviderError>,
    calls: AtomicUsize,
    usage: Option<TokenUsage>,
}

impl ScriptedProvider {
    fn new(id: &str, script: Vec<ProviderError>) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            model_id: format!("{id}-model"),
            family: format!("{id}-family"),
            script: Mutex::new(script.into()),
            always_fail: None,
            calls: AtomicUsize::new(0),
            usage: None,
        })
    }

    fn failing(id: &str, err: ProviderError) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            model_id: format!("{id}-model"),
            family: format!("{id}-family"),
            script: Mutex::new(VecDeque::new()),
            always_fail: Some(err),
            calls: AtomicUsize::new(0),
            usage: None,
        })
    }

    fn with_usage(id: &str, usage: TokenUsage) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            model_id: format!("{id}-model"),
            family: format!("{id}-family"),
            script: Mutex::new(VecDeque::new()),
            always_fail: None,
            calls: AtomicUsize::new(0),
            usage: Some(usage),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    fn id(&self) -> &str {
        &self.id
    }
    fn model_id(&self) -> &str {
        &self.model_id
    }
    fn model_family(&self) -> &str {
        &self.family
    }
    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }
    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }
    async fn stream_completion(&self, _req: CanonicalRequest) -> Result<ProviderStream, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(err) = self.script.lock().pop_front() {
            return Err(err);
        }
        if let Some(err) = &self.always_fail {
            return Err(err.clone());
        }
        let mut chunks = vec![
            Ok(CanonicalStreamChunk::MessageStart {
                message_id: None,
                model: Some(self.model_id.clone()),
                role: CanonicalRole::Assistant,
            }),
            Ok(CanonicalStreamChunk::TextDelta {
                index: 0,
                text: format!("from-{}", self.id),
            }),
        ];
        if let Some(usage) = self.usage {
            chunks.push(Ok(CanonicalStreamChunk::UsageDelta { usage }));
        }
        chunks.push(Ok(CanonicalStreamChunk::Finish {
            reason: FinishReason::Stop,
        }));
        Ok(Box::pin(tokio_stream::iter(chunks)))
    }
    async fn health_probe(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn e503() -> ProviderError {
    ProviderError::Upstream5xx {
        status: 503,
        message: "unavailable".into(),
    }
}

fn fast_config() -> RouterConfig {
    RouterConfig {
        first_token_timeout: Duration::from_secs(2),
        base_backoff: Duration::from_secs(30),
        max_backoff: Duration::from_secs(60),
        retry_base_delay: Duration::from_millis(1),
        retry_max_delay: Duration::from_millis(5),
        ..RouterConfig::default()
    }
}

fn req() -> CanonicalRequest {
    CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("ping")],
    )
}

async fn drain_text(mut routed: RoutedStream) -> String {
    let mut text = String::new();
    while let Some(item) = routed.next_chunk().await {
        if let CanonicalStreamChunk::TextDelta { text: t, .. } = item.expect("chunk ok") {
            text.push_str(&t);
        }
    }
    text
}

#[tokio::test]
async fn preferred_session_route_clears_sticky_without_reordering_shared_pool() {
    let router = RoleModelRouter::new(fast_config(), Arc::new(BillingLedger::new()));
    let old = ScriptedProvider::new("old", vec![]);
    let new = ScriptedProvider::new("new", vec![]);
    router.set_role_pool(ModelRole::SessionPrimary, vec![old, new]);

    let session_a = SessionId::new();
    let session_b = SessionId::new();
    let mut req_a = req();
    req_a.session_id = Some(session_a.clone());
    assert_eq!(router.route_stream(req_a.clone()).await.unwrap().provider_id, "old");
    router.clear_sticky(&session_a, ModelRole::SessionPrimary);
    assert_eq!(
        router
            .route_stream_with_preferred_provider(req_a, Some("new"))
            .await
            .unwrap()
            .provider_id,
        "new"
    );

    let mut req_b = req();
    req_b.session_id = Some(session_b);
    assert_eq!(router.route_stream(req_b).await.unwrap().provider_id, "old");
}

#[test]
fn router_config_default_preserves_legacy_behaviour() {
    let cfg = RouterConfig::default();
    assert_eq!(cfg.max_retries, 0);
    assert_eq!(cfg.circuit_breaker_threshold, 1);
    assert_eq!(cfg.retry_base_delay, Duration::from_millis(250));
    assert_eq!(cfg.retry_max_delay, Duration::from_secs(8));
    assert!(cfg.retry_jitter);
    assert_eq!(
        RouterConfig {
            circuit_breaker_threshold: 0,
            ..RouterConfig::default()
        }
        .effective_breaker_threshold(),
        1
    );
}

#[test]
fn retry_delay_exponential_jitter_floor_and_cap() {
    let cfg = RouterConfig {
        retry_base_delay: Duration::from_millis(10),
        retry_max_delay: Duration::from_millis(50),
        retry_jitter: false,
        ..RouterConfig::default()
    };
    assert_eq!(cfg.retry_delay_for(0, &e503()), Duration::from_millis(10));
    assert_eq!(cfg.retry_delay_for(1, &e503()), Duration::from_millis(20));
    assert_eq!(cfg.retry_delay_for(2, &e503()), Duration::from_millis(40));
    assert_eq!(cfg.retry_delay_for(3, &e503()), Duration::from_millis(50));
    assert_eq!(cfg.retry_delay_for(40, &e503()), Duration::from_millis(50));

    let rl = |ms| ProviderError::RateLimited {
        retry_after_ms: Some(ms),
        message: "slow down".into(),
    };
    assert_eq!(cfg.retry_delay_for(0, &rl(30)), Duration::from_millis(30));
    assert_eq!(cfg.retry_delay_for(0, &rl(10_000)), Duration::from_millis(50));

    let jittered = RouterConfig {
        retry_jitter: true,
        ..cfg
    };
    for _ in 0..200 {
        let d = jittered.retry_delay_for(2, &e503());
        assert!(d >= Duration::from_millis(20) && d <= Duration::from_millis(40), "{d:?}");
    }
}

#[tokio::test]
async fn retry_then_succeed_on_same_provider() {
    let router = RoleModelRouter::new(
        RouterConfig {
            max_retries: 3,
            ..fast_config()
        },
        Arc::new(BillingLedger::new()),
    );
    let p1 = ScriptedProvider::new("p1", vec![e503(), e503()]);
    let p2 = ScriptedProvider::new("p2", vec![]);
    router.set_role_pool(ModelRole::SessionPrimary, vec![p1.clone(), p2.clone()]);

    let routed = router.route_stream(req()).await.unwrap();
    assert_eq!(routed.provider_id, "p1");
    assert_eq!(routed.retry_attempts, 2);
    assert_eq!(routed.failover_attempts, 0);
    assert_eq!(drain_text(routed).await, "from-p1");
    assert_eq!(p1.calls(), 3);
    assert_eq!(p2.calls(), 0);
    assert!(router.sink_state_for("p1").is_none());

    let h = router.provider_health("p1").unwrap();
    assert_eq!(h.total_requests, 3);
    assert_eq!(h.total_successes, 1);
    assert_eq!(h.total_failures, 2);
    assert_eq!(h.consecutive_failures, 0);
    assert!(h.last_error.unwrap().contains("503"));
    assert!(router.provider_health("p2").is_none());
}

#[tokio::test]
async fn retries_exhausted_fail_over_and_open_breaker() {
    let router = RoleModelRouter::new(
        RouterConfig {
            max_retries: 2,
            circuit_breaker_threshold: 3,
            ..fast_config()
        },
        Arc::new(BillingLedger::new()),
    );
    let p1 = ScriptedProvider::failing("p1", e503());
    let p2 = ScriptedProvider::new("p2", vec![]);
    router.set_role_pool(ModelRole::SessionPrimary, vec![p1.clone(), p2.clone()]);

    let routed = router.route_stream(req()).await.unwrap();
    assert_eq!(routed.provider_id, "p2");
    assert_eq!(routed.failover_attempts, 1);
    assert_eq!(routed.retry_attempts, 2);
    assert_eq!(drain_text(routed).await, "from-p2");
    assert_eq!(p1.calls(), 3);

    let sink = router.sink_state_for("p1").expect("breaker open on p1");
    assert_eq!(sink.backoff_duration, Duration::from_secs(30));

    let snap = router.health_snapshot();
    assert_eq!(snap.len(), 2);
    let e1 = &snap[0];
    assert_eq!(e1.provider_id, "p1");
    assert_eq!(e1.model_id, "p1-model");
    assert_eq!(e1.role, ModelRole::SessionPrimary);
    assert!(e1.in_cooldown);
    assert!(!e1.healthy);
    assert!(e1.cooldown_remaining_ms > 25_000);
    assert_eq!(e1.consecutive_failures, 3);
    assert_eq!(e1.total_requests, 3);
    assert!(e1.last_error.as_deref().unwrap().contains("503"));
    let e2 = &snap[1];
    assert_eq!(e2.provider_id, "p2");
    assert!(e2.healthy && !e2.in_cooldown);
    assert_eq!(e2.total_requests, 1);

    // Breaker-open p1 is filtered out of subsequent selection.
    let routed = router.route_stream(req()).await.unwrap();
    assert_eq!(routed.provider_id, "p2");
    assert_eq!(routed.failover_attempts, 0);
    assert_eq!(p1.calls(), 3);
}

#[tokio::test]
async fn breaker_threshold_counts_across_calls_and_persists_on_same_router() {
    let router = Arc::new(RoleModelRouter::new(
        RouterConfig {
            max_retries: 0,
            circuit_breaker_threshold: 3,
            ..fast_config()
        },
        Arc::new(BillingLedger::new()),
    ));
    let p1 = ScriptedProvider::failing("p1", e503());
    let p2 = ScriptedProvider::new("p2", vec![]);
    router.set_role_pool(ModelRole::SessionPrimary, vec![p1.clone(), p2.clone()]);

    for call in 1..=2u32 {
        let r = Arc::clone(&router);
        let routed = tokio::spawn(async move { r.route_stream(req()).await })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(routed.provider_id, "p2");
        assert_eq!(routed.failover_attempts, 1);
        assert_eq!(routed.retry_attempts, 0);
        drop(routed);
        assert!(
            router.sink_state_for("p1").is_none(),
            "breaker must stay closed below threshold (call {call})"
        );
        let h = router.provider_health("p1").unwrap();
        assert_eq!(h.consecutive_failures, call);
        let entry = &router.health_snapshot()[0];
        assert!(entry.healthy && !entry.in_cooldown);
    }

    let routed = router.route_stream(req()).await.unwrap();
    assert_eq!(routed.provider_id, "p2");
    assert!(router.sink_state_for("p1").is_some(), "breaker opens at 3rd failure");
    assert_eq!(p1.calls(), 3);

    let routed = router.route_stream(req()).await.unwrap();
    assert_eq!(routed.provider_id, "p2");
    assert_eq!(routed.failover_attempts, 0);
    assert_eq!(p1.calls(), 3);

    let h2 = router.provider_health("p2").unwrap();
    assert_eq!(h2.total_requests, 4);
    assert_eq!(h2.total_successes, 4);
}

#[tokio::test]
async fn half_open_success_closes_breaker() {
    let router = RoleModelRouter::new(
        RouterConfig {
            base_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(40),
            ..fast_config()
        },
        Arc::new(BillingLedger::new()),
    );
    let p1 = ScriptedProvider::new("p1", vec![e503()]);
    let p2 = ScriptedProvider::new("p2", vec![]);
    router.set_role_pool(ModelRole::SessionPrimary, vec![p1.clone(), p2.clone()]);

    assert_eq!(router.route_stream(req()).await.unwrap().provider_id, "p2");
    assert!(router.sink_state_for("p1").is_some());
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(router.route_stream(req()).await.unwrap().provider_id, "p1");
    assert!(router.sink_state_for("p1").is_none());
    assert_eq!(router.provider_health("p1").unwrap().consecutive_failures, 0);
}

#[tokio::test]
async fn non_transient_error_returns_immediately_without_retry() {
    let router = RoleModelRouter::new(
        RouterConfig {
            max_retries: 3,
            ..fast_config()
        },
        Arc::new(BillingLedger::new()),
    );
    let p1 = ScriptedProvider::new("p1", vec![ProviderError::Protocol("bad request".into())]);
    let p2 = ScriptedProvider::new("p2", vec![]);
    router.set_role_pool(ModelRole::SessionPrimary, vec![p1.clone(), p2.clone()]);

    let err = router.route_stream(req()).await.unwrap_err();
    assert!(matches!(err, ProviderError::Protocol(_)));
    assert_eq!(p1.calls(), 1);
    assert_eq!(p2.calls(), 0);
    assert!(router.sink_state_for("p1").is_none());
    let h = router.provider_health("p1").unwrap();
    assert_eq!(h.total_requests, 1);
    assert_eq!(h.total_failures, 1);
    assert_eq!(h.consecutive_failures, 0);
}

#[tokio::test]
async fn rate_limited_retry_after_is_a_delay_floor() {
    let router = RoleModelRouter::new(
        RouterConfig {
            max_retries: 1,
            retry_base_delay: Duration::from_millis(1),
            retry_max_delay: Duration::from_secs(1),
            ..fast_config()
        },
        Arc::new(BillingLedger::new()),
    );
    let p1 = ScriptedProvider::new(
        "p1",
        vec![ProviderError::RateLimited {
            retry_after_ms: Some(60),
            message: "slow down".into(),
        }],
    );
    router.set_role_pool(ModelRole::SessionPrimary, vec![p1.clone()]);

    let started = tokio::time::Instant::now();
    let routed = router.route_stream(req()).await.unwrap();
    assert!(started.elapsed() >= Duration::from_millis(60));
    assert_eq!(routed.provider_id, "p1");
    assert_eq!(routed.retry_attempts, 1);
}

#[tokio::test]
async fn health_snapshot_token_totals_and_role_ordering() {
    let ledger = Arc::new(BillingLedger::new());
    ledger.set_model_pricing(
        "p1-model",
        ModelPricing {
            input_usd_per_1m: 1.0,
            output_usd_per_1m: 2.0,
            cache_read_usd_per_1m: 0.0,
            cache_write_usd_per_1m: 0.0,
            reasoning_usd_per_1m: 0.0,
        },
    );
    let router = RoleModelRouter::new(fast_config(), Arc::clone(&ledger));
    let usage = TokenUsage {
        input_tokens: 1_000,
        output_tokens: 500,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
    };
    let p1 = ScriptedProvider::with_usage("p1", usage);
    let review = ScriptedProvider::new("rev", vec![]);
    router.set_role_pool(ModelRole::SubagentReview, vec![review.clone()]);
    router.set_role_pool(ModelRole::SessionPrimary, vec![p1.clone()]);
    assert_eq!(router.role_pool_ids(ModelRole::SessionPrimary), vec!["p1".to_string()]);
    assert!(router.role_pool_ids(ModelRole::BackgroundUtility).is_empty());

    for _ in 0..2 {
        let routed = router.route_stream(req()).await.unwrap();
        assert_eq!(drain_text(routed).await, "from-p1");
    }

    let snap = router.health_snapshot();
    assert_eq!(snap.len(), 2);
    assert_eq!(snap[0].role, ModelRole::SessionPrimary);
    assert_eq!(snap[0].provider_id, "p1");
    assert_eq!(snap[0].total_input_tokens, 2_000);
    assert_eq!(snap[0].total_output_tokens, 1_000);
    assert_eq!(snap[0].total_requests, 2);
    assert!(snap[0].healthy);
    assert_eq!(snap[1].role, ModelRole::SubagentReview);
    assert_eq!(snap[1].provider_id, "rev");
    assert_eq!(snap[1].total_input_tokens, 0);

    let expected = 2.0 * (1_000.0 * 1.0 + 500.0 * 2.0) / 1_000_000.0;
    assert!((router.total_cost_usd() - expected).abs() < 1e-9);

    router.update_config(|c| c.max_retries = 5);
    assert_eq!(router.config().max_retries, 5);

    router.clear_role_pools();
    assert!(router.role_pool_ids(ModelRole::SessionPrimary).is_empty());
    assert!(router.health_snapshot().is_empty());
    // Durable counters survive pool rebuilds.
    assert_eq!(router.provider_health("p1").unwrap().total_successes, 2);
}

#[test]
fn routing_policy_defaults_clamping_and_chain_dedup() {
    let d = RoutingPolicy::from_config_view(&Value::Null);
    assert_eq!(d.session_primary, "auto/deepseek-v4-pro");
    assert_eq!(d.subagent_explore, "auto/deepseek-v4.1-flash");
    assert_eq!(d.subagent_implement, "auto/deepseek-v4-pro");
    assert_eq!(d.subagent_review, "group/kimi-k3.1-pro");
    assert_eq!(d.background_utility, "auto/deepseek-v4.1-flash");
    assert_eq!(
        d.fallback_chain,
        vec!["auto/deepseek-v4-pro", "group/glm-5.4", "group/kimi-k3.1-pro"]
    );
    assert_eq!(d.max_retries, 3);
    assert_eq!(d.circuit_breaker_threshold, 3);
    assert_eq!(d, RoutingPolicy::default());

    assert_eq!(
        d.chain_for(ModelRole::SessionPrimary),
        vec!["auto/deepseek-v4-pro", "group/glm-5.4", "group/kimi-k3.1-pro"]
    );
    assert_eq!(
        d.chain_for(ModelRole::SubagentExplore),
        vec![
            "auto/deepseek-v4.1-flash",
            "auto/deepseek-v4-pro",
            "group/glm-5.4",
            "group/kimi-k3.1-pro"
        ]
    );
    assert_eq!(
        d.chain_for(ModelRole::SubagentReview),
        vec!["group/kimi-k3.1-pro", "auto/deepseek-v4-pro", "group/glm-5.4"]
    );

    let view = json!({
        "routing": {
            "session_primary": "  codex/gpt-6-luna ",
            "subagent_explore": "",
            "subagent_review": "group/glm-5.4",
            "fallback_chain": ["group/glm-5.4", 7, " ", "codex/gpt-6-luna", "group/glm-5.4", "auto/deepseek-v4-pro"],
            "max_retries": 99,
            "circuit_breaker_threshold": 0
        }
    });
    let p = RoutingPolicy::from_config_view(&view);
    assert_eq!(p.session_primary, "codex/gpt-6-luna");
    assert_eq!(p.subagent_explore, "auto/deepseek-v4.1-flash");
    assert_eq!(p.primary_for(ModelRole::SubagentReview), "group/glm-5.4");
    assert_eq!(p.max_retries, 8);
    assert_eq!(p.circuit_breaker_threshold, 1);
    assert_eq!(
        p.chain_for(ModelRole::SessionPrimary),
        vec!["codex/gpt-6-luna", "group/glm-5.4", "auto/deepseek-v4-pro"]
    );

    let p = RoutingPolicy::from_config_view(&json!({
        "routing": { "max_retries": -4, "circuit_breaker_threshold": 42 }
    }));
    assert_eq!(p.max_retries, 0);
    assert_eq!(p.circuit_breaker_threshold, 10);
    let p = RoutingPolicy::from_config_view(&json!({
        "routing": { "max_retries": "2", "circuit_breaker_threshold": 5 }
    }));
    assert_eq!(p.max_retries, 2);
    assert_eq!(p.circuit_breaker_threshold, 5);
}

#[test]
fn magpie_slot_family_and_provider_id_helpers() {
    assert!(is_magpie_model_slot("auto/deepseek-v4-pro"));
    assert!(is_magpie_model_slot("group/glm-5.4"));
    assert!(is_magpie_model_slot("codex/gpt-6-luna"));
    assert!(!is_magpie_model_slot("deepseek-chat"));

    assert_eq!(magpie_model_family("auto/deepseek-v4.1-flash"), "deepseek");
    assert_eq!(magpie_model_family("group/glm-5.4"), "zhipu-glm");
    assert_eq!(magpie_model_family("group/kimi-k3.1-pro"), "moonshot-kimi");
    assert_eq!(magpie_model_family("group/minimax-m3.1-flash"), "minimax");
    assert_eq!(magpie_model_family("codex/gpt-6-luna"), "openai-gpt");
    assert_eq!(magpie_model_family("group/chatgpt-auto"), "openai-gpt");
    assert_eq!(magpie_model_family("group/step-5"), "stepfun");
    assert_eq!(magpie_model_family("auto/unknown"), "magpie-gateway");

    assert_eq!(magpie_provider_id("auto/deepseek-v4-pro"), "magpie/auto/deepseek-v4-pro");
    assert_ne!(
        magpie_provider_id("auto/deepseek-v4-pro"),
        magpie_provider_id("auto/deepseek-v4.1-flash")
    );
    assert_eq!(OpenAiVendor::Magpie.default_family(), "magpie-gateway");

    let cfg = MagpieGatewayConfig {
        base_url: "  ".into(),
        cred_id: MAGPIE_CRED_ID.into(),
        secret_resolver: None,
    };
    assert!(build_magpie_provider(&cfg, "auto/deepseek-v4-pro").is_err());
    let cfg = MagpieGatewayConfig {
        base_url: "http://127.0.0.1:9".into(),
        ..cfg
    };
    let p = build_magpie_provider(&cfg, "group/glm-5.4").unwrap();
    assert_eq!(p.id(), "magpie/group/glm-5.4");
    assert_eq!(p.model_id(), "group/glm-5.4");
    assert_eq!(p.model_family(), "zhipu-glm");
}

#[tokio::test]
async fn magpie_base_url_precedence_and_api_key_env_fallback() {
    assert_eq!(
        resolve_magpie_base_url_from(Some(" http://cfg "), Some("http://env")).as_deref(),
        Some("http://cfg")
    );
    assert_eq!(
        resolve_magpie_base_url_from(Some("   "), Some(" http://env ")).as_deref(),
        Some("http://env")
    );
    assert_eq!(resolve_magpie_base_url_from(None, Some("")), None);
    assert_eq!(resolve_magpie_base_url_from(None, None), None);
    assert_eq!(
        resolve_magpie_base_url(Some("http://explicit")).as_deref(),
        Some("http://explicit")
    );

    assert_eq!(
        LayeredSecretResolver::env_var_candidates(MAGPIE_CRED_ID),
        &["MAGPIE_API_KEY"]
    );
    let resolver = LayeredSecretResolver::env_only().with_env_lookup(|name| {
        (name == "MAGPIE_API_KEY").then(|| Zeroizing::new("mk-env".to_string()))
    });
    assert_eq!(&*resolver.resolve_secret(MAGPIE_CRED_ID).await.unwrap(), "mk-env");
    assert_eq!(
        &*resolver.resolve_secret("providers.magpie.api_key").await.unwrap(),
        "mk-env"
    );
}

#[tokio::test]
async fn magpie_gateway_503_then_sse_succeeds_with_retry() {
    #[derive(Clone, Default)]
    struct GatewayState {
        hits: Arc<AtomicUsize>,
        auth: Arc<Mutex<Vec<String>>>,
        models: Arc<Mutex<Vec<String>>>,
    }

    async fn handler(
        State(st): State<GatewayState>,
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> Response {
        let n = st.hits.fetch_add(1, Ordering::SeqCst);
        if let Some(auth) = headers.get(header::AUTHORIZATION) {
            st.auth.lock().push(auth.to_str().unwrap_or_default().to_string());
        }
        st.models
            .lock()
            .push(body["model"].as_str().unwrap_or_default().to_string());
        if n == 0 {
            return Response::builder()
                .status(StatusCode::SERVICE_UNAVAILABLE)
                .body(Body::from("{\"error\":{\"message\":\"overloaded\"}}"))
                .unwrap();
        }
        let sse = concat!(
            "data: {\"id\":\"c1\",\"model\":\"auto/deepseek-v4-pro\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"magpie \"}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"auto/deepseek-v4-pro\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"auto/deepseek-v4-pro\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":3}}\n\n",
            "data: [DONE]\n\n",
        );
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(Body::from(sse))
            .unwrap()
    }

    let state = GatewayState::default();
    let app = Router::new()
        .route("/v1/chat/completions", post(handler))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let _srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let secrets = Arc::new(InMemorySecretResolver::new());
    secrets.insert(MAGPIE_CRED_ID, "mk-test-key");
    let gateway = MagpieGatewayConfig {
        base_url,
        cred_id: MAGPIE_CRED_ID.into(),
        secret_resolver: Some(secrets),
    };
    let provider = build_magpie_provider(&gateway, "auto/deepseek-v4-pro").unwrap();

    let router = RoleModelRouter::new(
        RouterConfig {
            max_retries: 2,
            circuit_breaker_threshold: 3,
            ..fast_config()
        },
        Arc::new(BillingLedger::new()),
    );
    router.set_role_pool(ModelRole::SessionPrimary, vec![Arc::new(provider)]);

    let routed = router.route_stream(req()).await.unwrap();
    assert_eq!(routed.provider_id, "magpie/auto/deepseek-v4-pro");
    assert_eq!(routed.model_family, "deepseek");
    assert_eq!(routed.retry_attempts, 1);
    assert_eq!(routed.failover_attempts, 0);
    let mut text = String::new();
    let mut stream = routed.stream;
    while let Some(item) = stream.next().await {
        if let CanonicalStreamChunk::TextDelta { text: t, .. } = item.unwrap() {
            text.push_str(&t);
        }
    }
    assert_eq!(text, "magpie ok");

    assert_eq!(state.hits.load(Ordering::SeqCst), 2);
    assert!(state.auth.lock().iter().all(|a| a == "Bearer mk-test-key"));
    assert!(state.models.lock().iter().all(|m| m == "auto/deepseek-v4-pro"));

    let snap = router.health_snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].total_requests, 2);
    assert_eq!(snap[0].consecutive_failures, 0);
    assert!(snap[0].healthy);
    assert_eq!(snap[0].total_input_tokens, 12);
    assert_eq!(snap[0].total_output_tokens, 3);
    let h = router.provider_health("magpie/auto/deepseek-v4-pro").unwrap();
    assert_eq!(h.total_failures, 1);
    assert_eq!(h.total_successes, 1);
}

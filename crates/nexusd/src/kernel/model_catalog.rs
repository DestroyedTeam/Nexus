//! Live Magpie model discovery with a short-lived, ETag-aware cache.

use crate::ecosystem::NexusEcosystemHub;
use nexus_providers::{MAGPIE_CRED_ID, DEFAULT_MAGPIE_BASE_URL, is_magpie_model_slot, magpie_model_family, register_discovered_magpie_models, resolve_magpie_base_url};
use nexus_types::ModelOptionSchema;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct CachedCatalog {
    items: Vec<ModelOptionSchema>,
    etag: Option<String>,
    fetched_at_ms: i64,
}

static CACHE: OnceLock<Mutex<BTreeMap<String, CachedCatalog>>> = OnceLock::new();
static ACTIVE_CATALOG: OnceLock<Mutex<(Option<String>, bool)>> = OnceLock::new();

#[derive(Clone)]
pub(crate) struct CatalogResult {
    pub items: Vec<ModelOptionSchema>,
    pub source: String,
    pub gateway_url: Option<String>,
    pub etag: Option<String>,
    pub fetched_at_ms: i64,
}

/// Looks up a model already fetched by the live catalog without performing network I/O.
pub(crate) fn cached_limits(model_id: &str) -> Option<(u64, u64)> {
    let active = ACTIVE_CATALOG
        .get()
        .map(|state| state.lock().clone())
        .filter(|(_, offline)| !*offline)
        .and_then(|(url, _)| url.clone())?;
    let cache = CACHE.get()?.lock();
    cache.get(&active)?.items.iter().find(|item| item.model_id == model_id && item.context_window > 0 && item.max_output_tokens > 0).map(|item| (item.context_window, item.max_output_tokens))
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

fn models_endpoint(gateway_url: &str) -> String {
    let gateway_url = gateway_url.trim_end_matches('/');
    if gateway_url.ends_with("/v1") {
        format!("{gateway_url}/models")
    } else {
        format!("{gateway_url}/v1/models")
    }
}

fn positive_u64(value: Option<&Value>) -> Option<u64> {
    value.and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok())).filter(|n| *n > 0)
}

fn number(value: Option<&Value>, fallback: u64) -> u64 {
    positive_u64(value).unwrap_or(fallback)
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_number().map(ToString::to_string)))
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn is_forbidden(id: &str) -> bool { !is_magpie_model_slot(id) }

fn from_live(raw: &Value) -> Vec<ModelOptionSchema> {
    let Some(data) = raw.get("data").and_then(Value::as_array) else { return Vec::new(); };
    register_discovered_magpie_models(data.iter().filter_map(|entry| entry.get("id").and_then(Value::as_str)));
    let items: Vec<_> = data.iter().filter_map(|entry| {
        let id = entry.get("id").and_then(Value::as_str)?.trim().to_string();
        if id.is_empty() || is_forbidden(&id) { return None; }
        let owner = entry.get("owned_by").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).unwrap_or("magpie").to_string();
        let input = strings(entry.pointer("/modalities/input"));
        let mut efforts = strings(entry.get("reasoning_levels"));
        if efforts.is_empty() {
            efforts = entry.get("supported_reasoning_levels").and_then(Value::as_array).map(|levels| levels.iter().filter_map(|v| v.get("effort").and_then(Value::as_str).map(str::to_string)).collect()).unwrap_or_default();
        }
        let reasoning = entry.get("reasoning").and_then(Value::as_bool).unwrap_or(false);
        if efforts.is_empty() && reasoning { efforts = ["low", "medium", "high"].iter().map(|s| (*s).to_string()).collect(); }
        let explicit_cache = entry
            .get("supports_prompt_caching")
            .and_then(Value::as_bool);
        let has_cache_pricing = entry.pointer("/pricing/input_cache_read").is_some();
        let family = magpie_model_family(&id);
        let family_supports_cache = matches!(
            family,
            "claude" | "anthropic" | "openai" | "gpt" | "codex" | "deepseek" | "gemini"
        );
        let supports_prompt_caching = explicit_cache.unwrap_or(has_cache_pricing || family_supports_cache);
        Some(ModelOptionSchema {
            model_id: id.clone(), provider: owner.clone(),
            context_window: positive_u64(entry.get("context_window")).or_else(|| positive_u64(entry.get("max_input_tokens"))).or_else(|| positive_u64(entry.get("context_length"))).unwrap_or(128_000),
            max_output_tokens: number(entry.get("max_output_tokens"), 16_384),
            reasoning_efforts: efforts.clone(), service_tiers: Vec::new(), verbosities: Vec::new(),
            supports_thinking_budget: reasoning, supports_vision: input.iter().any(|m| m == "image"), supports_pdf: input.iter().any(|m| m == "pdf"), supports_prompt_caching,
            display_name: text(entry.get("display_name")), owned_by: Some(owner), modalities: (!input.is_empty()).then_some(input),
            supports_reasoning: Some(reasoning), supports_tool_call: entry.get("tool_call").and_then(Value::as_bool),
            pricing_prompt: text(entry.pointer("/pricing/prompt")), pricing_completion: text(entry.pointer("/pricing/completion")), pricing_cache_read: text(entry.pointer("/pricing/input_cache_read")), catalog_source: Some("live".into()),
        })
    }).collect();
    register_discovered_magpie_models(items.iter().map(|item| item.model_id.as_str()));
    items
}

fn fallback_items(h: &NexusEcosystemHub) -> Vec<ModelOptionSchema> {
    let mut out = Vec::new();
    for (provider, model, family) in h.kernel.router.configured_models() {
        if !is_magpie_model_slot(&model) || out.iter().any(|m: &ModelOptionSchema| m.model_id == model) { continue; }
        out.push(ModelOptionSchema {
            model_id: model, provider, context_window: 128_000, max_output_tokens: 16_384,
            reasoning_efforts: vec!["low".into(), "medium".into(), "high".into()], service_tiers: vec!["priority".into()], verbosities: vec!["low".into(), "medium".into(), "high".into()],
            supports_thinking_budget: !family.contains("gpt"), supports_vision: true, supports_pdf: true, supports_prompt_caching: true,
            display_name: None, owned_by: Some(family), modalities: None, supports_reasoning: Some(true), supports_tool_call: Some(true), pricing_prompt: None, pricing_completion: None, pricing_cache_read: None, catalog_source: Some("configured_fallback".into()),
        });
    }
    // Never fabricate stale hardcoded slugs (e.g. `group/chatgpt-auto`) during discovery outages:
    // if no models are configured on the router yet, return the empty catalog truthfully so
    // pre-flight callers fail fast with `MODEL_UNAVAILABLE` instead of hitting upstream HTTP 404.
    out
}

/// Validates a requested model ID against the live (TTL-cached) catalog + configured router
/// models before dispatching a SubAgent or vision call. Returns `Err((code, available_models))`
/// when the slug is absent so callers never waste an upstream HTTP 404 round-trip.
pub(crate) async fn preflight_model(
    h: &NexusEcosystemHub,
    requested_model: &str,
) -> Result<ModelOptionSchema, (String, Vec<String>)> {
    let target = requested_model.trim();
    let catalog = list(h, false).await;
    if let Some(found) = catalog.items.iter().find(|m| m.model_id == target) {
        return Ok(found.clone());
    }
    let available: Vec<String> = catalog.items.into_iter().map(|m| m.model_id).collect();
    Err(("MODEL_UNAVAILABLE".to_string(), available))
}

pub(crate) async fn list(h: &NexusEcosystemHub, force_refresh: bool) -> CatalogResult {
    let view = h.vault.redacted_config_view().unwrap_or_else(|_| serde_json::json!({}));
    let configured = view.pointer("/providers/magpie/base_url").and_then(Value::as_str);
    let gateway_url = resolve_magpie_base_url(configured).unwrap_or_else(|| DEFAULT_MAGPIE_BASE_URL.to_string()).trim_end_matches('/').to_string();
    let offline_local_only = view.pointer("/security/offline_local_only").and_then(Value::as_bool).unwrap_or(false);
    *ACTIVE_CATALOG.get_or_init(|| Mutex::new((None, false))).lock() = (Some(gateway_url.clone()), offline_local_only);
    let models_url = models_endpoint(&gateway_url);
    let now = now_ms();
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let previous = cache.lock().get(&gateway_url).cloned();
    if !force_refresh && previous.as_ref().is_some_and(|c| now.saturating_sub(c.fetched_at_ms) < CACHE_TTL.as_millis() as i64) {
        let c = previous.unwrap();
        return CatalogResult { items: c.items, source: "live".into(), gateway_url: Some(gateway_url), etag: c.etag, fetched_at_ms: c.fetched_at_ms };
    }
    let resolver = h.build_secret_resolver(&view);
    let key = resolver.probe_secret(MAGPIE_CRED_ID).map(|s| s.to_string()).unwrap_or_else(|| "magpie".into());
    let client = match reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(3)).timeout(Duration::from_secs(3)).build() { Ok(c) => c, Err(_) => return fallback(h, gateway_url, previous), };
    let mut request = client.get(models_url).bearer_auth(key);
    if !force_refresh && let Some(etag) = previous.as_ref().and_then(|c| c.etag.as_deref()) { request = request.header(reqwest::header::IF_NONE_MATCH, etag); }
    match request.send().await {
        Ok(resp) if resp.status() == reqwest::StatusCode::NOT_MODIFIED => {
            if let Some(mut c) = previous { c.fetched_at_ms = now; cache.lock().insert(gateway_url.clone(), c.clone()); return CatalogResult { items: c.items, source: "live".into(), gateway_url: Some(gateway_url), etag: c.etag, fetched_at_ms: now }; }
            fallback(h, gateway_url, None)
        }
        Ok(resp) if resp.status().is_success() => {
            let etag = resp.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_string);
            match resp.json::<Value>().await {
                Ok(body) => { let items = from_live(&body); if items.is_empty() { return fallback(h, gateway_url, previous); } let c = CachedCatalog { items: items.clone(), etag: etag.clone(), fetched_at_ms: now }; cache.lock().insert(gateway_url.clone(), c); CatalogResult { items, source: "live".into(), gateway_url: Some(gateway_url), etag, fetched_at_ms: now } }
                Err(_) => fallback(h, gateway_url, previous),
            }
        }
        _ => fallback(h, gateway_url, previous),
    }
}

fn fallback(h: &NexusEcosystemHub, gateway_url: String, previous: Option<CachedCatalog>) -> CatalogResult {
    let items = previous.map(|c| c.items).unwrap_or_else(|| fallback_items(h));
    CatalogResult { items, source: "fallback".into(), gateway_url: Some(gateway_url), etag: None, fetched_at_ms: now_ms() }
}

#[cfg(test)]
mod tests {
    use super::models_endpoint;

    #[test]
    fn models_endpoint_normalizes_v1() {
        assert_eq!(models_endpoint("http://127.0.0.1:3333"), "http://127.0.0.1:3333/v1/models");
        assert_eq!(models_endpoint("http://127.0.0.1:3333/v1"), "http://127.0.0.1:3333/v1/models");
    }
}

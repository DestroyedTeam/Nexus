//! Magpie OpenAI-compatible gateway support: model-slot helpers (`auto/*`, `group/*`, `codex/*`),
//! per-slot [`OpenAiCompatibleProvider`] construction, and `routing.*` policy parsing from a vault
//! redacted config JSON view.

use crate::track_a::{OpenAiCompatibleConfig, OpenAiCompatibleProvider, OpenAiVendor, OpenAiWireMode};
use crate::traits::{ProviderError, SecretEnvelopeResolver};
use nexus_types::ModelRole;
use serde_json::Value;
use std::sync::Arc;

/// Vault credential id holding the Magpie gateway API key (env fallback: `MAGPIE_API_KEY`).
pub const MAGPIE_CRED_ID: &str = "magpie.api_key";
/// Environment variable consulted when no gateway base URL is configured.
pub const MAGPIE_BASE_URL_ENV: &str = "MAGPIE_BASE_URL";
/// Provider id prefix for Magpie gateway model slots (`magpie/<model_slot>`).
pub const MAGPIE_PROVIDER_PREFIX: &str = "magpie";

const DEFAULT_SESSION_PRIMARY: &str = "auto/deepseek-v4-pro";
const DEFAULT_SUBAGENT_EXPLORE: &str = "auto/deepseek-v4.1-flash";
const DEFAULT_SUBAGENT_IMPLEMENT: &str = "auto/deepseek-v4-pro";
const DEFAULT_SUBAGENT_REVIEW: &str = "group/kimi-k3.1-pro";
const DEFAULT_BACKGROUND_UTILITY: &str = "auto/deepseek-v4.1-flash";
const DEFAULT_FALLBACK_CHAIN: [&str; 3] =
    ["auto/deepseek-v4-pro", "group/glm-5.4", "group/kimi-k3.1-pro"];
const DEFAULT_MAX_RETRIES: u32 = 3;
const MAX_MAX_RETRIES: u32 = 8;
const DEFAULT_BREAKER_THRESHOLD: u32 = 3;
const MAX_BREAKER_THRESHOLD: u32 = 10;

/// Resolves the gateway base URL: non-empty trimmed `config_value`, else non-empty
/// `MAGPIE_BASE_URL` environment variable, else `None`.
pub fn resolve_magpie_base_url(config_value: Option<&str>) -> Option<String> {
    resolve_magpie_base_url_from(config_value, std::env::var(MAGPIE_BASE_URL_ENV).ok().as_deref())
}

/// Pure variant of [`resolve_magpie_base_url`] with an injected environment value (test-friendly).
pub fn resolve_magpie_base_url_from(
    config_value: Option<&str>,
    env_value: Option<&str>,
) -> Option<String> {
    config_value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or_else(|| env_value.map(str::trim).filter(|v| !v.is_empty()))
        .map(str::to_string)
}

/// Returns `true` for Magpie gateway model slots (`auto/…`, `group/…`, `codex/…`).
pub fn is_magpie_model_slot(model_id: &str) -> bool {
    let id = model_id.trim();
    ["auto/", "group/", "codex/"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

/// Maps a gateway model slot onto its upstream model family (used for heterogeneous review).
pub fn magpie_model_family(model_id: &str) -> &'static str {
    let lower = model_id.to_ascii_lowercase();
    if lower.contains("deepseek") {
        "deepseek"
    } else if lower.contains("glm") {
        "zhipu-glm"
    } else if lower.contains("kimi") {
        "moonshot-kimi"
    } else if lower.contains("minimax") {
        "minimax"
    } else if lower.contains("gpt") || lower.contains("codex") {
        "openai-gpt"
    } else if lower.contains("step") {
        "stepfun"
    } else {
        "magpie-gateway"
    }
}

/// Unique provider id per model slot (`magpie/<model_slot>`), so sink / sticky / health state is
/// keyed per slot.
pub fn magpie_provider_id(model_id: &str) -> String {
    format!("{MAGPIE_PROVIDER_PREFIX}/{}", model_id.trim())
}

/// Shared Magpie gateway connection settings.
#[derive(Clone)]
pub struct MagpieGatewayConfig {
    pub base_url: String,
    pub cred_id: String,
    pub secret_resolver: Option<Arc<dyn SecretEnvelopeResolver>>,
}

impl std::fmt::Debug for MagpieGatewayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MagpieGatewayConfig")
            .field("base_url", &self.base_url)
            .field("cred_id", &self.cred_id)
            .field("secret_resolver", &self.secret_resolver.is_some())
            .finish()
    }
}

/// Builds an [`OpenAiCompatibleProvider`] (Chat Completions wire, `OpenAiVendor::Magpie`) for one
/// gateway model slot.
pub fn build_magpie_provider(
    cfg: &MagpieGatewayConfig,
    model_id: &str,
) -> Result<OpenAiCompatibleProvider, ProviderError> {
    let base_url = cfg.base_url.trim();
    if base_url.is_empty() {
        return Err(ProviderError::Protocol(
            "magpie gateway base_url is empty".to_string(),
        ));
    }
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return Err(ProviderError::Protocol(
            "magpie gateway model slot is empty".to_string(),
        ));
    }
    let cred_id = cfg.cred_id.trim();
    OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
        id: magpie_provider_id(model_id),
        model_id: model_id.to_string(),
        model_family: magpie_model_family(model_id).to_string(),
        base_url: base_url.to_string(),
        wire_mode: OpenAiWireMode::ChatCompletions,
        vendor: OpenAiVendor::Magpie,
        cred_id: (!cred_id.is_empty()).then(|| cred_id.to_string()),
        secret_resolver: cfg.secret_resolver.clone(),
    })
}

/// Parsed `routing.*` policy from a vault redacted config JSON view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingPolicy {
    pub session_primary: String,
    pub subagent_explore: String,
    pub subagent_implement: String,
    pub subagent_review: String,
    pub background_utility: String,
    pub fallback_chain: Vec<String>,
    pub max_retries: u32,
    pub circuit_breaker_threshold: u32,
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self::from_config_view(&Value::Null)
    }
}

fn pointer_str(view: &Value, ptr: &str, default: &str) -> String {
    view.pointer(ptr)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
        .to_string()
}

fn pointer_u32_clamped(view: &Value, ptr: &str, default: u32, min: u32, max: u32) -> u32 {
    let raw: Option<i128> = view.pointer(ptr).and_then(|v| match v {
        Value::Number(n) => n
            .as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i128)),
        Value::String(s) => s.trim().parse::<i128>().ok(),
        _ => None,
    });
    match raw {
        Some(v) => v.clamp(i128::from(min), i128::from(max)) as u32,
        None => default,
    }
}

impl RoutingPolicy {
    /// Parses `/routing/*` keys, applying defaults for missing / empty values and clamping
    /// `max_retries` to `0..=8` and `circuit_breaker_threshold` to `1..=10`. An explicitly provided
    /// `fallback_chain` array is honoured (non-string / blank entries dropped); a missing or
    /// non-array value falls back to the default chain.
    pub fn from_config_view(view: &Value) -> Self {
        let fallback_chain = match view.pointer("/routing/fallback_chain") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            _ => DEFAULT_FALLBACK_CHAIN.iter().map(|s| s.to_string()).collect(),
        };
        Self {
            session_primary: pointer_str(view, "/routing/session_primary", DEFAULT_SESSION_PRIMARY),
            subagent_explore: pointer_str(
                view,
                "/routing/subagent_explore",
                DEFAULT_SUBAGENT_EXPLORE,
            ),
            subagent_implement: pointer_str(
                view,
                "/routing/subagent_implement",
                DEFAULT_SUBAGENT_IMPLEMENT,
            ),
            subagent_review: pointer_str(view, "/routing/subagent_review", DEFAULT_SUBAGENT_REVIEW),
            background_utility: pointer_str(
                view,
                "/routing/background_utility",
                DEFAULT_BACKGROUND_UTILITY,
            ),
            fallback_chain,
            max_retries: pointer_u32_clamped(
                view,
                "/routing/max_retries",
                DEFAULT_MAX_RETRIES,
                0,
                MAX_MAX_RETRIES,
            ),
            circuit_breaker_threshold: pointer_u32_clamped(
                view,
                "/routing/circuit_breaker_threshold",
                DEFAULT_BREAKER_THRESHOLD,
                1,
                MAX_BREAKER_THRESHOLD,
            ),
        }
    }

    /// Primary model slot configured for `role`.
    pub fn primary_for(&self, role: ModelRole) -> &str {
        match role {
            ModelRole::SessionPrimary => &self.session_primary,
            ModelRole::SubagentExplore => &self.subagent_explore,
            ModelRole::SubagentImplement => &self.subagent_implement,
            ModelRole::SubagentReview => &self.subagent_review,
            ModelRole::BackgroundUtility => &self.background_utility,
        }
    }

    /// Ordered, de-duplicated model slot chain for a role: role primary first, then
    /// `fallback_chain` entries.
    pub fn chain_for(&self, role: ModelRole) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(1 + self.fallback_chain.len());
        for slot in std::iter::once(self.primary_for(role)).chain(self.fallback_chain.iter().map(String::as_str)) {
            let slot = slot.trim();
            if !slot.is_empty() && !out.iter().any(|s| s == slot) {
                out.push(slot.to_string());
            }
        }
        out
    }
}

//! T2 Ecosystem (`nexus-providers`):
//! - Canonical Streaming Message IR (`ir`) & Cross-Turn DeepSeek `reasoning_content` Sanitizer
//! - Provider & Subscription Connector Traits + `SecretEnvelopeResolver` (`traits`)
//! - UTF-8-Safe Incremental SSE Parser (`sse`)
//! - Track A Native HTTP Drivers (`track_a`: OpenAI Responses & Chat, DeepSeek/GLM/Kimi/MiniMax/OpenRouter,
//!   Anthropic Messages with `thinking + signature` & `cache_control`, Gemini `streamGenerateContent`,
//!   and loopback-locked Ollama & Apple Silicon MLX)
//! - Track B Compliant Subscription Connectors (`track_b`: `SingleflightRefreshGroup`,
//!   `DuplicateAuthSnapshotRegistry`, `CodexAppServerConnector`, `ClaudeOfficialAcpConnector`)
//! - Sticky-Cache 5-Role HA Router with retry/backoff + circuit breaker (`router`) &
//!   Exact/Estimated `BillingLedger` (`billing`)
//! - Magpie OpenAI-compatible gateway helpers & `routing.*` policy parsing (`magpie`)

pub const CRATE_NAME: &str = "nexus-providers";

pub mod billing;
pub mod ir;
pub mod magpie;
pub mod router;
pub mod sse;
pub mod track_a;
pub mod track_b;
pub mod traits;

#[cfg(test)]
mod resilience_tests;
#[cfg(test)]
mod tests;

pub use billing::{
    BillingLedger, BillingPrecision, BillingRecord, BillingTotals, ModelPricing,
    estimate_request_input_tokens, estimate_text_tokens,
};
pub use ir::{
    CacheControl, CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole,
    CanonicalStreamChunk, CanonicalToolSpec, FinishReason, StreamAccumulator, TokenUsage,
    sanitize_for_deepseek_wire, same_reasoning_family, strip_foreign_reasoning,
};
pub use magpie::{
    DEFAULT_MAGPIE_BASE_URL, MAGPIE_BASE_URL_ENV, MAGPIE_CRED_ID, MAGPIE_PROVIDER_PREFIX, MagpieGatewayConfig, RoutingPolicy,
    build_magpie_provider, discovered_magpie_models_snapshot, is_discovered_magpie_model, is_magpie_model_slot, magpie_model_family,
    magpie_provider_id, register_discovered_magpie_models,
    resolve_magpie_base_url, resolve_magpie_base_url_from,
};
pub use router::{
    DEFAULT_FIRST_TOKEN_TIMEOUT, ProviderHealthCounters, RoleModelRouter, RoutedStream,
    RouterConfig, SinkState,
};
pub use sse::{SseEventStream, SseFrame, SseParser};
pub use track_a::{
    AnthropicMessagesConfig, AnthropicMessagesProvider, GeminiConfig, GeminiProvider,
    LocalEngineKind, LocalInferenceProvider, OpenAiCompatibleConfig, OpenAiCompatibleProvider,
    OpenAiVendor, OpenAiWireMode, validate_loopback_endpoint,
};
pub use track_b::{
    ClaudeAcpTransport, ClaudeCliAcpTransport, ClaudeOfficialAcpConfig, ClaudeOfficialAcpConnector,
    CodexAppServerConfig, CodexAppServerConnector, CodexCliRpcTransport, CodexRpcTransport,
    DuplicateAuthSnapshotRegistry, RegisteredSnapshotEntry, SingleflightRefreshGroup,
};
pub use traits::{
    AuthLease, EnvAndCallbackSecretResolver, FnSecretResolver, InMemorySecretResolver,
    LayeredSecretResolver, ModelProvider, ProviderError, ProviderLocality, ProviderStream,
    ProviderTrack, SecretEnvelopeResolver, SecretLookupFn, SubscriptionConnector, SubscriptionKind,
};
pub use zeroize::Zeroizing;

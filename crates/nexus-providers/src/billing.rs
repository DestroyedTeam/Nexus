//! Exact & Estimated Token Cost Accounting (`BillingLedger`), Track B `$0` marginal subscription
//! accounting with shadow API cost tracking, and deterministic UTF-8 + CJK token estimation.

use crate::ir::{CanonicalContentPart, CanonicalRequest, TokenUsage};
use crate::traits::{ProviderLocality, ProviderTrack};
use nexus_types::{ModelRole, ProjectId, SessionId};
use parking_lot::RwLock;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const NANO_USD_PER_USD: f64 = 1_000_000_000.0;

/// Indicates whether a turn's token usage came from upstream wire telemetry or local estimation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BillingPrecision {
    ExactUsage,
    Estimated,
}

/// Per-1M-token USD pricing entry for a model or model family.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelPricing {
    pub input_usd_per_1m: f64,
    pub output_usd_per_1m: f64,
    pub cache_read_usd_per_1m: f64,
    pub cache_write_usd_per_1m: f64,
    pub reasoning_usd_per_1m: f64,
}

impl ModelPricing {
    pub const fn zero() -> Self {
        Self {
            input_usd_per_1m: 0.0,
            output_usd_per_1m: 0.0,
            cache_read_usd_per_1m: 0.0,
            cache_write_usd_per_1m: 0.0,
            reasoning_usd_per_1m: 0.0,
        }
    }

    pub fn compute_nano_usd(&self, usage: &TokenUsage) -> u128 {
        let input = (usage.input_tokens as f64) * (self.input_usd_per_1m / 1_000_000.0);
        let output = (usage.output_tokens as f64) * (self.output_usd_per_1m / 1_000_000.0);
        let cache_read =
            (usage.cache_read_tokens as f64) * (self.cache_read_usd_per_1m / 1_000_000.0);
        let cache_write =
            (usage.cache_write_tokens as f64) * (self.cache_write_usd_per_1m / 1_000_000.0);
        let reasoning =
            (usage.reasoning_tokens as f64) * (self.reasoning_usd_per_1m / 1_000_000.0);
        let total_usd = input + output + cache_read + cache_write + reasoning;
        if total_usd <= 0.0 {
            0
        } else {
            (total_usd * NANO_USD_PER_USD).round() as u128
        }
    }

    pub fn compute_usd(&self, usage: &TokenUsage) -> f64 {
        (self.compute_nano_usd(usage) as f64) / NANO_USD_PER_USD
    }
}

/// Immutable ledger record emitted at the completion of a model stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BillingRecord {
    pub provider_id: String,
    pub model_id: String,
    pub track: ProviderTrack,
    pub locality: ProviderLocality,
    pub role: ModelRole,
    pub session_id: Option<SessionId>,
    pub project_id: Option<ProjectId>,
    pub precision: BillingPrecision,
    pub usage: TokenUsage,
    /// Actual marginal USD cost billed (`0.0` for Track B subscriptions and LocalLoopback engines).
    pub billed_cost_usd: f64,
    /// Equivalent Track A API list-price USD cost (`> 0.0` for Track B to quantify subscription ROI).
    pub shadow_api_cost_usd: f64,
}

/// Aggregated usage and cost roll-up by `SessionId`, `ProjectId`, `ModelRole`, or globally.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BillingTotals {
    pub record_count: u64,
    pub exact_count: u64,
    pub estimated_count: u64,
    pub usage: TokenUsage,
    pub billed_cost_usd: f64,
    pub shadow_api_cost_usd: f64,
}

#[derive(Default)]
struct InternalAccumulator {
    record_count: u64,
    exact_count: u64,
    estimated_count: u64,
    usage: TokenUsage,
    billed_nano_usd: u128,
    shadow_nano_usd: u128,
}

impl InternalAccumulator {
    fn apply(&mut self, precision: BillingPrecision, usage: &TokenUsage, billed_nano: u128, shadow_nano: u128) {
        self.record_count += 1;
        match precision {
            BillingPrecision::ExactUsage => self.exact_count += 1,
            BillingPrecision::Estimated => self.estimated_count += 1,
        }
        self.usage.add_assign_turn(usage);
        self.billed_nano_usd = self.billed_nano_usd.saturating_add(billed_nano);
        self.shadow_nano_usd = self.shadow_nano_usd.saturating_add(shadow_nano);
    }

    fn to_public(&self) -> BillingTotals {
        BillingTotals {
            record_count: self.record_count,
            exact_count: self.exact_count,
            estimated_count: self.estimated_count,
            usage: self.usage,
            billed_cost_usd: (self.billed_nano_usd as f64) / NANO_USD_PER_USD,
            shadow_api_cost_usd: (self.shadow_nano_usd as f64) / NANO_USD_PER_USD,
        }
    }
}

fn is_cjk_or_east_asian_char(ch: char) -> bool {
    let code = ch as u32;
    matches!(
        code,
        0x2E80..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
            | 0x20000..=0x2EBFF
    )
}

/// Deterministic fallback token estimator over mixed UTF-8 + CJK text (~1.5 tokens per CJK char
/// and ~1 token per 4 UTF-8 bytes for Latin/ASCII/code).
pub fn estimate_text_tokens(text: &str) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut cjk_chars: u64 = 0;
    let mut other_utf8_bytes: u64 = 0;
    for ch in text.chars() {
        if is_cjk_or_east_asian_char(ch) {
            cjk_chars += 1;
        } else {
            other_utf8_bytes += ch.len_utf8() as u64;
        }
    }
    let cjk_tokens = (cjk_chars * 3).div_ceil(2);
    let other_tokens = other_utf8_bytes.div_ceil(4);
    (cjk_tokens + other_tokens).max(1)
}

/// Deterministically estimates total prompt input tokens for a [`CanonicalRequest`].
pub fn estimate_request_input_tokens(req: &CanonicalRequest) -> u64 {
    let mut total: u64 = 0;
    for msg in &req.messages {
        // Per-message role/framing overhead
        total += 4;
        for part in &msg.parts {
            match part {
                CanonicalContentPart::Text { text, .. } => {
                    total += estimate_text_tokens(text);
                }
                CanonicalContentPart::Reasoning { text, .. } => {
                    total += estimate_text_tokens(text);
                }
                CanonicalContentPart::Image { .. } => {
                    total += 256;
                }
                CanonicalContentPart::ToolCall {
                    name,
                    arguments_json,
                    ..
                } => {
                    total += estimate_text_tokens(name) + estimate_text_tokens(arguments_json) + 4;
                }
                CanonicalContentPart::ToolResult { content, .. } => {
                    total += estimate_text_tokens(content) + 4;
                }
            }
        }
    }
    for tool in &req.tools {
        total += estimate_text_tokens(&tool.name)
            + estimate_text_tokens(&tool.description)
            + estimate_text_tokens(&tool.input_schema.to_string())
            + 8;
    }
    total.max(1)
}

#[derive(Default)]
struct LedgerState {
    pricing_table: BTreeMap<String, ModelPricing>,
    records: Vec<BillingRecord>,
    by_session: BTreeMap<SessionId, InternalAccumulator>,
    by_project: BTreeMap<ProjectId, InternalAccumulator>,
    by_role: BTreeMap<ModelRole, InternalAccumulator>,
    overall: InternalAccumulator,
}

/// Thread-safe exact & estimated cost ledger aggregating usage across sessions, projects, and roles.
pub struct BillingLedger {
    state: RwLock<LedgerState>,
}

impl Default for BillingLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl BillingLedger {
    pub fn new() -> Self {
        let ledger = Self {
            state: RwLock::new(LedgerState::default()),
        };
        ledger.install_default_pricing();
        ledger
    }

    fn install_default_pricing(&self) {
        // Representative per-1M USD defaults; callers may override any model via `set_model_pricing`.
        self.set_model_pricing(
            "claude-sonnet-4-5",
            ModelPricing {
                input_usd_per_1m: 3.0,
                output_usd_per_1m: 15.0,
                cache_read_usd_per_1m: 0.30,
                cache_write_usd_per_1m: 3.75,
                reasoning_usd_per_1m: 15.0,
            },
        );
        self.set_model_pricing(
            "claude-opus-4-6",
            ModelPricing {
                input_usd_per_1m: 15.0,
                output_usd_per_1m: 75.0,
                cache_read_usd_per_1m: 1.50,
                cache_write_usd_per_1m: 18.75,
                reasoning_usd_per_1m: 75.0,
            },
        );
        self.set_model_pricing(
            "gpt-5",
            ModelPricing {
                input_usd_per_1m: 2.50,
                output_usd_per_1m: 10.0,
                cache_read_usd_per_1m: 0.25,
                cache_write_usd_per_1m: 0.0,
                reasoning_usd_per_1m: 10.0,
            },
        );
        self.set_model_pricing(
            "deepseek-reasoner",
            ModelPricing {
                input_usd_per_1m: 0.55,
                output_usd_per_1m: 2.19,
                cache_read_usd_per_1m: 0.14,
                cache_write_usd_per_1m: 0.55,
                reasoning_usd_per_1m: 2.19,
            },
        );
        self.set_model_pricing(
            "gemini-2.5-pro",
            ModelPricing {
                input_usd_per_1m: 1.25,
                output_usd_per_1m: 10.0,
                cache_read_usd_per_1m: 0.31,
                cache_write_usd_per_1m: 0.0,
                reasoning_usd_per_1m: 10.0,
            },
        );
    }

    pub fn set_model_pricing(&self, model_id: impl Into<String>, pricing: ModelPricing) {
        self.state
            .write()
            .pricing_table
            .insert(model_id.into(), pricing);
    }

    pub fn resolve_pricing(&self, model_id: &str, locality: ProviderLocality) -> ModelPricing {
        if locality == ProviderLocality::LocalLoopback {
            return ModelPricing::zero();
        }
        let guard = self.state.read();
        if let Some(exact) = guard.pricing_table.get(model_id) {
            return *exact;
        }
        let lower = model_id.to_ascii_lowercase();
        for (k, v) in &guard.pricing_table {
            if lower.starts_with(&k.to_ascii_lowercase()) {
                return *v;
            }
        }
        // Conservative fallback cloud pricing when custom model has not been explicitly registered.
        ModelPricing {
            input_usd_per_1m: 1.0,
            output_usd_per_1m: 4.0,
            cache_read_usd_per_1m: 0.10,
            cache_write_usd_per_1m: 1.25,
            reasoning_usd_per_1m: 4.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_turn(
        &self,
        provider_id: impl Into<String>,
        model_id: impl Into<String>,
        track: ProviderTrack,
        locality: ProviderLocality,
        role: ModelRole,
        session_id: Option<SessionId>,
        project_id: Option<ProjectId>,
        precision: BillingPrecision,
        usage: TokenUsage,
    ) -> BillingRecord {
        let provider_id = provider_id.into();
        let model_id = model_id.into();
        let pricing = self.resolve_pricing(&model_id, locality);

        let shadow_nano = if locality == ProviderLocality::LocalLoopback {
            0
        } else {
            pricing.compute_nano_usd(&usage)
        };
        let billed_nano = match (locality, track) {
            (ProviderLocality::LocalLoopback, _) => 0,
            (_, ProviderTrack::TrackBSubscriptionConnector) => 0,
            (ProviderLocality::RemoteCloud, ProviderTrack::TrackADirectHttp) => shadow_nano,
        };

        let record = BillingRecord {
            provider_id,
            model_id,
            track,
            locality,
            role,
            session_id: session_id.clone(),
            project_id: project_id.clone(),
            precision,
            usage,
            billed_cost_usd: (billed_nano as f64) / NANO_USD_PER_USD,
            shadow_api_cost_usd: (shadow_nano as f64) / NANO_USD_PER_USD,
        };

        let mut guard = self.state.write();
        if let Some(sid) = session_id {
            guard
                .by_session
                .entry(sid)
                .or_default()
                .apply(precision, &usage, billed_nano, shadow_nano);
        }
        if let Some(pid) = project_id {
            guard
                .by_project
                .entry(pid)
                .or_default()
                .apply(precision, &usage, billed_nano, shadow_nano);
        }
        guard
            .by_role
            .entry(role)
            .or_default()
            .apply(precision, &usage, billed_nano, shadow_nano);
        guard
            .overall
            .apply(precision, &usage, billed_nano, shadow_nano);
        guard.records.push(record.clone());

        record
    }

    /// Convenience helper recording a stream that terminated without upstream `TokenUsage` metadata
    /// using the deterministic UTF-8 + CJK estimator.
    #[allow(clippy::too_many_arguments)]
    pub fn record_estimated_from_text(
        &self,
        provider_id: impl Into<String>,
        model_id: impl Into<String>,
        track: ProviderTrack,
        locality: ProviderLocality,
        req: &CanonicalRequest,
        output_text: &str,
        reasoning_text: &str,
    ) -> BillingRecord {
        let usage = TokenUsage {
            input_tokens: estimate_request_input_tokens(req),
            output_tokens: estimate_text_tokens(output_text),
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: estimate_text_tokens(reasoning_text),
        };
        self.record_turn(
            provider_id,
            model_id,
            track,
            locality,
            req.role,
            req.session_id.clone(),
            req.project_id.clone(),
            BillingPrecision::Estimated,
            usage,
        )
    }

    pub fn totals_for_session(&self, session_id: &SessionId) -> BillingTotals {
        self.state
            .read()
            .by_session
            .get(session_id)
            .map(InternalAccumulator::to_public)
            .unwrap_or_default()
    }

    pub fn totals_for_project(&self, project_id: &ProjectId) -> BillingTotals {
        self.state
            .read()
            .by_project
            .get(project_id)
            .map(InternalAccumulator::to_public)
            .unwrap_or_default()
    }

    pub fn totals_for_role(&self, role: ModelRole) -> BillingTotals {
        self.state
            .read()
            .by_role
            .get(&role)
            .map(InternalAccumulator::to_public)
            .unwrap_or_default()
    }

    pub fn overall_totals(&self) -> BillingTotals {
        self.state.read().overall.to_public()
    }

    pub fn records(&self) -> Vec<BillingRecord> {
        self.state.read().records.clone()
    }
}

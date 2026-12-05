//! Canonical Streaming Message IR (`CanonicalMessageIR`, `CanonicalStreamChunk`, `CanonicalRequest`)
//! and provider-specific wire sanitizers (such as DeepSeek cross-turn `reasoning_content` stripping).

use nexus_types::{ModelRole, ProjectId, SessionId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Normalized conversational role across OpenAI, Anthropic, Gemini, DeepSeek, and local engines.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalRole {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

/// Prompt-cache hint attached to system instructions, tool catalogs, or message content blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CacheControl {
    Ephemeral {
        #[serde(skip_serializing_if = "Option::is_none")]
        ttl_seconds: Option<u32>,
    },
}

impl CacheControl {
    pub fn ephemeral() -> Self {
        Self::Ephemeral { ttl_seconds: None }
    }

    pub fn ephemeral_with_ttl(ttl_seconds: u32) -> Self {
        Self::Ephemeral {
            ttl_seconds: Some(ttl_seconds),
        }
    }
}

/// Lossless content block inside a [`CanonicalMessageIR`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CanonicalContentPart {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
    /// Losslessly preserves Anthropic `thinking + signature` / `redacted_thinking`,
    /// OpenAI Responses `reasoning` summary + encrypted payload, Gemini `thought` +
    /// `thoughtSignature`, and DeepSeek `reasoning_content`.
    Reasoning {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        redacted_payload: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_origin: Option<String>,
    },
    Image {
        media_type: String,
        base64_or_url: String,
        is_url: bool,
    },
    ToolCall {
        call_id: String,
        name: String,
        arguments_json: String,
    },
    ToolResult {
        call_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        content: String,
        #[serde(default)]
        is_error: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
}

/// Canonical multi-part message stored in session memory and projected onto provider wires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CanonicalMessageIR {
    pub role: CanonicalRole,
    pub parts: Vec<CanonicalContentPart>,
}

impl CanonicalMessageIR {
    pub fn new(role: CanonicalRole, parts: Vec<CanonicalContentPart>) -> Self {
        Self { role, parts }
    }

    pub fn system_text(text: impl Into<String>) -> Self {
        Self {
            role: CanonicalRole::System,
            parts: vec![CanonicalContentPart::Text {
                text: text.into(),
                cache_control: None,
            }],
        }
    }

    pub fn developer_text(text: impl Into<String>) -> Self {
        Self {
            role: CanonicalRole::Developer,
            parts: vec![CanonicalContentPart::Text {
                text: text.into(),
                cache_control: None,
            }],
        }
    }

    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: CanonicalRole::User,
            parts: vec![CanonicalContentPart::Text {
                text: text.into(),
                cache_control: None,
            }],
        }
    }

    pub fn assistant_text(text: impl Into<String>) -> Self {
        Self {
            role: CanonicalRole::Assistant,
            parts: vec![CanonicalContentPart::Text {
                text: text.into(),
                cache_control: None,
            }],
        }
    }

    /// Returns human-displayable reasoning blocks retained in session memory for UI inspection.
    pub fn display_reasoning_blocks(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter_map(|part| match part {
                CanonicalContentPart::Reasoning {
                    text,
                    redacted_payload,
                    ..
                } => {
                    if !text.is_empty() {
                        Some(text.as_str())
                    } else if redacted_payload.is_some() {
                        Some("[redacted_thinking]")
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .collect()
    }

    /// Returns references to all raw [`CanonicalContentPart::Reasoning`] parts in this message.
    pub fn reasoning_parts(&self) -> Vec<&CanonicalContentPart> {
        self.parts
            .iter()
            .filter(|part| matches!(part, CanonicalContentPart::Reasoning { .. }))
            .collect()
    }

    /// Concatenates all [`CanonicalContentPart::Text`] segments in order.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for part in &self.parts {
            if let CanonicalContentPart::Text { text, .. } = part {
                out.push_str(text);
            }
        }
        out
    }
}

/// Strips `Reasoning` blocks from all historical `Assistant` turns strictly prior to the latest
/// `User` message boundary, while preserving any active-turn post-last-user reasoning (such as
/// multi-step tool-call sub-turns required by `deepseek-reasoner`) and NEVER mutating the caller's
/// in-memory `CanonicalMessageIR` slice.
pub fn sanitize_for_deepseek_wire(messages: &[CanonicalMessageIR]) -> Vec<CanonicalMessageIR> {
    let last_user_idx = messages
        .iter()
        .rposition(|msg| msg.role == CanonicalRole::User);

    messages
        .iter()
        .enumerate()
        .map(|(idx, msg)| {
            let strip_historical_reasoning = match last_user_idx {
                Some(boundary) => idx < boundary && msg.role == CanonicalRole::Assistant,
                None => false,
            };
            if strip_historical_reasoning {
                let filtered_parts = msg
                    .parts
                    .iter()
                    .filter(|part| !matches!(part, CanonicalContentPart::Reasoning { .. }))
                    .cloned()
                    .collect();
                CanonicalMessageIR {
                    role: msg.role,
                    parts: filtered_parts,
                }
            } else {
                msg.clone()
            }
        })
        .collect()
}

/// Normalized token accounting metadata for exact billing and Prompt Cache hit telemetry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub reasoning_tokens: u64,
}

impl TokenUsage {
    pub fn is_zero(&self) -> bool {
        self.input_tokens == 0
            && self.output_tokens == 0
            && self.cache_read_tokens == 0
            && self.cache_write_tokens == 0
            && self.reasoning_tokens == 0
    }

    /// Merges a cumulative per-turn usage snapshot emitted during streaming without double-counting.
    pub fn merge_turn_snapshot(&mut self, snapshot: &Self) {
        self.input_tokens = self.input_tokens.max(snapshot.input_tokens);
        self.output_tokens = self.output_tokens.max(snapshot.output_tokens);
        self.cache_read_tokens = self.cache_read_tokens.max(snapshot.cache_read_tokens);
        self.cache_write_tokens = self.cache_write_tokens.max(snapshot.cache_write_tokens);
        self.reasoning_tokens = self.reasoning_tokens.max(snapshot.reasoning_tokens);
    }

    /// Adds usage from a completed turn into an aggregate ledger counter.
    pub fn add_assign_turn(&mut self, other: &Self) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(other.cache_read_tokens);
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(other.cache_write_tokens);
        self.reasoning_tokens = self.reasoning_tokens.saturating_add(other.reasoning_tokens);
    }
}

/// Normalized generation stop reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    Stop,
    ToolCalls,
    MaxTokens,
    ContentFilter,
    Other(String),
}

/// Unified incremental event emitted by every Track A and Track B provider stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "chunk", rename_all = "snake_case")]
pub enum CanonicalStreamChunk {
    MessageStart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        role: CanonicalRole,
    },
    TextDelta {
        index: u32,
        text: String,
    },
    ReasoningDelta {
        index: u32,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature_delta: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        redacted_payload: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_origin: Option<String>,
    },
    ToolCallStart {
        index: u32,
        call_id: String,
        name: String,
    },
    ToolCallArgumentsDelta {
        index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
        arguments_delta: String,
    },
    UsageDelta {
        usage: TokenUsage,
    },
    Finish {
        reason: FinishReason,
    },
}

impl CanonicalStreamChunk {
    /// Returns `true` when this chunk carries substantive model output or terminal completion
    /// (used by the router's `FirstTokenTimeout` gate before committing to an upstream stream).
    pub fn is_substantive_or_terminal(&self) -> bool {
        matches!(
            self,
            Self::TextDelta { .. }
                | Self::ReasoningDelta { .. }
                | Self::ToolCallStart { .. }
                | Self::ToolCallArgumentsDelta { .. }
                | Self::Finish { .. }
        )
    }
}

/// Provider-agnostic JSON-Schema tool specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CanonicalToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

/// Complete provider invocation request routed through `RoleModelRouter` or direct `ModelProvider`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CanonicalRequest {
    pub session_id: Option<SessionId>,
    pub project_id: Option<ProjectId>,
    pub role: ModelRole,
    pub messages: Vec<CanonicalMessageIR>,
    pub tools: Vec<CanonicalToolSpec>,
    pub max_output_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub service_tier: Option<String>,
    #[serde(default)]
    pub verbosity: Option<String>,
    #[serde(default)]
    pub thinking_budget_tokens: Option<u32>,
    pub offline_local_only: bool,
    pub primary_model_family: Option<String>,
}

impl CanonicalRequest {
    pub fn new(role: ModelRole, messages: Vec<CanonicalMessageIR>) -> Self {
        Self {
            session_id: None,
            project_id: None,
            role,
            messages,
            tools: Vec::new(),
            max_output_tokens: None,
            temperature: None,
            reasoning_effort: None,
            service_tier: None,
            verbosity: None,
            thinking_budget_tokens: None,
            offline_local_only: false,
            primary_model_family: None,
        }
    }
}

#[derive(Debug, Default)]
enum PartialBlock {
    #[default]
    Empty,
    Text(String),
    Reasoning {
        text: String,
        signature: Option<String>,
        redacted_payload: Option<String>,
        provider_origin: Option<String>,
    },
    ToolCall {
        call_id: String,
        name: String,
        arguments_json: String,
    },
}

/// Reassembles a stream of [`CanonicalStreamChunk`] events back into a lossless [`CanonicalMessageIR`],
/// final [`TokenUsage`], and [`FinishReason`] for session persistence and roundtrip verification.
#[derive(Debug, Default)]
pub struct StreamAccumulator {
    role: Option<CanonicalRole>,
    blocks: BTreeMap<u32, PartialBlock>,
    usage: TokenUsage,
    finish_reason: Option<FinishReason>,
}

impl StreamAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: CanonicalStreamChunk) {
        match chunk {
            CanonicalStreamChunk::MessageStart { role, .. } => {
                self.role = Some(role);
            }
            CanonicalStreamChunk::TextDelta { index, text } => {
                match self.blocks.entry(index).or_default() {
                    PartialBlock::Text(buf) => buf.push_str(&text),
                    slot @ PartialBlock::Empty => {
                        *slot = PartialBlock::Text(text);
                    }
                    _ => {
                        // Separate index fallback if upstream reuses index across distinct block types
                        let fallback_idx =
                            self.blocks.keys().next_back().map_or(index + 1, |k| k + 1);
                        self.blocks.insert(fallback_idx, PartialBlock::Text(text));
                    }
                }
            }
            CanonicalStreamChunk::ReasoningDelta {
                index,
                text,
                signature_delta,
                redacted_payload,
                provider_origin,
            } => match self.blocks.entry(index).or_default() {
                PartialBlock::Reasoning {
                    text: buf,
                    signature,
                    redacted_payload: existing_redacted,
                    provider_origin: existing_origin,
                } => {
                    buf.push_str(&text);
                    if let Some(sig) = signature_delta {
                        signature.get_or_insert_with(String::new).push_str(&sig);
                    }
                    if redacted_payload.is_some() {
                        *existing_redacted = redacted_payload;
                    }
                    if existing_origin.is_none() && provider_origin.is_some() {
                        *existing_origin = provider_origin;
                    }
                }
                slot @ PartialBlock::Empty => {
                    *slot = PartialBlock::Reasoning {
                        text,
                        signature: signature_delta,
                        redacted_payload,
                        provider_origin,
                    };
                }
                _ => {
                    let fallback_idx = self.blocks.keys().next_back().map_or(index + 1, |k| k + 1);
                    self.blocks.insert(
                        fallback_idx,
                        PartialBlock::Reasoning {
                            text,
                            signature: signature_delta,
                            redacted_payload,
                            provider_origin,
                        },
                    );
                }
            },
            CanonicalStreamChunk::ToolCallStart {
                index,
                call_id,
                name,
            } => match self.blocks.entry(index).or_default() {
                PartialBlock::ToolCall {
                    call_id: existing_id,
                    name: existing_name,
                    ..
                } => {
                    if existing_id.is_empty() && !call_id.is_empty() {
                        *existing_id = call_id;
                    }
                    if existing_name.is_empty() && !name.is_empty() {
                        *existing_name = name;
                    }
                }
                slot => {
                    *slot = PartialBlock::ToolCall {
                        call_id,
                        name,
                        arguments_json: String::new(),
                    };
                }
            },
            CanonicalStreamChunk::ToolCallArgumentsDelta {
                index,
                call_id,
                arguments_delta,
            } => match self.blocks.entry(index).or_default() {
                PartialBlock::ToolCall {
                    call_id: existing_id,
                    arguments_json,
                    ..
                } => {
                    if existing_id.is_empty()
                        && let Some(cid) = call_id
                    {
                        *existing_id = cid;
                    }
                    arguments_json.push_str(&arguments_delta);
                }
                slot @ PartialBlock::Empty => {
                    *slot = PartialBlock::ToolCall {
                        call_id: call_id.unwrap_or_default(),
                        name: String::new(),
                        arguments_json: arguments_delta,
                    };
                }
                _ => {}
            },
            CanonicalStreamChunk::UsageDelta { usage } => {
                self.usage.merge_turn_snapshot(&usage);
            }
            CanonicalStreamChunk::Finish { reason } => {
                self.finish_reason = Some(reason);
            }
        }
    }

    pub fn finish(self) -> (CanonicalMessageIR, TokenUsage, Option<FinishReason>) {
        let mut parts = Vec::with_capacity(self.blocks.len());
        for (_, block) in self.blocks {
            match block {
                PartialBlock::Empty => {}
                PartialBlock::Text(text) => parts.push(CanonicalContentPart::Text {
                    text,
                    cache_control: None,
                }),
                PartialBlock::Reasoning {
                    text,
                    signature,
                    redacted_payload,
                    provider_origin,
                } => parts.push(CanonicalContentPart::Reasoning {
                    text,
                    signature,
                    redacted_payload,
                    provider_origin,
                }),
                PartialBlock::ToolCall {
                    call_id,
                    name,
                    arguments_json,
                } => parts.push(CanonicalContentPart::ToolCall {
                    call_id,
                    name,
                    arguments_json,
                }),
            }
        }
        let message = CanonicalMessageIR {
            role: self.role.unwrap_or(CanonicalRole::Assistant),
            parts,
        };
        (message, self.usage, self.finish_reason)
    }
}

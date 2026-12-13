//! Track A Direct HTTP Model Drivers:
//! - [`OpenAiCompatibleProvider`]: supports BOTH `OpenAiWireMode::Responses` (`/v1/responses`) and
//!   `OpenAiWireMode::ChatCompletions` (`/v1/chat/completions` for OpenAI, DeepSeek with automatic
//!   cross-turn `reasoning_content` stripping, GLM, Kimi, MiniMax, and OpenRouter).
//! - [`AnthropicMessagesProvider`]: `/v1/messages` (`anthropic-version: 2023-06-01`) with lossless
//!   `thinking + signature` / `redacted_thinking`, `cache_control: {"type": "ephemeral"}`, and
//!   streaming `cache_read_input_tokens` / `cache_creation_input_tokens`.
//! - [`GeminiProvider`]: `/v1beta/models/{model}:streamGenerateContent?alt=sse` with
//!   `systemInstruction`, `contents`, `functionDeclarations`, `thought` + `thoughtSignature`, and
//!   `usageMetadata.cachedContentTokenCount`.
//! - [`LocalInferenceProvider`]: Ollama & Apple Silicon MLX local driver enforcing strict loopback
//!   (`127.0.0.1`, `::1`, `localhost`) at construction AND request time (`LocalLoopback`).

use crate::ir::{
    CacheControl, CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole,
    CanonicalStreamChunk, CanonicalToolSpec, FinishReason, TokenUsage, sanitize_for_deepseek_wire,
};
use crate::sse::{SseEventStream, SseFrame, response_into_sse_stream};
use crate::traits::{
    ModelProvider, ProviderError, ProviderLocality, ProviderStream, ProviderTrack,
    SecretEnvelopeResolver,
};
use async_trait::async_trait;
use futures_util::Stream;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use url::{Host, Url};

const ANTHROPIC_API_VERSION: &str = "2023-06-01";
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const INITIAL_RESPONSE_TIMEOUT: Duration = Duration::from_secs(90);

/// Validates that `raw_endpoint` strictly targets a local loopback interface
/// (`127.0.0.1`, `::1`, or `localhost`) over `http` or `https` with no embedded credentials.
pub fn validate_loopback_endpoint(raw_endpoint: &str) -> Result<Url, ProviderError> {
    let parsed = Url::parse(raw_endpoint).map_err(|_| ProviderError::NonLoopbackLocalEndpoint {
        endpoint: raw_endpoint.to_string(),
    })?;

    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(ProviderError::NonLoopbackLocalEndpoint {
            endpoint: raw_endpoint.to_string(),
        });
    }

    let is_loopback = match parsed.host() {
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    };

    if !is_loopback {
        return Err(ProviderError::NonLoopbackLocalEndpoint {
            endpoint: raw_endpoint.to_string(),
        });
    }

    Ok(parsed)
}

fn is_loopback_target(raw_endpoint: &str) -> bool {
    validate_loopback_endpoint(raw_endpoint).is_ok()
}

fn build_http_client(local_loopback: bool) -> Result<reqwest::Client, ProviderError> {
    let mut builder = reqwest::Client::builder().connect_timeout(HTTP_CONNECT_TIMEOUT);
    if local_loopback {
        // Disable OS/env HTTP proxies AND block all HTTP redirects on local loopback clients so a
        // compromised local server returning `301/302/307/308 Location: https://...` can NEVER
        // replay an `offline_local_only` POST body off-machine.
        builder = builder
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
    }
    builder
        .build()
        .map_err(|err| ProviderError::Transport(format!("failed to build HTTP client: {err}")))
}

async fn send_with_initial_timeout(
    request: reqwest::RequestBuilder,
) -> Result<reqwest::Response, ProviderError> {
    tokio::time::timeout(INITIAL_RESPONSE_TIMEOUT, request.send())
        .await
        .map_err(|_| {
            ProviderError::Transport(format!(
                "upstream response headers timed out after {}s",
                INITIAL_RESPONSE_TIMEOUT.as_secs()
            ))
        })?
        .map_err(|err| ProviderError::Transport(err.to_string()))
}

fn join_v1_endpoint(base_url: &str, v1_subpath: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    let sub = v1_subpath.trim_start_matches('/');
    if trimmed.ends_with("/v1") {
        format!("{trimmed}/{sub}")
    } else {
        format!("{trimmed}/v1/{sub}")
    }
}

fn parse_http_date_to_epoch_secs(raw: &str) -> Option<i64> {
    // RFC 9110 IMF-fixdate: "Sun, 06 Nov 1994 08:49:37 GMT"
    let trimmed = raw.trim();
    let rest = trimmed.split_once(',').map_or(trimmed, |(_, r)| r.trim());
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() < 5 || !parts[4].eq_ignore_ascii_case("GMT") {
        return None;
    }
    let day: i64 = parts[0].parse().ok()?;
    let month: i64 = match parts[1].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[2].parse().ok()?;
    let mut hms = parts[3].split(':');
    let hour: i64 = hms.next()?.parse().ok()?;
    let minute: i64 = hms.next()?.parse().ok()?;
    let second: i64 = hms.next()?.parse().ok()?;
    if hms.next().is_some()
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    // Howard Hinnant civil-from-days inverse (days since 1970-01-01)
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn parse_retry_after_ms_with_now(
    headers: &reqwest::header::HeaderMap,
    now_epoch_ms: u64,
) -> Option<u64> {
    if let Some(ms_val) = headers.get("retry-after-ms")
        && let Ok(s) = ms_val.to_str()
    {
        let s = s.trim();
        if let Ok(ms) = s.parse::<u64>() {
            return Some(ms);
        }
        if let Ok(ms_f) = s.parse::<f64>()
            && ms_f.is_finite()
            && ms_f >= 0.0
        {
            return Some(ms_f.ceil() as u64);
        }
    }
    if let Some(sec_val) = headers.get(reqwest::header::RETRY_AFTER)
        && let Ok(s) = sec_val.to_str()
    {
        let s = s.trim();
        if let Ok(secs) = s.parse::<u64>() {
            return Some(secs.saturating_mul(1_000));
        }
        if let Ok(secs_f) = s.parse::<f64>()
            && secs_f.is_finite()
            && secs_f >= 0.0
        {
            return Some((secs_f * 1_000.0).ceil() as u64);
        }
        if let Some(target_secs) = parse_http_date_to_epoch_secs(s) {
            let target_ms = target_secs.saturating_mul(1_000);
            if target_ms <= 0 {
                return Some(0);
            }
            return Some((target_ms as u64).saturating_sub(now_epoch_ms));
        }
    }
    None
}

fn parse_retry_after_ms(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    parse_retry_after_ms_with_now(headers, now_ms)
}

fn sanitize_error_body(raw: &str) -> String {
    const MAX_ERR_CHARS: usize = 2_048;
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let cleaned = if lower.starts_with("<!doctype html") || lower.starts_with("<html") {
        // Extract <title> if present; avoid dumping megabytes of Cloudflare/proxy HTML markup.
        if let Some(start) = lower.find("<title>")
            && let Some(end_rel) = lower[start + 7..].find("</title>")
        {
            let title = trimmed[start + 7..start + 7 + end_rel].trim();
            if !title.is_empty() {
                format!("HTML error page: {title}")
            } else {
                "HTML error page returned by upstream".to_string()
            }
        } else {
            "HTML error page returned by upstream".to_string()
        }
    } else {
        trimmed.to_string()
    };
    if cleaned.chars().count() <= MAX_ERR_CHARS {
        cleaned
    } else {
        let mut out: String = cleaned.chars().take(MAX_ERR_CHARS).collect();
        out.push_str("… [truncated]");
        out
    }
}

async fn map_non_success_response(resp: reqwest::Response) -> ProviderError {
    let status = resp.status();
    let retry_after_ms = parse_retry_after_ms(resp.headers());
    let raw_body = resp
        .text()
        .await
        .unwrap_or_else(|_| "<unreadable error body>".to_string());
    let body = sanitize_error_body(&raw_body);

    if status.as_u16() == 429 {
        ProviderError::RateLimited {
            retry_after_ms,
            message: body,
        }
    } else if status.as_u16() == 402 {
        ProviderError::QuotaExhausted(format!("HTTP 402: {body}"))
    } else if status.is_server_error() {
        if let Some(ms) = retry_after_ms {
            ProviderError::UpstreamBackoff {
                status: status.as_u16(),
                retry_after_ms: ms,
                message: body,
            }
        } else {
            ProviderError::Upstream5xx {
                status: status.as_u16(),
                message: body,
            }
        }
    } else if matches!(status.as_u16(), 401 | 403) {
        ProviderError::AuthRefreshFailed(format!("HTTP {}: {body}", status.as_u16()))
    } else {
        ProviderError::Protocol(format!("HTTP {}: {body}", status.as_u16()))
    }
}

fn serialize_anthropic_cache_control(cc: &Option<CacheControl>) -> Option<Value> {
    match cc {
        Some(CacheControl::Ephemeral { ttl_seconds: None }) => Some(json!({ "type": "ephemeral" })),
        Some(CacheControl::Ephemeral {
            ttl_seconds: Some(ttl),
        }) => Some(json!({
            "type": "ephemeral",
            "ttl": format!("{ttl}s"),
        })),
        None => None,
    }
}

fn tool_result_text(content: &str, is_error: bool) -> String {
    if !is_error { return content.to_string(); }
    let lower = content.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("\"ok\":false") || lower.contains("\"ok\": false") {
        content.to_string()
    } else {
        format!("[TOOL ERROR] {content}")
    }
}

fn classify_sse_error_value(error: &Value, provider: &str) -> ProviderError {
    let err_type = error
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let err_code = error
        .get("code")
        .and_then(Value::as_str)
        .or_else(|| error.get("status").and_then(Value::as_str))
        .unwrap_or("")
        .to_ascii_lowercase();
    let message = sanitize_error_body(
        &error
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| error.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| error.to_string()),
    );
    let lower_msg = message.to_ascii_lowercase();
    let combined = format!("{err_type} {err_code} {lower_msg}");

    if combined.contains("overloaded") || combined.contains("capacity") {
        ProviderError::Upstream5xx {
            status: 529,
            message: format!("{provider} SSE stream error: {message}"),
        }
    } else if combined.contains("rate_limit")
        || combined.contains("too_many_requests")
        || combined.contains("resource_exhausted")
    {
        ProviderError::RateLimited {
            retry_after_ms: None,
            message: format!("{provider} SSE stream error: {message}"),
        }
    } else if combined.contains("insufficient_quota")
        || combined.contains("quota_exceeded")
        || combined.contains("payment_required")
        || combined.contains("credit_balance")
        || combined.contains("billing")
    {
        ProviderError::QuotaExhausted(format!("{provider} SSE stream error: {message}"))
    } else if combined.contains("authentication_error")
        || combined.contains("invalid_api_key")
        || combined.contains("permission_error")
        || combined.contains("unauthorized")
    {
        ProviderError::AuthRefreshFailed(format!("{provider} SSE stream error: {message}"))
    } else if combined.contains("server_error")
        || combined.contains("service_unavailable")
        || combined.contains("internal_error")
        || combined.contains("api_error")
        || combined.contains("unavailable")
    {
        ProviderError::Upstream5xx {
            status: 503,
            message: format!("{provider} SSE stream error: {message}"),
        }
    } else {
        ProviderError::Protocol(format!("{provider} SSE stream error: {message}"))
    }
}

fn sse_frame_error(val: &Value, provider: &str) -> Option<ProviderError> {
    let error = val
        .get("error")
        .or_else(|| val.get("response").and_then(|r| r.get("error")))
        .filter(|v| !v.is_null())?;
    Some(classify_sse_error_value(error, provider))
}

trait SseFrameMapper: Send + 'static {
    fn map_frame(
        &mut self,
        frame: SseFrame,
        out: &mut VecDeque<CanonicalStreamChunk>,
    ) -> Result<bool, ProviderError>;

    fn finish_eof(
        &mut self,
        _out: &mut VecDeque<CanonicalStreamChunk>,
    ) -> Result<(), ProviderError> {
        Ok(())
    }
}

struct MappedSseStream<S, M> {
    sse: SseEventStream<S>,
    mapper: M,
    pending: VecDeque<CanonicalStreamChunk>,
    terminated: bool,
}

impl<S, M> MappedSseStream<S, M> {
    fn new(sse: SseEventStream<S>, mapper: M) -> Self {
        Self {
            sse,
            mapper,
            pending: VecDeque::new(),
            terminated: false,
        }
    }
}

impl<S, M> Stream for MappedSseStream<S, M>
where
    S: Stream<Item = Result<bytes::Bytes, ProviderError>> + Send + 'static,
    M: SseFrameMapper + Unpin,
{
    type Item = Result<CanonicalStreamChunk, ProviderError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if let Some(chunk) = this.pending.pop_front() {
                return Poll::Ready(Some(Ok(chunk)));
            }
            if this.terminated {
                return Poll::Ready(None);
            }

            match Pin::new(&mut this.sse).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(frame))) => {
                    match this.mapper.map_frame(frame, &mut this.pending) {
                        Ok(done) => {
                            if done {
                                this.terminated = true;
                            }
                        }
                        Err(err) => {
                            this.terminated = true;
                            return Poll::Ready(Some(Err(err)));
                        }
                    }
                }
                Poll::Ready(Some(Err(err))) => {
                    this.terminated = true;
                    return Poll::Ready(Some(Err(err)));
                }
                Poll::Ready(None) => {
                    this.terminated = true;
                    if let Err(err) = this.mapper.finish_eof(&mut this.pending) {
                        return Poll::Ready(Some(Err(err)));
                    }
                }
            }
        }
    }
}

// ============================================================================
// 1. OpenAI Responses & Chat Completions Driver (`OpenAiCompatibleProvider`)
// ============================================================================

/// Wire protocol mode for [`OpenAiCompatibleProvider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpenAiWireMode {
    /// Modern OpenAI `/v1/responses` stateful/item-based SSE protocol.
    Responses,
    /// Universal `/v1/chat/completions` SSE protocol (OpenAI, DeepSeek, GLM, Kimi, MiniMax, OpenRouter).
    ChatCompletions,
}

/// Vendor compatibility profile for [`OpenAiCompatibleProvider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpenAiVendor {
    OpenAi,
    DeepSeek,
    Glm,
    Kimi,
    MiniMax,
    OpenRouter,
    /// Magpie OpenAI-compatible gateway (`auto/*`, `group/*`, `codex/*` model slots).
    Magpie,
    Generic,
}

impl OpenAiVendor {
    pub fn default_family(&self) -> &'static str {
        match self {
            Self::OpenAi => "openai-gpt",
            Self::DeepSeek => "deepseek",
            Self::Glm => "zhipu-glm",
            Self::Kimi => "moonshot-kimi",
            Self::MiniMax => "minimax",
            Self::OpenRouter => "openrouter",
            Self::Magpie => "magpie-gateway",
            Self::Generic => "openai-compatible",
        }
    }
}

#[derive(Clone)]
pub struct OpenAiCompatibleConfig {
    pub id: String,
    pub model_id: String,
    pub model_family: String,
    pub base_url: String,
    pub wire_mode: OpenAiWireMode,
    pub vendor: OpenAiVendor,
    pub cred_id: Option<String>,
    pub secret_resolver: Option<Arc<dyn SecretEnvelopeResolver>>,
}

pub struct OpenAiCompatibleProvider {
    cfg: OpenAiCompatibleConfig,
    client: reqwest::Client,
}

impl OpenAiCompatibleProvider {
    pub fn new(cfg: OpenAiCompatibleConfig) -> Result<Self, ProviderError> {
        let client = build_http_client(is_loopback_target(&cfg.base_url))?;
        Ok(Self { cfg, client })
    }

    pub fn is_deepseek_target(&self) -> bool {
        self.cfg.vendor == OpenAiVendor::DeepSeek
            || self
                .cfg
                .model_family
                .to_ascii_lowercase()
                .contains("deepseek")
            || self.cfg.model_id.to_ascii_lowercase().contains("deepseek")
    }

    pub fn resolved_endpoint(&self) -> String {
        match self.cfg.wire_mode {
            OpenAiWireMode::Responses => join_v1_endpoint(&self.cfg.base_url, "responses"),
            OpenAiWireMode::ChatCompletions => {
                join_v1_endpoint(&self.cfg.base_url, "chat/completions")
            }
        }
    }

    /// Builds the exact JSON payload sent over the wire, applying automatic DeepSeek cross-turn
    /// `reasoning_content` stripping when targeting DeepSeek in `ChatCompletions` mode without
    /// mutating `req.messages`.
    pub fn build_wire_payload(&self, req: &CanonicalRequest) -> Value {
        match self.cfg.wire_mode {
            OpenAiWireMode::Responses => build_openai_responses_payload(&self.cfg.model_id, req),
            OpenAiWireMode::ChatCompletions => {
                let sanitized;
                let messages_ref: &[CanonicalMessageIR] = if self.is_deepseek_target() {
                    sanitized = sanitize_for_deepseek_wire(&req.messages);
                    &sanitized
                } else {
                    &req.messages
                };
                let allow_reasoning_content = self.cfg.vendor != OpenAiVendor::OpenAi;
                build_openai_chat_payload(
                    &self.cfg.model_id,
                    messages_ref,
                    req,
                    allow_reasoning_content,
                )
            }
        }
    }
}

fn build_openai_responses_payload(model_id: &str, req: &CanonicalRequest) -> Value {
    let mut instructions = Vec::new();
    let mut input_items = Vec::new();

    for msg in &req.messages {
        match msg.role {
            CanonicalRole::System | CanonicalRole::Developer => {
                let text = msg.plain_text();
                if !text.is_empty() {
                    instructions.push(text);
                }
            }
            CanonicalRole::User => {
                let mut content = Vec::new();
                for part in &msg.parts {
                    match part {
                        CanonicalContentPart::Text { text, .. } => {
                            content.push(json!({ "type": "input_text", "text": text }));
                        }
                        CanonicalContentPart::Image {
                            media_type,
                            base64_or_url,
                            is_url,
                        } => {
                            let image_url = if *is_url {
                                base64_or_url.clone()
                            } else {
                                format!("data:{media_type};base64,{base64_or_url}")
                            };
                            content.push(json!({ "type": "input_image", "image_url": image_url }));
                        }
                        _ => {}
                    }
                }
                input_items.push(json!({
                    "type": "message",
                    "role": "user",
                    "content": content,
                }));
            }
            CanonicalRole::Assistant => {
                for part in &msg.parts {
                    match part {
                        CanonicalContentPart::Reasoning {
                            text,
                            signature,
                            redacted_payload,
                            ..
                        } => {
                            let mut item = json!({
                                "type": "reasoning",
                                "summary": if text.is_empty() {
                                    json!([])
                                } else {
                                    json!([{ "type": "summary_text", "text": text }])
                                },
                            });
                            if let Some(id) = signature.as_deref().filter(|s| !s.trim().is_empty()) {
                                item["id"] = json!(id);
                            }
                            if let Some(enc) = redacted_payload {
                                item["encrypted_content"] = json!(enc);
                            }
                            input_items.push(item);
                        }
                        CanonicalContentPart::Text { text, .. } => {
                            input_items.push(json!({
                                "type": "message",
                                "role": "assistant",
                                "content": [{ "type": "output_text", "text": text }],
                            }));
                        }
                        CanonicalContentPart::ToolCall {
                            call_id,
                            name,
                            arguments_json,
                        } => {
                            input_items.push(json!({
                                "type": "function_call",
                                "call_id": call_id,
                                "name": name,
                                "arguments": arguments_json,
                            }));
                        }
                        _ => {}
                    }
                }
            }
            CanonicalRole::Tool => {
                let mut current: Option<(String, Vec<Value>)> = None;
                let flush_current = |item: Option<(String, Vec<Value>)>, input_items: &mut Vec<Value>| {
                    if let Some((id, output_parts)) = item {
                        let output = if output_parts.len() == 1
                            && output_parts[0].get("type").and_then(Value::as_str) == Some("input_text")
                        {
                            output_parts[0].get("text").cloned().unwrap_or_else(|| json!(""))
                        } else {
                            json!(output_parts)
                        };
                        input_items.push(json!({
                            "type": "function_call_output",
                            "call_id": id,
                            "output": output,
                        }));
                    }
                };
                for part in &msg.parts {
                    match part {
                        CanonicalContentPart::ToolResult { call_id: id, content, is_error, .. } => {
                            flush_current(current.take(), &mut input_items);
                            current = Some((
                                id.clone(),
                                vec![json!({
                                    "type": "input_text",
                                    "text": tool_result_text(content, *is_error),
                                })],
                            ));
                        }
                        CanonicalContentPart::Image { media_type, base64_or_url, is_url } => {
                            if let Some((_, ref mut output_parts)) = current {
                                let image_url = if *is_url {
                                    base64_or_url.clone()
                                } else {
                                    format!("data:{media_type};base64,{base64_or_url}")
                                };
                                output_parts.push(json!({
                                    "type": "input_image",
                                    "image_url": image_url,
                                }));
                            }
                        }
                        _ => {}
                    }
                }
                flush_current(current.take(), &mut input_items);
            }
        }
    }

    let mut payload = json!({
        "model": model_id,
        "stream": true,
        "input": input_items,
    });
    if let Some(session_id) = &req.session_id {
        payload["prompt_cache_key"] = json!(session_id.to_string());
    }

    if !instructions.is_empty() {
        payload["instructions"] = json!(instructions.join("\n\n"));
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t: &CanonicalToolSpec| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.input_schema,
                })
            })
            .collect();
        payload["tools"] = json!(tools);
    }
    if let Some(max_tokens) = req.max_output_tokens {
        payload["max_output_tokens"] = json!(max_tokens);
    }
    if let Some(temp) = req.temperature {
        payload["temperature"] = json!(temp);
    }
    if let Some(ref effort) = req.reasoning_effort {
        payload["reasoning"] = json!({ "effort": effort });
    }
    if let Some(tier) = &req.service_tier {
        payload["service_tier"] = json!(tier);
    }
    if let Some(verbosity) = &req.verbosity {
        payload["text"] = json!({"verbosity":verbosity});
    }
    payload
}

fn build_openai_chat_payload(
    model_id: &str,
    messages: &[CanonicalMessageIR],
    req: &CanonicalRequest,
    allow_reasoning_content: bool,
) -> Value {
    let mut wire_messages = Vec::with_capacity(messages.len());

    for msg in messages {
        match msg.role {
            CanonicalRole::System | CanonicalRole::Developer => {
                let role_str = if msg.role == CanonicalRole::Developer {
                    "developer"
                } else {
                    "system"
                };
                wire_messages.push(json!({
                    "role": role_str,
                    "content": msg.plain_text(),
                }));
            }
            CanonicalRole::User => {
                let has_image = msg
                    .parts
                    .iter()
                    .any(|p| matches!(p, CanonicalContentPart::Image { .. }));
                if !has_image {
                    wire_messages.push(json!({
                        "role": "user",
                        "content": msg.plain_text(),
                    }));
                } else {
                    let parts: Vec<Value> = msg
                        .parts
                        .iter()
                        .filter_map(|p| match p {
                            CanonicalContentPart::Text { text, .. } => {
                                Some(json!({ "type": "text", "text": text }))
                            }
                            CanonicalContentPart::Image {
                                media_type,
                                base64_or_url,
                                is_url,
                            } => {
                                let url = if *is_url {
                                    base64_or_url.clone()
                                } else {
                                    format!("data:{media_type};base64,{base64_or_url}")
                                };
                                Some(json!({
                                    "type": "image_url",
                                    "image_url": { "url": url }
                                }))
                            }
                            _ => None,
                        })
                        .collect();
                    wire_messages.push(json!({
                        "role": "user",
                        "content": parts,
                    }));
                }
            }
            CanonicalRole::Assistant => {
                let mut text_buf = String::new();
                let mut reasoning_buf = String::new();
                let mut tool_calls = Vec::new();

                for part in &msg.parts {
                    match part {
                        CanonicalContentPart::Text { text, .. } => text_buf.push_str(text),
                        CanonicalContentPart::Reasoning { text, .. } => {
                            reasoning_buf.push_str(text);
                        }
                        CanonicalContentPart::ToolCall {
                            call_id,
                            name,
                            arguments_json,
                        } => {
                            tool_calls.push(json!({
                                "id": call_id,
                                "type": "function",
                                "function": {
                                    "name": name,
                                    "arguments": arguments_json,
                                }
                            }));
                        }
                        _ => {}
                    }
                }

                let mut assistant_obj = json!({
                    "role": "assistant",
                    "content": if text_buf.is_empty() && !tool_calls.is_empty() {
                        Value::Null
                    } else {
                        json!(text_buf)
                    },
                });
                if allow_reasoning_content && !reasoning_buf.is_empty() {
                    assistant_obj["reasoning_content"] = json!(reasoning_buf);
                }
                if !tool_calls.is_empty() {
                    assistant_obj["tool_calls"] = json!(tool_calls);
                }
                wire_messages.push(assistant_obj);
            }
            CanonicalRole::Tool => {
                let mut grouped: Vec<(String, String, Vec<Value>)> = Vec::new();
                for part in &msg.parts {
                    match part {
                        CanonicalContentPart::ToolResult { call_id, content, is_error, .. } => {
                            grouped.push((
                                call_id.clone(),
                                tool_result_text(content, *is_error),
                                Vec::new(),
                            ));
                        }
                        CanonicalContentPart::Image { media_type, base64_or_url, is_url } => {
                            if let Some((_, _, images)) = grouped.last_mut() {
                                let url = if *is_url {
                                    base64_or_url.clone()
                                } else {
                                    format!("data:{media_type};base64,{base64_or_url}")
                                };
                                images.push(json!({
                                    "type": "image_url",
                                    "image_url": { "url": url },
                                }));
                            }
                        }
                        _ => {}
                    }
                }
                for (call_id, text, images) in grouped {
                    let content_value = if images.is_empty() {
                        json!(text)
                    } else {
                        let mut parts = vec![json!({ "type": "text", "text": text })];
                        parts.extend(images);
                        json!(parts)
                    };
                    wire_messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call_id,
                        "content": content_value,
                    }));
                }
            }
        }
    }

    let mut payload = json!({
        "model": model_id,
        "stream": true,
        "stream_options": { "include_usage": true },
        "messages": wire_messages,
    });

    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.input_schema,
                    }
                })
            })
            .collect();
        payload["tools"] = json!(tools);
    }
    if let Some(max_tokens) = req.max_output_tokens {
        payload["max_tokens"] = json!(max_tokens);
    }
    if let Some(temp) = req.temperature {
        payload["temperature"] = json!(temp);
    }
    if let Some(ref effort) = req.reasoning_effort {
        payload["reasoning_effort"] = json!(effort);
    }
    if let Some(tier) = &req.service_tier {
        payload["service_tier"] = json!(tier);
    }
    payload
}

#[derive(Default)]
struct OpenAiResponsesMapper {
    emitted_start: bool,
    saw_tool_call: bool,
    emitted_finish: bool,
    output_item_call_ids: BTreeMap<u32, String>,
    saw_args_delta: BTreeSet<u32>,
}

impl SseFrameMapper for OpenAiResponsesMapper {
    fn map_frame(
        &mut self,
        frame: SseFrame,
        out: &mut VecDeque<CanonicalStreamChunk>,
    ) -> Result<bool, ProviderError> {
        let SseFrame::Event { event, data } = frame else {
            if !self.emitted_finish {
                self.emitted_finish = true;
                out.push_back(CanonicalStreamChunk::Finish {
                    reason: if self.saw_tool_call {
                        FinishReason::ToolCalls
                    } else {
                        FinishReason::Stop
                    },
                });
            }
            return Ok(true);
        };

        let val: Value = serde_json::from_str(&data)
            .map_err(|e| ProviderError::Protocol(format!("OpenAI Responses JSON error: {e}")))?;
        if let Some(err) = sse_frame_error(&val, "OpenAI Responses") { return Err(err); }
        let event_type = event
            .as_deref()
            .or_else(|| val.get("type").and_then(Value::as_str))
            .unwrap_or("");

        match event_type {
            "response.created" => {
                self.emitted_start = true;
                let resp_obj = val.get("response").unwrap_or(&val);
                out.push_back(CanonicalStreamChunk::MessageStart {
                    message_id: resp_obj
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    model: resp_obj
                        .get("model")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    role: CanonicalRole::Assistant,
                });
            }
            "response.output_item.added" => {
                let output_index =
                    val.get("output_index").and_then(Value::as_u64).unwrap_or(0) as u32;
                if let Some(item) = val.get("item") {
                    match item.get("type").and_then(Value::as_str).unwrap_or("") {
                        "function_call" => {
                            self.saw_tool_call = true;
                            let call_id = item
                                .get("call_id")
                                .or_else(|| item.get("id"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let name = item
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            self.output_item_call_ids
                                .insert(output_index, call_id.clone());
                            out.push_back(CanonicalStreamChunk::ToolCallStart {
                                index: output_index,
                                call_id: call_id.clone(),
                                name,
                            });
                            if let Some(initial_args) =
                                item.get("arguments").and_then(Value::as_str)
                                && !initial_args.is_empty()
                            {
                                self.saw_args_delta.insert(output_index);
                                out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                                    index: output_index,
                                    call_id: Some(call_id),
                                    arguments_delta: initial_args.to_string(),
                                });
                            }
                        }
                        "reasoning" => {
                            if let Some(enc) = item.get("encrypted_content").and_then(Value::as_str)
                            {
                                out.push_back(CanonicalStreamChunk::ReasoningDelta {
                                    index: output_index,
                                    text: String::new(),
                                    signature_delta: item
                                        .get("id")
                                        .and_then(Value::as_str)
                                        .map(str::to_string),
                                    redacted_payload: Some(enc.to_string()),
                                    provider_origin: Some("openai_responses".to_string()),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            "response.output_text.delta" => {
                let index = val.get("output_index").and_then(Value::as_u64).unwrap_or(1) as u32;
                if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                    out.push_back(CanonicalStreamChunk::TextDelta {
                        index,
                        text: delta.to_string(),
                    });
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                let index = val.get("output_index").and_then(Value::as_u64).unwrap_or(0) as u32;
                if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                    out.push_back(CanonicalStreamChunk::ReasoningDelta {
                        index,
                        text: delta.to_string(),
                        signature_delta: None,
                        redacted_payload: None,
                        provider_origin: Some("openai_responses".to_string()),
                    });
                }
            }
            "response.function_call_arguments.delta" => {
                let index = val.get("output_index").and_then(Value::as_u64).unwrap_or(0) as u32;
                let call_id = val
                    .get("call_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| self.output_item_call_ids.get(&index).cloned());
                if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        self.saw_args_delta.insert(index);
                    }
                    out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                        index,
                        call_id,
                        arguments_delta: delta.to_string(),
                    });
                }
            }
            "response.function_call_arguments.done" => {
                let index = val.get("output_index").and_then(Value::as_u64).unwrap_or(0) as u32;
                if !self.saw_args_delta.contains(&index) {
                    let call_id = val
                        .get("call_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| self.output_item_call_ids.get(&index).cloned());
                    let args = val
                        .get("arguments")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("{}");
                    self.saw_args_delta.insert(index);
                    out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                        index,
                        call_id,
                        arguments_delta: args.to_string(),
                    });
                }
            }
            "response.completed" | "response.incomplete" => {
                let resp_obj = val.get("response").unwrap_or(&val);
                if let Some(usage_obj) = resp_obj.get("usage") {
                    let input_tokens = usage_obj
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let output_tokens = usage_obj
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_read_tokens = usage_obj
                        .get("input_tokens_details")
                        .and_then(|d| d.get("cached_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let reasoning_tokens = usage_obj
                        .get("output_tokens_details")
                        .and_then(|d| d.get("reasoning_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    out.push_back(CanonicalStreamChunk::UsageDelta {
                        usage: TokenUsage {
                            input_tokens,
                            output_tokens,
                            cache_read_tokens,
                            cache_write_tokens: 0,
                            reasoning_tokens,
                        },
                    });
                }
                let is_incomplete = event_type == "response.incomplete"
                    || resp_obj.get("status").and_then(Value::as_str) == Some("incomplete");
                let reason = if is_incomplete {
                    match resp_obj
                        .get("incomplete_details")
                        .and_then(|d| d.get("reason"))
                        .and_then(Value::as_str)
                    {
                        Some("content_filter") => FinishReason::ContentFilter,
                        _ => FinishReason::MaxTokens,
                    }
                } else if self.saw_tool_call {
                    FinishReason::ToolCalls
                } else {
                    FinishReason::Stop
                };
                self.emitted_finish = true;
                out.push_back(CanonicalStreamChunk::Finish { reason });
                return Ok(true);
            }
            "error" | "response.failed" => {
                if let Some(err) = sse_frame_error(&val, "OpenAI Responses") {
                    return Err(err);
                }
                return Err(ProviderError::Protocol(format!(
                    "OpenAI Responses stream error: {}",
                    sanitize_error_body(&data)
                )));
            }
            _ => {}
        }

        Ok(false)
    }

    fn finish_eof(&mut self, _out: &mut VecDeque<CanonicalStreamChunk>) -> Result<(), ProviderError> {
        if self.emitted_finish { Ok(()) } else { Err(ProviderError::Protocol("OpenAI Responses SSE stream truncated before response.completed or [DONE]".into())) }
    }
}

struct OpenAiChatMapper {
    provider_origin: String,
    emitted_start: bool,
    emitted_finish: bool,
    saw_tool_call: bool,
    started_tool_indices: BTreeSet<u32>,
    tool_indices_by_id: BTreeMap<String, u32>,
    pending_tool_ids: BTreeMap<u32, String>,
    next_fallback_tool_index: u32,
}

impl OpenAiChatMapper {
    fn new(provider_origin: impl Into<String>) -> Self {
        Self {
            provider_origin: provider_origin.into(),
            emitted_start: false,
            emitted_finish: false,
            saw_tool_call: false,
            started_tool_indices: BTreeSet::new(),
            tool_indices_by_id: BTreeMap::new(),
            pending_tool_ids: BTreeMap::new(),
            next_fallback_tool_index: 2,
        }
    }

    fn allocate_fallback_tool_index(&mut self) -> u32 {
        while self.started_tool_indices.contains(&self.next_fallback_tool_index)
            || self.pending_tool_ids.contains_key(&self.next_fallback_tool_index)
            || self.tool_indices_by_id.values().any(|index| *index == self.next_fallback_tool_index) { self.next_fallback_tool_index += 1; }
        let index = self.next_fallback_tool_index;
        self.next_fallback_tool_index += 1;
        index
    }
}

impl SseFrameMapper for OpenAiChatMapper {
    fn map_frame(
        &mut self,
        frame: SseFrame,
        out: &mut VecDeque<CanonicalStreamChunk>,
    ) -> Result<bool, ProviderError> {
        let SseFrame::Event { data, .. } = frame else {
            if !self.emitted_finish {
                self.emitted_finish = true;
                out.push_back(CanonicalStreamChunk::Finish {
                    reason: if self.saw_tool_call {
                        FinishReason::ToolCalls
                    } else {
                        FinishReason::Stop
                    },
                });
            }
            return Ok(true);
        };

        let val: Value = serde_json::from_str(&data)
            .map_err(|e| ProviderError::Protocol(format!("OpenAI Chat SSE JSON error: {e}")))?;
        if let Some(err) = sse_frame_error(&val, "OpenAI Chat") { return Err(err); }

        if !self.emitted_start {
            self.emitted_start = true;
            out.push_back(CanonicalStreamChunk::MessageStart {
                message_id: val.get("id").and_then(Value::as_str).map(str::to_string),
                model: val.get("model").and_then(Value::as_str).map(str::to_string),
                role: CanonicalRole::Assistant,
            });
        }

        if let Some(choices) = val.get("choices").and_then(Value::as_array)
            && let Some(choice) = choices.first()
        {
            if let Some(delta) = choice.get("delta") {
                if let Some(reasoning) = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(Value::as_str)
                    && !reasoning.is_empty()
                {
                    out.push_back(CanonicalStreamChunk::ReasoningDelta {
                        index: 0,
                        text: reasoning.to_string(),
                        signature_delta: None,
                        redacted_payload: None,
                        provider_origin: Some(self.provider_origin.clone()),
                    });
                }

                if let Some(content) = delta.get("content").and_then(Value::as_str)
                    && !content.is_empty()
                {
                    out.push_back(CanonicalStreamChunk::TextDelta {
                        index: 1,
                        text: content.to_string(),
                    });
                }

                if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        self.saw_tool_call = true;
                        let id = tc.get("id").and_then(Value::as_str).unwrap_or("");
                        let fn_obj = tc.get("function");
                        let name = fn_obj
                            .and_then(|f| f.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let tc_index = if let Some(index) = tc.get("index").and_then(Value::as_u64) {
                            index as u32 + 2
                        } else if !id.is_empty() {
                            if let Some(index) = self.tool_indices_by_id.get(id).copied() {
                                index
                            } else {
                                let index = self.allocate_fallback_tool_index();
                                self.tool_indices_by_id.insert(id.to_string(), index);
                                index
                            }
                        } else if !name.is_empty() {
                            if let Some((&pending_idx, _)) = self
                                .pending_tool_ids
                                .iter()
                                .find(|(idx, _)| !self.started_tool_indices.contains(idx))
                            {
                                pending_idx
                            } else {
                                self.allocate_fallback_tool_index()
                            }
                        } else {
                            self.next_fallback_tool_index.saturating_sub(1).max(2)
                        };
                        if !id.is_empty() {
                            self.pending_tool_ids.insert(tc_index, id.to_string());
                        }
                        if !name.is_empty() && self.started_tool_indices.insert(tc_index) {
                            let effective_id = if !id.is_empty() {
                                id.to_string()
                            } else {
                                self.pending_tool_ids.get(&tc_index).cloned().unwrap_or_default()
                            };
                            out.push_back(CanonicalStreamChunk::ToolCallStart {
                                index: tc_index,
                                call_id: effective_id,
                                name: name.to_string(),
                            });
                        }
                        if let Some(args_delta) = fn_obj
                            .and_then(|f| f.get("arguments"))
                            .and_then(Value::as_str)
                            && !args_delta.is_empty()
                        {
                            out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                                index: tc_index,
                                call_id: if id.is_empty() {
                                    None
                                } else {
                                    Some(id.to_string())
                                },
                                arguments_delta: args_delta.to_string(),
                            });
                        }
                    }
                }
            }

            if let Some(finish_str) = choice.get("finish_reason").and_then(Value::as_str) {
                let reason = match finish_str {
                    "stop" => FinishReason::Stop,
                    "tool_calls" | "function_call" => FinishReason::ToolCalls,
                    "length" => FinishReason::MaxTokens,
                    "content_filter" => FinishReason::ContentFilter,
                    other => FinishReason::Other(other.to_string()),
                };
                self.emitted_finish = true;
                out.push_back(CanonicalStreamChunk::Finish { reason });
            }
        }

        if let Some(usage_obj) = val.get("usage")
            && !usage_obj.is_null()
        {
            let input_tokens = usage_obj
                .get("prompt_tokens")
                .or_else(|| usage_obj.get("input_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let output_tokens = usage_obj
                .get("completion_tokens")
                .or_else(|| usage_obj.get("output_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cache_read_tokens = usage_obj
                .get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .or_else(|| {
                    usage_obj
                        .get("input_tokens_details")
                        .and_then(|d| d.get("cached_tokens"))
                })
                .or_else(|| usage_obj.get("prompt_cache_hit_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cache_write_tokens = usage_obj
                .get("prompt_cache_miss_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let reasoning_tokens = usage_obj
                .get("completion_tokens_details")
                .and_then(|d| d.get("reasoning_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            out.push_back(CanonicalStreamChunk::UsageDelta {
                usage: TokenUsage {
                    input_tokens,
                    output_tokens,
                    cache_read_tokens,
                    cache_write_tokens,
                    reasoning_tokens,
                },
            });
        }

        Ok(false)
    }

    fn finish_eof(&mut self, _out: &mut VecDeque<CanonicalStreamChunk>) -> Result<(), ProviderError> {
        if self.emitted_finish { Ok(()) } else { Err(ProviderError::Protocol("OpenAI Chat SSE stream truncated before finish_reason or [DONE]".into())) }
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatibleProvider {
    fn id(&self) -> &str {
        &self.cfg.id
    }

    fn model_id(&self) -> &str {
        &self.cfg.model_id
    }

    fn model_family(&self) -> &str {
        &self.cfg.model_family
    }

    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }

    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    fn endpoint(&self) -> &str {
        &self.cfg.base_url
    }

    async fn stream_completion(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        if req.offline_local_only {
            return Err(ProviderError::OfflinePrivacyLockViolation {
                provider_id: self.id().to_string(),
                endpoint: self.endpoint().to_string(),
            });
        }

        let url = self.resolved_endpoint();
        let body = self.build_wire_payload(&req);

        let mut request_builder = self.client.post(&url).json(&body);
        if let (Some(cred_id), Some(resolver)) = (&self.cfg.cred_id, &self.cfg.secret_resolver) {
            let secret = resolver.resolve_secret(cred_id).await?;
            request_builder = request_builder.header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", *secret),
            );
        }

        let resp = send_with_initial_timeout(request_builder).await?;
        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }

        let sse = response_into_sse_stream(resp);
        match self.cfg.wire_mode {
            OpenAiWireMode::Responses => Ok(Box::pin(MappedSseStream::new(
                sse,
                OpenAiResponsesMapper::default(),
            ))),
            OpenAiWireMode::ChatCompletions => {
                let origin = if self.is_deepseek_target() {
                    "deepseek"
                } else if !self.cfg.model_family.trim().is_empty() {
                    self.cfg.model_family.as_str()
                } else {
                    self.cfg.vendor.default_family()
                };
                Ok(Box::pin(MappedSseStream::new(
                    sse,
                    OpenAiChatMapper::new(origin),
                )))
            }
        }
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        let url = join_v1_endpoint(&self.cfg.base_url, "models");
        let mut rb = self.client.get(&url);
        if let (Some(cred_id), Some(resolver)) = (&self.cfg.cred_id, &self.cfg.secret_resolver) {
            let secret = resolver.resolve_secret(cred_id).await?;
            rb = rb.header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", *secret),
            );
        }
        let resp = send_with_initial_timeout(rb).await?;
        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }
        Ok(())
    }
}

// ============================================================================
// 2. Anthropic Messages Driver (`AnthropicMessagesProvider`)
// ============================================================================

#[derive(Clone)]
pub struct AnthropicMessagesConfig {
    pub id: String,
    pub model_id: String,
    pub model_family: String,
    pub base_url: String,
    pub cred_id: Option<String>,
    pub secret_resolver: Option<Arc<dyn SecretEnvelopeResolver>>,
    pub thinking_budget_tokens: Option<u32>,
}

pub struct AnthropicMessagesProvider {
    cfg: AnthropicMessagesConfig,
    client: reqwest::Client,
}

impl AnthropicMessagesProvider {
    pub fn new(cfg: AnthropicMessagesConfig) -> Result<Self, ProviderError> {
        let client = build_http_client(is_loopback_target(&cfg.base_url))?;
        Ok(Self { cfg, client })
    }

    pub fn resolved_endpoint(&self) -> String {
        join_v1_endpoint(&self.cfg.base_url, "messages")
    }

    /// Serializes `CanonicalRequest` into Anthropic `/v1/messages` JSON wire format with lossless
    /// `thinking + signature`, `redacted_thinking`, and `cache_control: {"type": "ephemeral"}`.
    pub fn build_wire_payload(&self, req: &CanonicalRequest) -> Value {
        let mut system_blocks = Vec::new();
        let mut wire_messages: Vec<Value> = Vec::new();

        for msg in &req.messages {
            match msg.role {
                CanonicalRole::System | CanonicalRole::Developer => {
                    for part in &msg.parts {
                        if let CanonicalContentPart::Text {
                            text,
                            cache_control,
                        } = part
                        {
                            let mut blk = json!({
                                "type": "text",
                                "text": text,
                            });
                            if let Some(cc) = serialize_anthropic_cache_control(cache_control) {
                                blk["cache_control"] = cc;
                            }
                            system_blocks.push(blk);
                        }
                    }
                }
                CanonicalRole::User | CanonicalRole::Tool => {
                    let mut content = Vec::new();
                    for part in &msg.parts {
                        match part {
                            CanonicalContentPart::Text {
                                text,
                                cache_control,
                            } => {
                                let mut blk = json!({ "type": "text", "text": text });
                                if let Some(cc) = serialize_anthropic_cache_control(cache_control) {
                                    blk["cache_control"] = cc;
                                }
                                content.push(blk);
                            }
                            CanonicalContentPart::Image {
                                media_type,
                                base64_or_url,
                                is_url,
                            } => {
                                let source = if *is_url {
                                    json!({ "type": "url", "url": base64_or_url })
                                } else {
                                    json!({
                                        "type": "base64",
                                        "media_type": media_type,
                                        "data": base64_or_url,
                                    })
                                };
                                let img_blk = json!({ "type": "image", "source": source });
                                // Anthropic requires all `tool_result` blocks to precede any
                                // non-`tool_result` blocks in a `user` message; nest images
                                // attached to tool results inside `tool_result.content`.
                                if msg.role == CanonicalRole::Tool
                                    && let Some(prev) = content.last_mut()
                                    && prev.get("type").and_then(Value::as_str)
                                        == Some("tool_result")
                                {
                                    let existing = prev.get("content").cloned().unwrap_or(json!(""));
                                    let mut nested = match existing {
                                        Value::Array(arr) => arr,
                                        Value::String(s) => vec![json!({ "type": "text", "text": s })],
                                        other => vec![json!({ "type": "text", "text": other.to_string() })],
                                    };
                                    nested.push(img_blk);
                                    prev["content"] = Value::Array(nested);
                                } else {
                                    content.push(img_blk);
                                }
                            }
                            CanonicalContentPart::ToolResult {
                                call_id,
                                content: result_text,
                                is_error,
                                cache_control,
                                ..
                            } => {
                                let mut blk = json!({
                                    "type": "tool_result",
                                    "tool_use_id": call_id,
                                    "content": tool_result_text(result_text, *is_error),
                                    "is_error": is_error,
                                });
                                if let Some(cc) = serialize_anthropic_cache_control(cache_control) {
                                    blk["cache_control"] = cc;
                                }
                                content.push(blk);
                            }
                            _ => {}
                        }
                    }
                    if !content.is_empty() {
                        // Anthropic forbids consecutive `user` messages (e.g., ToolResult
                        // followed by mid-turn steering/todos); merge them cleanly.
                        if let Some(prev) = wire_messages.last_mut()
                            && prev.get("role").and_then(Value::as_str) == Some("user")
                            && let Some(arr) = prev.get_mut("content").and_then(Value::as_array_mut)
                        {
                            arr.extend(content);
                        } else {
                            wire_messages.push(json!({
                                "role": "user",
                                "content": content,
                            }));
                        }
                    }
                }
                CanonicalRole::Assistant => {
                    let mut content = Vec::new();
                    for part in &msg.parts {
                        match part {
                            CanonicalContentPart::Reasoning {
                                text,
                                signature,
                                redacted_payload,
                                ..
                            } => {
                                let valid_sig =
                                    signature.as_deref().filter(|s| !s.trim().is_empty());
                                if let Some(redacted) = redacted_payload
                                    && text.is_empty()
                                {
                                    content.push(json!({
                                        "type": "redacted_thinking",
                                        "data": redacted,
                                    }));
                                } else {
                                    // Never emit a thinking block with an empty signature (HTTP 400).
                                    if let Some(sig) = valid_sig {
                                        content.push(json!({
                                            "type": "thinking",
                                            "thinking": text,
                                            "signature": sig,
                                        }));
                                    }
                                    if let Some(redacted) = redacted_payload {
                                        content.push(json!({
                                            "type": "redacted_thinking",
                                            "data": redacted,
                                        }));
                                    }
                                }
                            }
                            CanonicalContentPart::Text {
                                text,
                                cache_control,
                            } => {
                                let mut blk = json!({ "type": "text", "text": text });
                                if let Some(cc) = serialize_anthropic_cache_control(cache_control) {
                                    blk["cache_control"] = cc;
                                }
                                content.push(blk);
                            }
                            CanonicalContentPart::ToolCall {
                                call_id,
                                name,
                                arguments_json,
                            } => {
                                let parsed_input: Value = serde_json::from_str(arguments_json)
                                    .unwrap_or_else(|_| json!({}));
                                content.push(json!({
                                    "type": "tool_use",
                                    "id": call_id,
                                    "name": name,
                                    "input": parsed_input,
                                }));
                            }
                            _ => {}
                        }
                    }
                    if !content.is_empty() {
                        wire_messages.push(json!({
                            "role": "assistant",
                            "content": content,
                        }));
                    }
                }
            }
        }

        let effort_budget = req.reasoning_effort.as_deref().and_then(|effort| {
            Some(match effort.to_ascii_lowercase().as_str() {
                "low" => 4_096,
                "medium" => 8_192,
                "high" => 16_384,
                "xhigh" => 24_576,
                "max" => 32_768,
                _ => return None,
            })
        });
        let thinking_budget = req
            .thinking_budget_tokens
            .or(effort_budget)
            .or(self.cfg.thinking_budget_tokens);
        let max_tokens = req.max_output_tokens.unwrap_or(16_384).max(
            thinking_budget
                .map(|budget| budget.saturating_add(4_096))
                .unwrap_or(0),
        );
        let mut payload = json!({
            "model": self.cfg.model_id,
            "max_tokens": max_tokens,
            "stream": true,
            "messages": wire_messages,
        });

        if !system_blocks.is_empty() {
            payload["system"] = json!(system_blocks);
        }
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| {
                    let mut tool_obj = json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.input_schema,
                    });
                    if let Some(cc) = serialize_anthropic_cache_control(&t.cache_control) {
                        tool_obj["cache_control"] = cc;
                    }
                    tool_obj
                })
                .collect();
            payload["tools"] = json!(tools);
        }
        if let Some(budget) = thinking_budget {
            payload["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": budget,
            });
        }
        if thinking_budget.is_none()
            && let Some(temp) = req.temperature
        {
            payload["temperature"] = json!(temp);
        }

        payload
    }
}

#[derive(Default)]
struct AnthropicMessagesMapper {
    usage: TokenUsage,
    block_tool_ids: BTreeMap<u32, String>,
    tool_has_args: BTreeSet<u32>,
    saw_tool_call: bool,
    emitted_finish: bool,
}

impl AnthropicMessagesMapper {
    fn flush_missing_tool_args(&mut self, out: &mut VecDeque<CanonicalStreamChunk>) {
        let missing: Vec<(u32, String)> = self
            .block_tool_ids
            .iter()
            .filter(|(idx, _)| !self.tool_has_args.contains(idx))
            .map(|(&idx, cid)| (idx, cid.clone()))
            .collect();
        for (idx, cid) in missing {
            self.tool_has_args.insert(idx);
            out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                index: idx,
                call_id: Some(cid),
                arguments_delta: "{}".to_string(),
            });
        }
    }
    fn update_usage_from_json(&mut self, usage_obj: &Value) {
        if let Some(v) = usage_obj.get("input_tokens").and_then(Value::as_u64) {
            self.usage.input_tokens = v;
        }
        if let Some(v) = usage_obj.get("output_tokens").and_then(Value::as_u64) {
            self.usage.output_tokens = v;
        }
        if let Some(v) = usage_obj
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
        {
            self.usage.cache_read_tokens = v;
        }
        if let Some(v) = usage_obj
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64)
        {
            self.usage.cache_write_tokens = v;
        }
    }
}

impl SseFrameMapper for AnthropicMessagesMapper {
    fn map_frame(
        &mut self,
        frame: SseFrame,
        out: &mut VecDeque<CanonicalStreamChunk>,
    ) -> Result<bool, ProviderError> {
        let SseFrame::Event { event, data } = frame else {
            if !self.emitted_finish {
                self.emitted_finish = true;
                out.push_back(CanonicalStreamChunk::Finish { reason: if self.saw_tool_call { FinishReason::ToolCalls } else { FinishReason::Stop } });
            }
            return Ok(true);
        };

        let val: Value = serde_json::from_str(&data)
            .map_err(|e| ProviderError::Protocol(format!("Anthropic SSE JSON error: {e}")))?;
        if let Some(err) = sse_frame_error(&val, "Anthropic") { return Err(err); }
        let event_type = event
            .as_deref()
            .or_else(|| val.get("type").and_then(Value::as_str))
            .unwrap_or("");

        match event_type {
            "message_start" => {
                let msg = val.get("message").unwrap_or(&val);
                out.push_back(CanonicalStreamChunk::MessageStart {
                    message_id: msg.get("id").and_then(Value::as_str).map(str::to_string),
                    model: msg.get("model").and_then(Value::as_str).map(str::to_string),
                    role: CanonicalRole::Assistant,
                });
                if let Some(usage_obj) = msg.get("usage") {
                    self.update_usage_from_json(usage_obj);
                    out.push_back(CanonicalStreamChunk::UsageDelta { usage: self.usage });
                }
            }
            "content_block_start" => {
                let index = val.get("index").and_then(Value::as_u64).unwrap_or(0) as u32;
                if let Some(cb) = val.get("content_block") {
                    match cb.get("type").and_then(Value::as_str).unwrap_or("") {
                        "tool_use" => {
                            self.saw_tool_call = true;
                            let call_id = cb
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let name = cb
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            self.block_tool_ids.insert(index, call_id.clone());
                            out.push_back(CanonicalStreamChunk::ToolCallStart {
                                index,
                                call_id: call_id.clone(),
                                name,
                            });
                            if let Some(input_obj) = cb.get("input").and_then(Value::as_object)
                                && !input_obj.is_empty()
                            {
                                self.tool_has_args.insert(index);
                                out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                                    index,
                                    call_id: Some(call_id),
                                    arguments_delta: Value::Object(input_obj.clone()).to_string(),
                                });
                            }
                        }
                        "redacted_thinking" => {
                            let data_str = cb
                                .get("data")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            out.push_back(CanonicalStreamChunk::ReasoningDelta {
                                index,
                                text: String::new(),
                                signature_delta: None,
                                redacted_payload: Some(data_str),
                                provider_origin: Some("anthropic".to_string()),
                            });
                        }
                        "thinking" => {
                            if let Some(t) = cb.get("thinking").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                out.push_back(CanonicalStreamChunk::ReasoningDelta {
                                    index,
                                    text: t.to_string(),
                                    signature_delta: cb
                                        .get("signature")
                                        .and_then(Value::as_str)
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_string),
                                    redacted_payload: None,
                                    provider_origin: Some("anthropic".to_string()),
                                });
                            }
                        }
                        "text" => {
                            if let Some(t) = cb.get("text").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                out.push_back(CanonicalStreamChunk::TextDelta {
                                    index,
                                    text: t.to_string(),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_delta" => {
                let index = val.get("index").and_then(Value::as_u64).unwrap_or(0) as u32;
                if let Some(delta) = val.get("delta") {
                    match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text_delta" => {
                            if let Some(text) = delta.get("text").and_then(Value::as_str) {
                                out.push_back(CanonicalStreamChunk::TextDelta {
                                    index,
                                    text: text.to_string(),
                                });
                            }
                        }
                        "thinking_delta" => {
                            if let Some(thinking) = delta.get("thinking").and_then(Value::as_str) {
                                out.push_back(CanonicalStreamChunk::ReasoningDelta {
                                    index,
                                    text: thinking.to_string(),
                                    signature_delta: None,
                                    redacted_payload: None,
                                    provider_origin: Some("anthropic".to_string()),
                                });
                            }
                        }
                        "signature_delta" => {
                            if let Some(sig) = delta.get("signature").and_then(Value::as_str) {
                                out.push_back(CanonicalStreamChunk::ReasoningDelta {
                                    index,
                                    text: String::new(),
                                    signature_delta: Some(sig.to_string()),
                                    redacted_payload: None,
                                    provider_origin: Some("anthropic".to_string()),
                                });
                            }
                        }
                        "input_json_delta" => {
                            if let Some(partial) = delta.get("partial_json").and_then(Value::as_str)
                            {
                                if !partial.is_empty() {
                                    self.tool_has_args.insert(index);
                                }
                                out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                                    index,
                                    call_id: self.block_tool_ids.get(&index).cloned(),
                                    arguments_delta: partial.to_string(),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_stop" => {
                let index = val.get("index").and_then(Value::as_u64).unwrap_or(0) as u32;
                if let Some(cid) = self.block_tool_ids.get(&index).cloned()
                    && self.tool_has_args.insert(index)
                {
                    out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                        index,
                        call_id: Some(cid),
                        arguments_delta: "{}".to_string(),
                    });
                }
            }
            "message_delta" => {
                self.flush_missing_tool_args(out);
                if let Some(usage_obj) = val.get("usage") {
                    self.update_usage_from_json(usage_obj);
                    out.push_back(CanonicalStreamChunk::UsageDelta { usage: self.usage });
                }
                if let Some(stop_reason) = val
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    let reason = match stop_reason {
                        "end_turn" | "stop_sequence" => FinishReason::Stop,
                        "tool_use" => FinishReason::ToolCalls,
                        "max_tokens" => FinishReason::MaxTokens,
                        "refusal" => FinishReason::ContentFilter,
                        other => FinishReason::Other(other.to_string()),
                    };
                    self.emitted_finish = true;
                    out.push_back(CanonicalStreamChunk::Finish { reason });
                }
            }
            "message_stop" => {
                self.flush_missing_tool_args(out);
                if !self.emitted_finish {
                    self.emitted_finish = true;
                    out.push_back(CanonicalStreamChunk::Finish { reason: if self.saw_tool_call { FinishReason::ToolCalls } else { FinishReason::Stop } });
                }
                return Ok(true);
            }
            "error" => {
                if let Some(err) = sse_frame_error(&val, "Anthropic") {
                    return Err(err);
                }
                return Err(ProviderError::Protocol(format!(
                    "Anthropic stream error: {}",
                    sanitize_error_body(&data)
                )));
            }
            _ => {}
        }

        Ok(false)
    }

    fn finish_eof(&mut self, _out: &mut VecDeque<CanonicalStreamChunk>) -> Result<(), ProviderError> {
        if self.emitted_finish { Ok(()) } else { Err(ProviderError::Protocol("Anthropic SSE stream truncated before message_stop or message_delta stop_reason".into())) }
    }
}

#[async_trait]
impl ModelProvider for AnthropicMessagesProvider {
    fn id(&self) -> &str {
        &self.cfg.id
    }

    fn model_id(&self) -> &str {
        &self.cfg.model_id
    }

    fn model_family(&self) -> &str {
        &self.cfg.model_family
    }

    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }

    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    fn endpoint(&self) -> &str {
        &self.cfg.base_url
    }

    async fn stream_completion(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        if req.offline_local_only {
            return Err(ProviderError::OfflinePrivacyLockViolation {
                provider_id: self.id().to_string(),
                endpoint: self.endpoint().to_string(),
            });
        }

        let url = self.resolved_endpoint();
        let body = self.build_wire_payload(&req);

        let mut rb = self
            .client
            .post(&url)
            .header("anthropic-version", ANTHROPIC_API_VERSION)
            .json(&body);

        if let (Some(cred_id), Some(resolver)) = (&self.cfg.cred_id, &self.cfg.secret_resolver) {
            let secret = resolver.resolve_secret(cred_id).await?;
            rb = rb.header("x-api-key", &*secret);
        }

        let resp = send_with_initial_timeout(rb).await?;
        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }

        let sse = response_into_sse_stream(resp);
        Ok(Box::pin(MappedSseStream::new(
            sse,
            AnthropicMessagesMapper::default(),
        )))
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        let url = join_v1_endpoint(&self.cfg.base_url, "models");
        let mut rb = self
            .client
            .get(&url)
            .header("anthropic-version", ANTHROPIC_API_VERSION);
        if let (Some(cred_id), Some(resolver)) = (&self.cfg.cred_id, &self.cfg.secret_resolver) {
            let secret = resolver.resolve_secret(cred_id).await?;
            rb = rb.header("x-api-key", &*secret);
        }
        let resp = send_with_initial_timeout(rb).await?;
        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }
        Ok(())
    }
}

// ============================================================================
// 3. Google Gemini Driver (`GeminiProvider`)
// ============================================================================

#[derive(Clone)]
pub struct GeminiConfig {
    pub id: String,
    pub model_id: String,
    pub model_family: String,
    pub base_url: String,
    pub cred_id: Option<String>,
    pub secret_resolver: Option<Arc<dyn SecretEnvelopeResolver>>,
}

pub struct GeminiProvider {
    cfg: GeminiConfig,
    client: reqwest::Client,
}

impl GeminiProvider {
    pub fn new(cfg: GeminiConfig) -> Result<Self, ProviderError> {
        let client = build_http_client(is_loopback_target(&cfg.base_url))?;
        Ok(Self { cfg, client })
    }

    pub fn resolved_endpoint(&self) -> String {
        let base = self.cfg.base_url.trim_end_matches('/');
        format!(
            "{base}/v1beta/models/{}:streamGenerateContent?alt=sse",
            self.cfg.model_id
        )
    }

    /// Maps `CanonicalRequest` to Gemini `streamGenerateContent` JSON wire payload (`systemInstruction`,
    /// `contents`, `functionDeclarations`, and `thought` + `thoughtSignature`).
    pub fn build_wire_payload(&self, req: &CanonicalRequest) -> Value {
        let mut sys_parts = Vec::new();
        let mut contents = Vec::new();

        for msg in &req.messages {
            match msg.role {
                CanonicalRole::System | CanonicalRole::Developer => {
                    let t = msg.plain_text();
                    if !t.is_empty() {
                        sys_parts.push(json!({ "text": t }));
                    }
                }
                CanonicalRole::User | CanonicalRole::Tool => {
                    let mut parts = Vec::new();
                    for part in &msg.parts {
                        match part {
                            CanonicalContentPart::Text { text, .. } => {
                                parts.push(json!({ "text": text }));
                            }
                            CanonicalContentPart::Image {
                                media_type,
                                base64_or_url,
                                is_url,
                            } => {
                                if *is_url {
                                    parts.push(json!({
                                        "fileData": {
                                            "mimeType": media_type,
                                            "fileUri": base64_or_url,
                                        }
                                    }));
                                } else {
                                    parts.push(json!({
                                        "inlineData": {
                                            "mimeType": media_type,
                                            "data": base64_or_url,
                                        }
                                    }));
                                }
                            }
                            CanonicalContentPart::ToolResult {
                                call_id,
                                name,
                                content,
                                is_error,
                                ..
                            } => {
                                parts.push(json!({
                                    "functionResponse": {
                                        "name": name.clone().unwrap_or_else(|| call_id.clone()),
                                        "response": {
                                            "call_id": call_id,
                                            "result": tool_result_text(content, *is_error),
                                            "is_error": is_error,
                                        }
                                    }
                                }));
                            }
                            _ => {}
                        }
                    }
                    if !parts.is_empty() {
                        contents.push(json!({
                            "role": "user",
                            "parts": parts,
                        }));
                    }
                }
                CanonicalRole::Assistant => {
                    let has_tool_calls = msg
                        .parts
                        .iter()
                        .any(|p| matches!(p, CanonicalContentPart::ToolCall { .. }));
                    let mut pending_fc_sig: Option<String> = None;
                    let mut parts = Vec::new();
                    for part in &msg.parts {
                        match part {
                            CanonicalContentPart::Reasoning {
                                text, signature, ..
                            } => {
                                if has_tool_calls && text.is_empty() {
                                    // Re-attach Gemini 2.5+/3+/4 thoughtSignature directly onto
                                    // the first functionCall part instead of an empty thought part.
                                    if let Some(sig) = signature {
                                        pending_fc_sig = Some(sig.clone());
                                    }
                                } else {
                                    let mut p = json!({
                                        "text": text,
                                        "thought": true,
                                    });
                                    if let Some(sig) = signature {
                                        p["thoughtSignature"] = json!(sig);
                                        if has_tool_calls && pending_fc_sig.is_none() {
                                            pending_fc_sig = Some(sig.clone());
                                        }
                                    }
                                    parts.push(p);
                                }
                            }
                            CanonicalContentPart::Text { text, .. } => {
                                parts.push(json!({ "text": text }));
                            }
                            CanonicalContentPart::ToolCall {
                                name,
                                arguments_json,
                                ..
                            } => {
                                let args: Value = serde_json::from_str(arguments_json)
                                    .unwrap_or_else(|_| json!({}));
                                let mut fc_part = json!({
                                    "functionCall": {
                                        "name": name,
                                        "args": args,
                                    }
                                });
                                if let Some(sig) = pending_fc_sig.take() {
                                    fc_part["thoughtSignature"] = json!(sig);
                                }
                                parts.push(fc_part);
                            }
                            _ => {}
                        }
                    }
                    if !parts.is_empty() {
                        contents.push(json!({
                            "role": "model",
                            "parts": parts,
                        }));
                    }
                }
            }
        }

        let mut payload = json!({ "contents": contents });

        if !sys_parts.is_empty() {
            payload["systemInstruction"] = json!({ "parts": sys_parts });
        }
        if !req.tools.is_empty() {
            let declarations: Vec<Value> = req
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.input_schema,
                    })
                })
                .collect();
            payload["tools"] = json!([{ "functionDeclarations": declarations }]);
        }

        let mut gen_cfg = serde_json::Map::new();
        if let Some(max_tokens) = req.max_output_tokens {
            gen_cfg.insert("maxOutputTokens".to_string(), json!(max_tokens));
        }
        if let Some(temp) = req.temperature {
            gen_cfg.insert("temperature".to_string(), json!(temp));
        }
        if let Some(ref effort) = req.reasoning_effort {
            gen_cfg.insert(
                "thinkingConfig".to_string(),
                json!({ "includeThoughts": true, "thinkingLevel": effort }),
            );
        }
        if !gen_cfg.is_empty() {
            payload["generationConfig"] = Value::Object(gen_cfg);
        }

        payload
    }
}

#[derive(Default)]
struct GeminiStreamMapper {
    emitted_start: bool,
    saw_tool_call: bool,
    next_tool_seq: u32,
    emitted_finish: bool,
}

impl SseFrameMapper for GeminiStreamMapper {
    fn map_frame(
        &mut self,
        frame: SseFrame,
        out: &mut VecDeque<CanonicalStreamChunk>,
    ) -> Result<bool, ProviderError> {
        let SseFrame::Event { data, .. } = frame else {
            if !self.emitted_finish {
                self.emitted_finish = true;
                out.push_back(CanonicalStreamChunk::Finish { reason: if self.saw_tool_call { FinishReason::ToolCalls } else { FinishReason::Stop } });
            }
            return Ok(true);
        };

        let val: Value = serde_json::from_str(&data)
            .map_err(|e| ProviderError::Protocol(format!("Gemini SSE JSON error: {e}")))?;
        if let Some(err) = sse_frame_error(&val, "Gemini") { return Err(err); }

        if !self.emitted_start {
            self.emitted_start = true;
            out.push_back(CanonicalStreamChunk::MessageStart {
                message_id: val
                    .get("responseId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                model: val
                    .get("modelVersion")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                role: CanonicalRole::Assistant,
            });
        }

        let mut pending_finish: Option<FinishReason> = None;

        if let Some(candidates) = val.get("candidates").and_then(Value::as_array)
            && let Some(cand) = candidates.first()
        {
            if let Some(parts) = cand
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            {
                for part in parts {
                    let is_thought = part
                        .get("thought")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let thought_sig = part
                        .get("thoughtSignature")
                        .and_then(Value::as_str)
                        .map(str::to_string);

                    if is_thought {
                        let text = part
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        out.push_back(CanonicalStreamChunk::ReasoningDelta {
                            index: 0,
                            text,
                            signature_delta: thought_sig,
                            redacted_payload: None,
                            provider_origin: Some("gemini".to_string()),
                        });
                    } else if let Some(fc) = part.get("functionCall") {
                        if let Some(sig) = thought_sig {
                            out.push_back(CanonicalStreamChunk::ReasoningDelta {
                                index: 0,
                                text: String::new(),
                                signature_delta: Some(sig),
                                redacted_payload: None,
                                provider_origin: Some("gemini".to_string()),
                            });
                        }
                        self.saw_tool_call = true;
                        let tool_idx = 2 + self.next_tool_seq;
                        self.next_tool_seq += 1;
                        let call_id = fc
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("gemini_call_{}", self.next_tool_seq));
                        let name = fc
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let args_json = fc
                            .get("args")
                            .map(|a| a.to_string())
                            .unwrap_or_else(|| "{}".to_string());
                        out.push_back(CanonicalStreamChunk::ToolCallStart {
                            index: tool_idx,
                            call_id: call_id.clone(),
                            name,
                        });
                        out.push_back(CanonicalStreamChunk::ToolCallArgumentsDelta {
                            index: tool_idx,
                            call_id: Some(call_id),
                            arguments_delta: args_json,
                        });
                    } else if let Some(text) = part.get("text").and_then(Value::as_str) {
                        if let Some(sig) = thought_sig {
                            out.push_back(CanonicalStreamChunk::ReasoningDelta {
                                index: 0,
                                text: String::new(),
                                signature_delta: Some(sig),
                                redacted_payload: None,
                                provider_origin: Some("gemini".to_string()),
                            });
                        }
                        out.push_back(CanonicalStreamChunk::TextDelta {
                            index: 1,
                            text: text.to_string(),
                        });
                    }
                }
            }

            if let Some(fr) = cand.get("finishReason").and_then(Value::as_str) {
                self.emitted_finish = true;
                pending_finish = Some(match fr {
                    "STOP" => {
                        if self.saw_tool_call {
                            FinishReason::ToolCalls
                        } else {
                            FinishReason::Stop
                        }
                    }
                    "MAX_TOKENS" => FinishReason::MaxTokens,
                    "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" => {
                        FinishReason::ContentFilter
                    }
                    other => FinishReason::Other(other.to_string()),
                });
            }
        }

        if let Some(meta) = val.get("usageMetadata") {
            let input_tokens = meta
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let output_tokens = meta
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cache_read_tokens = meta
                .get("cachedContentTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let reasoning_tokens = meta
                .get("thoughtsTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            out.push_back(CanonicalStreamChunk::UsageDelta {
                usage: TokenUsage {
                    input_tokens,
                    output_tokens,
                    cache_read_tokens,
                    cache_write_tokens: 0,
                    reasoning_tokens,
                },
            });
        }

        if let Some(reason) = pending_finish {
            out.push_back(CanonicalStreamChunk::Finish { reason });
        }

        Ok(false)
    }

    fn finish_eof(&mut self, _out: &mut VecDeque<CanonicalStreamChunk>) -> Result<(), ProviderError> {
        if self.emitted_finish { Ok(()) } else { Err(ProviderError::Protocol("Gemini SSE stream truncated before finishReason or [DONE]".into())) }
    }
}

#[async_trait]
impl ModelProvider for GeminiProvider {
    fn id(&self) -> &str {
        &self.cfg.id
    }

    fn model_id(&self) -> &str {
        &self.cfg.model_id
    }

    fn model_family(&self) -> &str {
        &self.cfg.model_family
    }

    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }

    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    fn endpoint(&self) -> &str {
        &self.cfg.base_url
    }

    async fn stream_completion(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        if req.offline_local_only {
            return Err(ProviderError::OfflinePrivacyLockViolation {
                provider_id: self.id().to_string(),
                endpoint: self.endpoint().to_string(),
            });
        }

        let url = self.resolved_endpoint();
        let body = self.build_wire_payload(&req);

        let mut rb = self.client.post(&url).json(&body);
        if let (Some(cred_id), Some(resolver)) = (&self.cfg.cred_id, &self.cfg.secret_resolver) {
            let secret = resolver.resolve_secret(cred_id).await?;
            rb = rb.header("x-goog-api-key", &*secret);
        }

        let resp = send_with_initial_timeout(rb).await?;
        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }

        let sse = response_into_sse_stream(resp);
        Ok(Box::pin(MappedSseStream::new(
            sse,
            GeminiStreamMapper::default(),
        )))
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        let base = self.cfg.base_url.trim_end_matches('/');
        let url = format!("{base}/v1beta/models");
        let mut rb = self.client.get(&url);
        if let (Some(cred_id), Some(resolver)) = (&self.cfg.cred_id, &self.cfg.secret_resolver) {
            let secret = resolver.resolve_secret(cred_id).await?;
            rb = rb.header("x-goog-api-key", &*secret);
        }
        let resp = rb
            .send()
            .await
            .map_err(|e| ProviderError::Transport(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }
        Ok(())
    }
}

// ============================================================================
// 4. Local Privacy Driver (`LocalInferenceProvider` for Ollama & Apple Silicon MLX)
// ============================================================================

/// Local on-device inference runtime kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LocalEngineKind {
    Ollama,
    AppleSiliconMlx,
}

impl LocalEngineKind {
    pub fn default_family(&self) -> &'static str {
        match self {
            Self::Ollama => "local-ollama",
            Self::AppleSiliconMlx => "local-apple-mlx",
        }
    }
}

/// Strictly loopback-bound local inference provider (`127.0.0.1`, `::1`, `localhost`).
///
/// Validates loopback binding at BOTH construction AND request time and disables all HTTP proxies
/// so `offline_local_only` workloads can never egress off-machine.
pub struct LocalInferenceProvider {
    id: String,
    engine_kind: LocalEngineKind,
    model_id: String,
    model_family: String,
    base_url: String,
    client: reqwest::Client,
}

impl LocalInferenceProvider {
    pub fn new(
        id: impl Into<String>,
        engine_kind: LocalEngineKind,
        model_id: impl Into<String>,
        base_url: impl Into<String>,
    ) -> Result<Self, ProviderError> {
        let base_url = base_url.into();
        // Construction-time loopback enforcement.
        validate_loopback_endpoint(&base_url)?;
        // Dedicated proxy-free client so OS/env proxies can never intercept local traffic.
        let client = build_http_client(true)?;
        Ok(Self {
            id: id.into(),
            engine_kind,
            model_id: model_id.into(),
            model_family: engine_kind.default_family().to_string(),
            base_url,
            client,
        })
    }

    pub fn with_model_family(mut self, model_family: impl Into<String>) -> Self {
        self.model_family = model_family.into();
        self
    }

    pub fn engine_kind(&self) -> LocalEngineKind {
        self.engine_kind
    }

    #[cfg(test)]
    pub(crate) fn override_base_url_for_request_guard_test(&mut self, tampered: impl Into<String>) {
        self.base_url = tampered.into();
    }
}

#[async_trait]
impl ModelProvider for LocalInferenceProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn model_family(&self) -> &str {
        &self.model_family
    }

    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }

    fn locality(&self) -> ProviderLocality {
        ProviderLocality::LocalLoopback
    }

    fn endpoint(&self) -> &str {
        &self.base_url
    }

    async fn stream_completion(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        // Request-time loopback defense-in-depth validation.
        validate_loopback_endpoint(&self.base_url)?;

        let url = join_v1_endpoint(&self.base_url, "chat/completions");
        // Verify constructed request URL also remains strictly loopback.
        validate_loopback_endpoint(&url)?;

        let body = build_openai_chat_payload(&self.model_id, &req.messages, &req, true);
        let resp = send_with_initial_timeout(self.client.post(&url).json(&body)).await?;

        if resp.status().is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("<missing Location header>");
            return Err(ProviderError::Protocol(format!(
                "HTTP {} redirect rejected for local loopback inference endpoint (location: {location})",
                resp.status().as_u16()
            )));
        }

        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }

        let sse = response_into_sse_stream(resp);
        let origin = if !self.model_family.trim().is_empty() {
            self.model_family.as_str()
        } else {
            self.engine_kind.default_family()
        };
        Ok(Box::pin(MappedSseStream::new(
            sse,
            OpenAiChatMapper::new(origin),
        )))
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        validate_loopback_endpoint(&self.base_url)?;
        let url = match self.engine_kind {
            LocalEngineKind::Ollama => {
                format!("{}/api/tags", self.base_url.trim_end_matches('/'))
            }
            LocalEngineKind::AppleSiliconMlx => join_v1_endpoint(&self.base_url, "models"),
        };
        validate_loopback_endpoint(&url)?;

        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| ProviderError::Transport(e.to_string()))?;
        if resp.status().is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("<missing Location header>");
            return Err(ProviderError::Protocol(format!(
                "HTTP {} redirect rejected for local loopback health probe (location: {location})",
                resp.status().as_u16()
            )));
        }
        if !resp.status().is_success() {
            return Err(map_non_success_response(resp).await);
        }
        Ok(())
    }
}

#[cfg(test)]
mod wire_regression_tests {
    use super::*;
    use nexus_types::ModelRole;

    #[test]
    fn continuation_nudge_never_serializes_empty_anthropic_content() {
        let provider = AnthropicMessagesProvider::new(AnthropicMessagesConfig {
            id: "test".into(),
            model_id: "claude-test".into(),
            model_family: "anthropic".into(),
            base_url: "http://127.0.0.1:1".into(),
            cred_id: None,
            secret_resolver: None,
            thinking_budget_tokens: None,
        })
        .unwrap();
        let payload = provider.build_wire_payload(&CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::new(CanonicalRole::Tool, Vec::new())],
        ));
        assert!(payload["messages"].as_array().unwrap().is_empty());
    }

    #[test]
    fn continuation_nudge_never_serializes_empty_gemini_parts() {
        let provider = GeminiProvider::new(GeminiConfig {
            id: "test".into(),
            model_id: "gemini-test".into(),
            model_family: "gemini".into(),
            base_url: "http://127.0.0.1:1".into(),
            cred_id: None,
            secret_resolver: None,
        })
        .unwrap();
        let payload = provider.build_wire_payload(&CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::new(CanonicalRole::Tool, Vec::new())],
        ));
        assert!(payload["contents"].as_array().unwrap().is_empty());
    }

    #[test]
    fn chat_mapper_buffers_split_tool_names_and_allocates_missing_indices() {
        let mut mapper = OpenAiChatMapper::new("test");
        let mut out = VecDeque::new();
        mapper.map_frame(SseFrame::Event { event: None, data: json!({"choices":[{"delta":{"tool_calls":[{"id":"call-a","function":{}}]}}]}).to_string() }, &mut out).unwrap();
        assert!(!out.iter().any(|c| matches!(c, CanonicalStreamChunk::ToolCallStart { .. })));
        mapper.map_frame(SseFrame::Event { event: None, data: json!({"choices":[{"delta":{"tool_calls":[{"id":"call-a","function":{"name":"read"}}]}}]}).to_string() }, &mut out).unwrap();
        assert!(out.iter().any(|c| matches!(c, CanonicalStreamChunk::ToolCallStart { call_id, name, .. } if call_id == "call-a" && name == "read")));
        out.clear();
        mapper.map_frame(SseFrame::Event { event: None, data: json!({"choices":[{"delta":{"tool_calls":[{"id":"call-b","function":{"name":"write"}},{"id":"call-c","function":{"name":"grep"}}]}}]}).to_string() }, &mut out).unwrap();
        let indices: BTreeSet<u32> = out.iter().filter_map(|chunk| match chunk { CanonicalStreamChunk::ToolCallStart { index, .. } => Some(*index), _ => None }).collect();
        assert_eq!(indices.len(), 2);
    }

    #[test]
    fn all_track_a_mappers_reject_error_frames_and_truncated_eof() {
        let error = SseFrame::Event { event: None, data: json!({"error":{"message":"quota"}}).to_string() };
        let mut out = VecDeque::new();
        assert!(OpenAiResponsesMapper::default().map_frame(error.clone(), &mut out).is_err());
        assert!(OpenAiChatMapper::new("test").map_frame(error.clone(), &mut out).is_err());
        assert!(AnthropicMessagesMapper::default().map_frame(error.clone(), &mut out).is_err());
        assert!(GeminiStreamMapper::default().map_frame(error, &mut out).is_err());
        assert!(OpenAiResponsesMapper::default().finish_eof(&mut out).is_err());
        assert!(OpenAiChatMapper::new("test").finish_eof(&mut out).is_err());
        assert!(AnthropicMessagesMapper::default().finish_eof(&mut out).is_err());
        assert!(GeminiStreamMapper::default().finish_eof(&mut out).is_err());
    }

    #[test]
    fn tool_errors_are_explicit_and_tool_images_are_preserved() {
        let tool = CanonicalMessageIR::new(CanonicalRole::Tool, vec![
            CanonicalContentPart::ToolResult { call_id: "call-1".into(), name: Some("read".into()), content: "permission denied".into(), is_error: true, cache_control: None },
            CanonicalContentPart::Image { media_type: "image/png".into(), base64_or_url: "aGVsbG8=".into(), is_url: false },
        ]);
        let req = CanonicalRequest::new(ModelRole::SessionPrimary, vec![tool]);
        let provider = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig { id: "test".into(), model_id: "test".into(), model_family: "test".into(), base_url: "http://127.0.0.1:1".into(), wire_mode: OpenAiWireMode::ChatCompletions, vendor: OpenAiVendor::Generic, cred_id: None, secret_resolver: None }).unwrap();
        let content = &provider.build_wire_payload(&req)["messages"][0]["content"];
        assert!(content[0]["text"].as_str().unwrap().starts_with("[TOOL ERROR]"));
        assert_eq!(content[1]["type"], "image_url");
        let responses = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig { id: "test".into(), model_id: "test".into(), model_family: "test".into(), base_url: "http://127.0.0.1:1".into(), wire_mode: OpenAiWireMode::Responses, vendor: OpenAiVendor::Generic, cred_id: None, secret_resolver: None }).unwrap();
        let output = &responses.build_wire_payload(&req)["input"][0]["output"];
        assert_eq!(output[1]["type"], "input_image");
    }

    #[test]
    fn parallel_tool_results_in_single_message_emit_separate_outputs_and_bind_images_locally() {
        let tool = CanonicalMessageIR::new(
            CanonicalRole::Tool,
            vec![
                CanonicalContentPart::ToolResult {
                    call_id: "call-1".into(),
                    name: Some("fs_read".into()),
                    content: "image read".into(),
                    is_error: false,
                    cache_control: None,
                },
                CanonicalContentPart::Image {
                    media_type: "image/png".into(),
                    base64_or_url: "aGVsbG8=".into(),
                    is_url: false,
                },
                CanonicalContentPart::ToolResult {
                    call_id: "call-2".into(),
                    name: Some("grep".into()),
                    content: "line 42".into(),
                    is_error: false,
                    cache_control: None,
                },
            ],
        );
        let req = CanonicalRequest::new(ModelRole::SessionPrimary, vec![tool]);

        let responses = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
            id: "test".into(),
            model_id: "test".into(),
            model_family: "test".into(),
            base_url: "http://127.0.0.1:1".into(),
            wire_mode: OpenAiWireMode::Responses,
            vendor: OpenAiVendor::Generic,
            cred_id: None,
            secret_resolver: None,
        })
        .unwrap();
        let resp_items = responses.build_wire_payload(&req)["input"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(resp_items.len(), 2, "must emit one function_call_output per parallel ToolResult");
        assert_eq!(resp_items[0]["call_id"], "call-1");
        assert_eq!(resp_items[0]["output"].as_array().unwrap().len(), 2);
        assert_eq!(resp_items[0]["output"][1]["type"], "input_image");
        assert_eq!(resp_items[1]["call_id"], "call-2");
        assert_eq!(resp_items[1]["output"], "line 42");

        let chat = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
            id: "test".into(),
            model_id: "test".into(),
            model_family: "test".into(),
            base_url: "http://127.0.0.1:1".into(),
            wire_mode: OpenAiWireMode::ChatCompletions,
            vendor: OpenAiVendor::Generic,
            cred_id: None,
            secret_resolver: None,
        })
        .unwrap();
        let chat_msgs = chat.build_wire_payload(&req)["messages"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(chat_msgs.len(), 2);
        assert_eq!(chat_msgs[0]["tool_call_id"], "call-1");
        assert_eq!(chat_msgs[0]["content"].as_array().unwrap().len(), 2);
        assert_eq!(chat_msgs[0]["content"][1]["type"], "image_url");
        assert_eq!(chat_msgs[1]["tool_call_id"], "call-2");
        assert_eq!(chat_msgs[1]["content"], "line 42");
    }

    #[test]
    fn chat_mapper_preserves_split_chunk_id_when_second_chunk_omits_id_and_ignores_null_error() {
        let mut mapper = OpenAiChatMapper::new("test");
        let mut out = VecDeque::new();
        mapper
            .map_frame(
                SseFrame::Event {
                    event: None,
                    data: json!({
                        "error": null,
                        "choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call-split-id", "function": {}}]}}]
                    })
                    .to_string(),
                },
                &mut out,
            )
            .expect("null error field must not fail frame");
        assert!(!out.iter().any(|c| matches!(c, CanonicalStreamChunk::ToolCallStart { .. })));

        mapper
            .map_frame(
                SseFrame::Event {
                    event: None,
                    data: json!({
                        "choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"name": "fs_read"}}]}}]
                    })
                    .to_string(),
                },
                &mut out,
            )
            .unwrap();
        assert!(out.iter().any(|c| matches!(
            c,
            CanonicalStreamChunk::ToolCallStart { call_id, name, .. }
            if call_id == "call-split-id" && name == "fs_read"
        )));
    }

    #[test]
    fn responses_mapper_handles_incomplete_mid_tool_call_and_reasoning_id_echo() {
        let mut mapper = OpenAiResponsesMapper::default();
        let mut out = VecDeque::new();
        mapper
            .map_frame(
                SseFrame::Event {
                    event: Some("response.output_item.added".into()),
                    data: json!({
                        "output_index": 0,
                        "item": {"type": "function_call", "call_id": "fc_1", "name": "fs_edit"}
                    })
                    .to_string(),
                },
                &mut out,
            )
            .unwrap();
        mapper
            .map_frame(
                SseFrame::Event {
                    event: Some("response.function_call_arguments.delta".into()),
                    data: json!({"output_index": 0, "delta": "{\"path\":\"a.rs\""}).to_string(),
                },
                &mut out,
            )
            .unwrap();
        let done = mapper
            .map_frame(
                SseFrame::Event {
                    event: Some("response.incomplete".into()),
                    data: json!({
                        "type": "response.incomplete",
                        "response": {
                            "status": "incomplete",
                            "incomplete_details": { "reason": "max_output_tokens" }
                        }
                    })
                    .to_string(),
                },
                &mut out,
            )
            .unwrap();
        assert!(done);
        assert!(matches!(
            out.back(),
            Some(CanonicalStreamChunk::Finish {
                reason: FinishReason::MaxTokens
            })
        ));
        mapper.finish_eof(&mut out).unwrap();

        // Reasoning ID echo in Responses payload
        let req = CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::new(
                CanonicalRole::Assistant,
                vec![CanonicalContentPart::Reasoning {
                    text: "plan".into(),
                    signature: Some("rs_012345".into()),
                    redacted_payload: Some("enc_blob".into()),
                    provider_origin: Some("openai_responses".into()),
                }],
            )],
        );
        let payload = build_openai_responses_payload("gpt-6.3-astra", &req);
        assert_eq!(payload["input"][0]["id"], "rs_012345");
        assert_eq!(payload["input"][0]["encrypted_content"], "enc_blob");
    }

    #[test]
    fn anthropic_zero_arg_tool_nested_images_and_merged_users_conform_to_wire_spec() {
        let mut mapper = AnthropicMessagesMapper::default();
        let mut out = VecDeque::new();
        mapper
            .map_frame(
                SseFrame::Event {
                    event: Some("content_block_start".into()),
                    data: json!({
                        "index": 0,
                        "content_block": {"type": "tool_use", "id": "tu_0", "name": "pty_list", "input": {}}
                    })
                    .to_string(),
                },
                &mut out,
            )
            .unwrap();
        mapper
            .map_frame(
                SseFrame::Event {
                    event: Some("content_block_stop".into()),
                    data: json!({"index": 0}).to_string(),
                },
                &mut out,
            )
            .unwrap();
        mapper
            .map_frame(
                SseFrame::Event {
                    event: Some("message_delta".into()),
                    data: json!({"delta": {"stop_reason": "tool_use"}}).to_string(),
                },
                &mut out,
            )
            .unwrap();
        let mut acc = crate::StreamAccumulator::new();
        for chunk in out {
            acc.push(chunk);
        }
        let (msg, _, _) = acc.finish();
        assert!(msg.parts.iter().any(|p| matches!(
            p,
            CanonicalContentPart::ToolCall { name, arguments_json, .. }
                if name == "pty_list" && arguments_json == "{}"
        )));

        let provider = AnthropicMessagesProvider::new(AnthropicMessagesConfig {
            id: "anth".into(),
            model_id: "claude-sonnet".into(),
            model_family: "claude".into(),
            base_url: "http://127.0.0.1:1".into(),
            cred_id: None,
            secret_resolver: None,
            thinking_budget_tokens: None,
        })
        .unwrap();
        let req = CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![
                CanonicalMessageIR::new(
                    CanonicalRole::Assistant,
                    vec![
                        // Unsigned foreign reasoning must never emit `"signature": ""`
                        CanonicalContentPart::Reasoning {
                            text: "foreign".into(),
                            signature: None,
                            redacted_payload: None,
                            provider_origin: Some("deepseek".into()),
                        },
                        CanonicalContentPart::ToolCall {
                            call_id: "c1".into(),
                            name: "fs_read".into(),
                            arguments_json: "{}".into(),
                        },
                    ],
                ),
                CanonicalMessageIR::new(
                    CanonicalRole::Tool,
                    vec![
                        CanonicalContentPart::ToolResult {
                            call_id: "c1".into(),
                            name: Some("fs_read".into()),
                            content: "ok".into(),
                            is_error: false,
                            cache_control: None,
                        },
                        CanonicalContentPart::Image {
                            media_type: "image/png".into(),
                            base64_or_url: "aGVsbG8=".into(),
                            is_url: false,
                        },
                        CanonicalContentPart::ToolResult {
                            call_id: "c2".into(),
                            name: Some("grep".into()),
                            content: "hit".into(),
                            is_error: false,
                            cache_control: None,
                        },
                    ],
                ),
                CanonicalMessageIR::user_text("[Live steering] focus on tests"),
            ],
        );
        let payload = provider.build_wire_payload(&req);
        let msgs = payload["messages"].as_array().unwrap();
        // Assistant + single merged User (Tool + User steering)
        assert_eq!(msgs.len(), 2);
        // Unsigned thinking skipped
        let asst_blocks = msgs[0]["content"].as_array().unwrap();
        assert!(!asst_blocks.iter().any(|b| b["type"] == "thinking"));
        // Merged user content: tool_result(c1 with nested image), tool_result(c2), steering text
        let user_blocks = msgs[1]["content"].as_array().unwrap();
        assert_eq!(user_blocks.len(), 3);
        assert_eq!(user_blocks[0]["type"], "tool_result");
        assert_eq!(user_blocks[0]["content"][1]["type"], "image");
        assert_eq!(user_blocks[1]["type"], "tool_result");
        assert_eq!(user_blocks[2]["type"], "text");
    }

    #[test]
    fn gemini_reattaches_thought_signature_to_function_call() {
        let provider = GeminiProvider::new(GeminiConfig {
            id: "gem".into(),
            model_id: "gemini-2.5-pro".into(),
            model_family: "gemini".into(),
            base_url: "http://127.0.0.1:1".into(),
            cred_id: None,
            secret_resolver: None,
        })
        .unwrap();
        let req = CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::new(
                CanonicalRole::Assistant,
                vec![
                    CanonicalContentPart::Reasoning {
                        text: String::new(),
                        signature: Some("sig_fc_99".into()),
                        redacted_payload: None,
                        provider_origin: Some("gemini".into()),
                    },
                    CanonicalContentPart::ToolCall {
                        call_id: "g1".into(),
                        name: "fs_read".into(),
                        arguments_json: "{\"path\":\"README.md\"}".into(),
                    },
                ],
            )],
        );
        let payload = provider.build_wire_payload(&req);
        let parts = payload["contents"][0]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0]["functionCall"]["name"], "fs_read");
        assert_eq!(parts[0]["thoughtSignature"], "sig_fc_99");
    }

    #[test]
    fn retry_after_http_date_and_sse_overloaded_error_are_failover_eligible() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, "2.5".parse().unwrap());
        assert_eq!(parse_retry_after_ms_with_now(&headers, 0), Some(2_500));

        headers.insert(
            reqwest::header::RETRY_AFTER,
            "Sun, 13 Dec 2026 02:30:10 GMT".parse().unwrap(),
        );
        let base_ms = parse_http_date_to_epoch_secs("Sun, 13 Dec 2026 02:30:00 GMT").unwrap() as u64
            * 1_000;
        assert_eq!(parse_retry_after_ms_with_now(&headers, base_ms), Some(10_000));

        let overloaded = sse_frame_error(
            &json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
            "Anthropic",
        )
        .unwrap();
        assert!(overloaded.should_sink_and_failover());

        let rate_err = sse_frame_error(
            &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
            "OpenAI",
        )
        .unwrap();
        assert!(rate_err.should_sink_and_failover());

        let quota_err = sse_frame_error(
            &json!({"error": {"code": "insufficient_quota", "message": "no balance"}}),
            "OpenAI",
        )
        .unwrap();
        assert!(quota_err.should_sink_and_failover());

        // Empty-data ping event is ignored by SseParser without crashing mappers
        let mut parser = crate::sse::SseParser::new();
        parser.feed_bytes(b"event: ping\n\n").unwrap();
        assert!(parser.pop_frame().is_none());

        // HTML error body is sanitized cleanly
        let clean = sanitize_error_body("<!DOCTYPE html><html><head><title>502 Bad Gateway</title></head><body>huge</body></html>");
        assert_eq!(clean, "HTML error page: 502 Bad Gateway");
    }

    #[tokio::test]
    async fn http_402_and_401_fail_over_across_pool_candidates() {
        use axum::{Router, http::StatusCode, routing::post};
        use futures_util::StreamExt;

        let app = Router::new()
            .route(
                "/quota/v1/chat/completions",
                post(|| async { (StatusCode::PAYMENT_REQUIRED, "insufficient credits") }),
            )
            .route(
                "/auth/v1/chat/completions",
                post(|| async { (StatusCode::UNAUTHORIZED, "expired key") }),
            )
            .route(
                "/healthy/v1/chat/completions",
                post(|| async {
                    (
                        StatusCode::OK,
                        [("content-type", "text/event-stream")],
                        concat!(
                            "data: {\"id\":\"ok1\",\"model\":\"backup\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"recovered\"},\"finish_reason\":\"stop\"}]}\n\n",
                            "data: [DONE]\n\n"
                        ),
                    )
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let make = |id: &str, path: &str| {
            Arc::new(
                OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
                    id: id.into(),
                    model_id: id.into(),
                    model_family: "openai-gpt".into(),
                    base_url: format!("http://{addr}/{path}"),
                    wire_mode: OpenAiWireMode::ChatCompletions,
                    vendor: OpenAiVendor::Generic,
                    cred_id: None,
                    secret_resolver: None,
                })
                .unwrap(),
            ) as Arc<dyn ModelProvider>
        };

        let billing = Arc::new(crate::BillingLedger::new());
        let router = crate::RoleModelRouter::new(
            crate::RouterConfig {
                max_retries: 0,
                ..Default::default()
            },
            billing,
        );
        router.set_role_pool(
            ModelRole::SessionPrimary,
            vec![
                make("p-402", "quota"),
                make("p-401", "auth"),
                make("p-ok", "healthy"),
            ],
        );

        let req = CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::user_text("hi")],
        );
        let mut routed = router.route_stream(req).await.expect("must fail over past 402 and 401");
        assert_eq!(routed.provider_id, "p-ok");
        let mut text = String::new();
        while let Some(item) = routed.stream.next().await {
            if let Ok(CanonicalStreamChunk::TextDelta { text: t, .. }) = item {
                text.push_str(&t);
            }
        }
        assert_eq!(text, "recovered");
        srv.abort();
    }
}

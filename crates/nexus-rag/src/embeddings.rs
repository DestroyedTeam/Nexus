//! Pluggable embedding providers: Magpie / OpenAI-compatible `/v1/embeddings`, local Ollama,
//! and a deterministic offline `local_hash` fallback (clearly labeled so callers never mistake
//! it for neural embeddings), plus an `AutoEmbeddingProvider` that picks the best available
//! endpoint while honoring the `offline_local_only` L2 security lock.

use crate::error::{RagError, RagResult};
use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Provider label reserved for the deterministic offline hash fallback. The UI and callers MUST
/// check this label before presenting results as "neural" embeddings.
pub const LOCAL_HASH_PROVIDER: &str = "local_hash";
pub const LOCAL_HASH_DIMENSIONS: usize = 256;

/// A batch embedding provider. Implementations are `Send + Sync` and safe to share across tasks.
#[async_trait]
pub trait EmbeddingProvider: Send + Sync {
    /// Stable machine-readable provider name (e.g. `openai`, `magpie`, `ollama`, `local_hash`).
    fn provider_name(&self) -> String;
    /// Fixed output dimensionality.
    fn dimensions(&self) -> usize;
    /// Embed a batch of texts into L2-normalized vectors, one row per input (order preserved).
    async fn embed_batch(&self, inputs: &[String]) -> RagResult<Vec<Vec<f32>>>;
}

/// OpenAI-compatible `/embeddings` HTTP client (Magpie gateway, OpenAI, or local Ollama).
pub struct OpenAiCompatibleEmbeddingProvider {
    base_url: String,
    api_key: Option<String>,
    model: String,
    dimensions: Option<usize>,
    client: reqwest::Client,
    batch_size: usize,
}

impl OpenAiCompatibleEmbeddingProvider {
    /// Raw constructor. `base_url` should already include the `/v1` suffix when applicable.
    pub fn new(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key,
            model: model.into(),
            dimensions: None,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("failed to build embedding HTTP client"),
            batch_size: 64,
        }
    }

    /// Override the expected output dimensionality (validated against the first response).
    pub fn with_dimensions(mut self, dims: usize) -> Self {
        self.dimensions = Some(dims);
        self
    }

    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size.max(1);
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Configure from Magpie gateway env (`MAGPIE_BASE_URL` + `MAGPIE_API_KEY`); `None` if unset.
    pub fn from_magpie_env() -> Option<Self> {
        let base = std::env::var("MAGPIE_BASE_URL").ok()?;
        let key = std::env::var("MAGPIE_API_KEY").ok();
        let model = std::env::var("MAGPIE_EMBEDDING_MODEL")
            .unwrap_or_else(|_| "text-embedding-3-small".to_string());
        Some(Self::new(base, model, key))
    }

    /// Configure from OpenAI env (`OPENAI_API_KEY`); `None` if unset.
    pub fn from_openai_env() -> Option<Self> {
        let key = std::env::var("OPENAI_API_KEY").ok()?;
        let model = std::env::var("OPENAI_EMBEDDING_MODEL")
            .unwrap_or_else(|_| "text-embedding-3-small".to_string());
        Some(Self::new("https://api.openai.com/v1", model, Some(key)))
    }

    /// Configure against local Ollama (`http://127.0.0.1:11434/v1`), defaulting to `bge-m3`.
    pub fn for_ollama(model: impl Into<String>) -> Self {
        Self::new("http://127.0.0.1:11434/v1", model.into(), None)
    }
}

#[async_trait]
impl EmbeddingProvider for OpenAiCompatibleEmbeddingProvider {
    fn provider_name(&self) -> String {
        let host = self
            .base_url
            .replace("https://", "")
            .replace("http://", "");
        if host.contains("openai.com") {
            "openai".to_string()
        } else if host.contains("11434") {
            "ollama".to_string()
        } else if std::env::var("MAGPIE_BASE_URL").ok().is_some() {
            "magpie".to_string()
        } else {
            "openai_compatible".to_string()
        }
    }

    fn dimensions(&self) -> usize {
        self.dimensions.unwrap_or(0)
    }

    async fn embed_batch(&self, inputs: &[String]) -> RagResult<Vec<Vec<f32>>> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let url = format!("{}/embeddings", self.base_url);
        let mut out: Vec<Vec<f32>> = Vec::with_capacity(inputs.len());

        for batch in inputs.chunks(self.batch_size) {
            let body = serde_json::json!({
                "model": self.model,
                "input": batch,
            });
            let mut req = self.client.post(&url).json(&body);
            if let Some(key) = &self.api_key {
                req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {key}"));
            }
            let resp = req.send().await.map_err(|e| RagError::Embedding {
                provider: self.provider_name(),
                message: e.to_string(),
            })?;
            let status = resp.status();
            let text = resp.text().await.map_err(|e| RagError::Embedding {
                provider: self.provider_name(),
                message: e.to_string(),
            })?;
            if !status.is_success() {
                return Err(RagError::Embedding {
                    provider: self.provider_name(),
                    message: format!("HTTP {status}: {text}"),
                });
            }
            let parsed: serde_json::Value = serde_json::from_str(&text)
                .map_err(|e| RagError::MalformedEmbeddingResponse(e.to_string()))?;
            let rows = parsed
                .get("data")
                .and_then(|d| d.as_array())
                .ok_or_else(|| {
                    RagError::MalformedEmbeddingResponse("missing 'data' array".to_string())
                })?;

            for row in rows {
                let vec: Vec<f32> = row
                    .get("embedding")
                    .and_then(|e| serde_json::from_value(e.clone()).ok())
                    .ok_or_else(|| {
                        RagError::MalformedEmbeddingResponse(
                            "missing 'embedding' float array".to_string(),
                        )
                    })?;
                if let Some(expected) = self.dimensions
                    && vec.len() != expected
                {
                    return Err(RagError::DimensionMismatch {
                        expected,
                        actual: vec.len(),
                    });
                }
                out.push(l2_normalize(vec));
            }
        }

        if out.len() != inputs.len() {
            return Err(RagError::MalformedEmbeddingResponse(format!(
                "expected {} embeddings, got {}",
                inputs.len(),
                out.len()
            )));
        }
        Ok(out)
    }
}

/// Deterministic offline n-gram + token feature-hashed embedding. NOT a neural embedding; the
/// provider name is always `"local_hash"` so the UI and callers can distinguish it.
pub struct DeterministicHashEmbeddingProvider {
    dimensions: usize,
}

impl DeterministicHashEmbeddingProvider {
    pub fn new(dimensions: usize) -> Self {
        assert!(dimensions.is_power_of_two() && dimensions >= 2, "hash embedding dimensions must be a power of two >= 2");
        Self { dimensions }
    }
}

impl Default for DeterministicHashEmbeddingProvider {
    fn default() -> Self {
        Self::new(LOCAL_HASH_DIMENSIONS)
    }
}

#[async_trait]
impl EmbeddingProvider for DeterministicHashEmbeddingProvider {
    fn provider_name(&self) -> String {
        LOCAL_HASH_PROVIDER.to_string()
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    async fn embed_batch(&self, inputs: &[String]) -> RagResult<Vec<Vec<f32>>> {
        Ok(inputs.iter().map(|t| hash_embed(t, self.dimensions)).collect())
    }
}

/// Auto-selecting provider: Magpie → OpenAI → local Ollama (300ms probe) → `local_hash`.
/// When `offline_local_only` is active, cloud endpoints are skipped entirely.
pub struct AutoEmbeddingProvider {
    inner: Arc<dyn EmbeddingProvider>,
    offline_local_only: Arc<AtomicBool>,
    cloud_selected: Arc<AtomicBool>,
}

impl AutoEmbeddingProvider {
    /// Detect and select the best available provider, respecting `offline_local_only`.
    pub async fn detect(offline_local_only: bool) -> Self {
        let provider = select_provider(offline_local_only).await;
        let cloud = matches!(
            provider.provider_name().as_str(),
            "magpie" | "openai" | "openai_compatible"
        );
        Self {
            inner: provider,
            offline_local_only: Arc::new(AtomicBool::new(offline_local_only)),
            cloud_selected: Arc::new(AtomicBool::new(cloud)),
        }
    }

    /// Force a specific inner provider (useful for tests).
    pub fn with_provider(inner: Arc<dyn EmbeddingProvider>) -> Self {
        let cloud = matches!(
            inner.provider_name().as_str(),
            "magpie" | "openai" | "openai_compatible"
        );
        Self {
            inner,
            offline_local_only: Arc::new(AtomicBool::new(false)),
            cloud_selected: Arc::new(AtomicBool::new(cloud)),
        }
    }

    pub fn set_offline_local_only(&self, locked: bool) {
        self.offline_local_only.store(locked, Ordering::SeqCst);
    }

    pub fn offline_local_only(&self) -> bool {
        self.offline_local_only.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl EmbeddingProvider for AutoEmbeddingProvider {
    fn provider_name(&self) -> String {
        self.inner.provider_name()
    }

    fn dimensions(&self) -> usize {
        self.inner.dimensions()
    }

    async fn embed_batch(&self, inputs: &[String]) -> RagResult<Vec<Vec<f32>>> {
        if self.offline_local_only.load(Ordering::SeqCst) && self.cloud_selected.load(Ordering::SeqCst) {
            return Err(RagError::Embedding {
                provider: self.inner.provider_name(),
                message: "offline_local_only L2 lock blocks cloud embedding endpoints".to_string(),
            });
        }
        self.inner.embed_batch(inputs).await
    }
}

/// Probe local Ollama with a fast 300ms timeout; returns `true` when reachable.
pub async fn probe_ollama() -> bool {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_millis(300))
        .no_proxy()
        .build()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    matches!(
        client.get("http://127.0.0.1:11434/api/tags").send().await,
        Ok(resp) if resp.status().is_success()
    )
}

async fn select_provider(offline_local_only: bool) -> Arc<dyn EmbeddingProvider> {
    // Local Ollama first only when offline lock is active (no cloud ever).
    if offline_local_only {
        if probe_ollama().await {
            return Arc::new(OpenAiCompatibleEmbeddingProvider::for_ollama("bge-m3"));
        }
        return Arc::new(DeterministicHashEmbeddingProvider::default());
    }

    // Online: Magpie → OpenAI → Ollama → local_hash.
    if let Some(magpie) = OpenAiCompatibleEmbeddingProvider::from_magpie_env() {
        return Arc::new(magpie);
    }
    if let Some(openai) = OpenAiCompatibleEmbeddingProvider::from_openai_env() {
        return Arc::new(openai);
    }
    if probe_ollama().await {
        return Arc::new(OpenAiCompatibleEmbeddingProvider::for_ollama("bge-m3"));
    }
    Arc::new(DeterministicHashEmbeddingProvider::default())
}

/// L2-normalize a vector in place; returns a zeroed vector if the input norm is near-zero.
pub fn l2_normalize(mut vec: Vec<f32>) -> Vec<f32> {
    let norm_sq: f32 = vec.iter().map(|v| v * v).sum();
    if norm_sq > 1e-12 {
        let inv = 1.0 / norm_sq.sqrt();
        for v in &mut vec {
            *v *= inv;
        }
    } else {
        vec.fill(0.0);
    }
    vec
}

// ============================================================================
// Deterministic feature-hashed embedding (offline fallback)
// ============================================================================

fn hash_feature(tag: u8, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    h ^= u64::from(tag);
    h = h.wrapping_mul(0x0100_0000_01b3);
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

fn accumulate_signed(vec: &mut [f32], mask: usize, h: u64, weight: f32) {
    let idx = (h as usize) & mask;
    let sign = if (h >> 63) == 0 { 1.0_f32 } else { -1.0_f32 };
    vec[idx] += sign * weight;
}

/// Deterministic n-gram + token L2-normalized feature-hashed embedding of `dims` (power of two).
pub fn hash_embed(text: &str, dims: usize) -> Vec<f32> {
    debug_assert!(dims.is_power_of_two());
    let mask = dims - 1;
    let mut vec = vec![0.0_f32; dims];
    if text.trim().is_empty() {
        return vec;
    }
    let lower: String = text.chars().flat_map(char::to_lowercase).collect();

    let mut words: Vec<&str> = Vec::new();
    let mut subwords: Vec<&str> = Vec::new();
    for token in lower.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if token.is_empty() {
            continue;
        }
        words.push(token);
        if token.contains('_') {
            for part in token.split('_').filter(|p| !p.is_empty()) {
                subwords.push(part);
            }
        }
    }

    for word in &words {
        accumulate_signed(&mut vec, mask, hash_feature(1, word.as_bytes()), 2.0);
        let mut framed: Vec<char> = Vec::with_capacity(word.len() + 2);
        framed.push('^');
        framed.extend(word.chars());
        framed.push('$');
        let mut utf8_buf = [0u8; 16];
        for tri in framed.windows(3) {
            let mut len = 0usize;
            for &ch in tri {
                len += ch.encode_utf8(&mut utf8_buf[len..]).len();
            }
            accumulate_signed(&mut vec, mask, hash_feature(4, &utf8_buf[..len]), 1.0);
        }
    }
    for sub in &subwords {
        accumulate_signed(&mut vec, mask, hash_feature(2, sub.as_bytes()), 1.25);
    }
    for pair in words.windows(2) {
        let mut buf = Vec::with_capacity(pair[0].len() + 1 + pair[1].len());
        buf.extend_from_slice(pair[0].as_bytes());
        buf.push(0x1f);
        buf.extend_from_slice(pair[1].as_bytes());
        accumulate_signed(&mut vec, mask, hash_feature(3, &buf), 0.5);
    }

    let non_ascii_chars: Vec<char> = lower
        .chars()
        .filter(|c| !c.is_ascii() && !c.is_whitespace())
        .collect();
    let mut utf8_buf = [0u8; 16];
    for &ch in &non_ascii_chars {
        let encoded = ch.encode_utf8(&mut utf8_buf);
        accumulate_signed(&mut vec, mask, hash_feature(5, encoded.as_bytes()), 1.5);
    }
    for pair in non_ascii_chars.windows(2) {
        let mut len = 0usize;
        for &ch in pair {
            len += ch.encode_utf8(&mut utf8_buf[len..]).len();
        }
        accumulate_signed(&mut vec, mask, hash_feature(6, &utf8_buf[..len]), 1.5);
    }
    for tri in non_ascii_chars.windows(3) {
        let mut len = 0usize;
        for &ch in tri {
            len += ch.encode_utf8(&mut utf8_buf[len..]).len();
        }
        accumulate_signed(&mut vec, mask, hash_feature(7, &utf8_buf[..len]), 1.0);
    }

    l2_normalize(vec)
}

/// Dot product of two equal-length vectors (fast cosine when both are L2-normalized).
pub fn dot_product(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

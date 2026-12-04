//! Pluggable second-stage rerankers: a cross-encoder HTTP `/rerank` client (Jina / Cohere /
//! OpenAI / Magpie compatible) and a zero-dependency high-precision lexical proximity reranker
//! (exact phrase, heading match, token coverage, and proximity density).

use crate::error::{RagError, RagResult};
use async_trait::async_trait;
use std::sync::LazyLock;
use std::time::Duration;
use regex::Regex;

/// A second-stage reranker scoring candidate documents against a query (higher = more relevant).
#[async_trait]
pub trait RerankProvider: Send + Sync {
    fn provider_name(&self) -> String;
    async fn rerank(&self, query: &str, documents: &[String]) -> RagResult<Vec<f32>>;
}

/// Cross-encoder HTTP reranker speaking the `/rerank` protocol.
pub struct CrossEncoderHttpReranker {
    endpoint: String,
    api_key: Option<String>,
    model: Option<String>,
    client: reqwest::Client,
}

impl CrossEncoderHttpReranker {
    /// `base_url` already includes the `/v1` suffix where applicable (e.g. `https://api.jina.ai/v1`).
    pub fn new(base_url: impl Into<String>, api_key: Option<String>) -> Self {
        let base = base_url.into().trim_end_matches('/').to_string();
        Self {
            endpoint: format!("{base}/rerank"),
            api_key,
            model: None,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("failed to build rerank HTTP client"),
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }
}

#[async_trait]
impl RerankProvider for CrossEncoderHttpReranker {
    fn provider_name(&self) -> String {
        "cross_encoder_http".to_string()
    }

    async fn rerank(&self, query: &str, documents: &[String]) -> RagResult<Vec<f32>> {
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        let mut body = serde_json::json!({
            "query": query,
            "documents": documents,
        });
        if let Some(model) = &self.model {
            body["model"] = serde_json::Value::String(model.clone());
        }
        let mut req = self.client.post(&self.endpoint).json(&body);
        if let Some(key) = &self.api_key {
            req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {key}"));
        }
        let resp = req.send().await.map_err(|e| RagError::Rerank {
            reranker: self.provider_name(),
            message: e.to_string(),
        })?;
        let status = resp.status();
        let text = resp.text().await.map_err(|e| RagError::Rerank {
            reranker: self.provider_name(),
            message: e.to_string(),
        })?;
        if !status.is_success() {
            return Err(RagError::Rerank {
                reranker: self.provider_name(),
                message: format!("HTTP {status}: {text}"),
            });
        }
        let parsed: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| RagError::MalformedRerankResponse(e.to_string()))?;

        let mut scores = vec![0.0f32; documents.len()];
        // Jina / Cohere: `results[].relevance_score` (and `index`).
        if let Some(results) = parsed.get("results").and_then(|r| r.as_array()) {
            for item in results {
                if let (Some(idx), Some(score)) = (
                    item.get("index").and_then(|i| i.as_u64()),
                    item.get("relevance_score")
                        .and_then(|s| s.as_f64())
                        .or_else(|| item.get("score").and_then(|s| s.as_f64())),
                ) && (idx as usize) < scores.len()
                {
                    scores[idx as usize] = score as f32;
                }
            }
        } else if let Some(data) = parsed.get("data").and_then(|d| d.as_array()) {
            // OpenAI: `data[].score` with optional `index`.
            for (idx, item) in data.iter().enumerate() {
                let pos = item.get("index").and_then(|i| i.as_u64()).unwrap_or(idx as u64) as usize;
                if let Some(score) = item.get("score").and_then(|s| s.as_f64())
                    && pos < scores.len()
                {
                    scores[pos] = score as f32;
                }
            }
        } else {
            return Err(RagError::MalformedRerankResponse(
                "expected 'results' or 'data' array".to_string(),
            ));
        }
        Ok(scores)
    }
}

static HEADING_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*#{1,6}\s+\S").expect("valid heading regex"));

/// Zero-dependency lexical proximity reranker scoring exact phrase match, heading match,
/// token coverage, and proximity density. Genuinely improves precision offline.
#[derive(Debug, Clone, Copy, Default)]
pub struct LexicalProximityReranker;

impl LexicalProximityReranker {
    /// Synchronous scoring core (also used directly by `nexus-memory`-style integrations).
    pub fn score(&self, query: &str, documents: &[String]) -> Vec<f32> {
        documents
            .iter()
            .map(|doc| self.score_one(query, doc))
            .collect()
    }

    fn score_one(&self, query: &str, doc: &str) -> f32 {
        let q_lower = query.trim().to_ascii_lowercase();
        let d_lower = doc.to_ascii_lowercase();
        if q_lower.is_empty() {
            return 0.0;
        }
        let q_tokens: Vec<&str> = q_lower.split_whitespace().collect();
        let d_tokens: Vec<&str> = d_lower.split_whitespace().collect();

        let mut score = 0.0f32;

        // 1. Exact phrase match (strong signal).
        if q_tokens.len() >= 2 && d_lower.contains(&q_lower) {
            score += 2.0;
        }

        // 2. Heading match boost: query terms all appear in a Markdown heading line.
        let heading_hit = doc
            .lines()
            .any(|line| HEADING_LINE_RE.is_match(line) && q_tokens.iter().all(|t| line.to_ascii_lowercase().contains(t)));
        if heading_hit {
            score += 1.5;
        }

        // 3. Token coverage: fraction of query tokens present anywhere in the document.
        let mut positions: Vec<usize> = Vec::new();
        let mut covered = 0usize;
        for t in &q_tokens {
            if let Some(pos) = d_tokens.iter().position(|dt| dt == t) {
                covered += 1;
                positions.push(pos);
            }
        }
        let coverage = covered as f32 / q_tokens.len() as f32;
        score += coverage;

        // 4. Proximity density: normalized inverse span of first-occurrence positions.
        if !positions.is_empty() && positions.len() >= 2 {
            let min = *positions.iter().min().unwrap();
            let max = *positions.iter().max().unwrap();
            let span = (max - min).max(1) as f32;
            let density = 1.0 / (1.0 + span / d_tokens.len().max(1) as f32);
            score += density;
        }

        score
    }
}

#[async_trait]
impl RerankProvider for LexicalProximityReranker {
    fn provider_name(&self) -> String {
        "lexical_proximity".to_string()
    }

    async fn rerank(&self, query: &str, documents: &[String]) -> RagResult<Vec<f32>> {
        Ok(self.score(query, documents))
    }
}

//! Hybrid neural RAG engine: BM25 (FTS5) + dense cosine Reciprocal Rank Fusion (`k = 60`),
//! optional second-stage cross-encoder / lexical-proximity reranking, and a canonical
//! `Vec<nexus_types::RagHitSummary>` / `RagIndexStats` output surface.

use crate::chunker::{self, ChunkConfig, SourceKind};
use crate::embeddings::EmbeddingProvider;
use crate::error::{RagError, RagResult};
use crate::rerank::RerankProvider;
use crate::store::{StoredChunk, VectorStore};
use nexus_types::{RagHitSummary, RagIndexStats};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

/// Standard Reciprocal Rank Fusion smoothing constant.
pub const RRF_K: f64 = 60.0;

const SNIPPET_CHARS: usize = 240;

/// The hybrid neural RAG engine. `store` is sync (SQLite), the embedder/reranker are async.
pub struct RagEngine {
    store: VectorStore,
    embedder: Arc<dyn EmbeddingProvider>,
    reranker: Option<Arc<dyn RerankProvider>>,
    last_indexed_at_ms: AtomicI64,
}

impl RagEngine {
    pub fn new(store: VectorStore, embedder: Arc<dyn EmbeddingProvider>) -> Self {
        Self {
            store,
            embedder,
            reranker: None,
            last_indexed_at_ms: AtomicI64::new(0),
        }
    }

    pub fn with_reranker(mut self, reranker: Arc<dyn RerankProvider>) -> Self {
        self.reranker = Some(reranker);
        self
    }

    pub fn embedder(&self) -> &Arc<dyn EmbeddingProvider> {
        &self.embedder
    }

    pub fn store(&self) -> &VectorStore {
        &self.store
    }

    /// Index a file from disk, chunking by its detected source kind.
    pub async fn index_path(&self, path: &Path) -> RagResult<RagIndexStats> {
        let (kind, text) = chunker::read_document(path)?;
        let source_path = path.to_string_lossy().into_owned();
        self.index_text(&source_path, &text, kind).await
    }

    /// Index a text document under a synthetic `source_path`.
    pub async fn index_text(
        &self,
        source_path: &str,
        text: &str,
        kind: SourceKind,
    ) -> RagResult<RagIndexStats> {
        if self.store.is_unchanged(source_path, text) {
            return Ok(self.stats());
        }
        let cfg = ChunkConfig::default();
        let chunks = chunker::chunk_text(text, kind, &cfg);
        if chunks.is_empty() {
            return Ok(self.stats());
        }
        let inputs: Vec<String> = chunks.iter().map(|c| c.text.clone()).collect();
        let embeddings = self.embedder.embed_batch(&inputs).await?;
        let dims = self.embedder.dimensions();
        let provider = self.embedder.provider_name();
        self.store.index_document(
            source_path,
            text,
            &chunks,
            &embeddings,
            &provider,
            dims,
        )?;
        self.last_indexed_at_ms.store(now_ms(), Ordering::SeqCst);
        Ok(self.stats())
    }

    /// Hybrid BM25 + dense RRF query, optionally reranked.
    pub async fn query(&self, query: &str, top_k: usize) -> RagResult<Vec<RagHitSummary>> {
        let trimmed = query.trim();
        if trimmed.is_empty() || top_k == 0 {
            return Ok(Vec::new());
        }
        let dims = self.embedder.dimensions();
        let query_vec = self.embedder.embed_batch(&[trimmed.to_string()]).await?;
        let qv = query_vec.into_iter().next().unwrap_or_default();
        let breadth = (top_k * 4).clamp(16, 128);

        let lexical = self.store.search_lexical(trimmed, breadth)?;
        let dense = self.store.search_dense(&qv, dims, breadth)?;

        let mut chunk_map: HashMap<String, StoredChunk> = HashMap::new();
        let mut bm25_rank: HashMap<String, usize> = HashMap::new();
        let mut vec_rank: HashMap<String, usize> = HashMap::new();

        for (i, (c, _)) in lexical.iter().enumerate() {
            chunk_map.entry(c.chunk_id.clone()).or_insert_with(|| c.clone());
            bm25_rank.entry(c.chunk_id.clone()).or_insert(i + 1);
        }
        for (i, (c, _)) in dense.iter().enumerate() {
            chunk_map.entry(c.chunk_id.clone()).or_insert_with(|| c.clone());
            vec_rank.entry(c.chunk_id.clone()).or_insert(i + 1);
        }

        let mut scored: Vec<(String, f64)> = chunk_map
            .keys()
            .map(|id| {
                let mut s = 0.0;
                if let Some(r) = bm25_rank.get(id) {
                    s += 1.0 / (RRF_K + *r as f64);
                }
                if let Some(r) = vec_rank.get(id) {
                    s += 1.0 / (RRF_K + *r as f64);
                }
                (id.clone(), s)
            })
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        // Second-stage rerank over the top fused candidates.
        let rerank_scores: Option<HashMap<String, f32>> = if let Some(reranker) = &self.reranker {
            let candidate_ids: Vec<String> = scored
                .iter()
                .take(breadth)
                .map(|(id, _)| id.clone())
                .collect();
            let docs: Vec<String> = candidate_ids
                .iter()
                .map(|id| {
                    chunk_map
                        .get(id)
                        .map(|c| c.text.clone())
                        .unwrap_or_default()
                })
                .collect();
            let scores = reranker.rerank(trimmed, &docs).await?;
            let mut m = HashMap::new();
            for (id, s) in candidate_ids.into_iter().zip(scores) {
                m.insert(id, s);
            }
            Some(m)
        } else {
            None
        };

        // Reorder final candidates by second-stage rerank score (desc) when available, falling
        // back to the RRF fusion score for ties and for any un-reranked tail chunks.
        if let Some(rr_map) = &rerank_scores {
            scored.sort_by(|a, b| {
                let ra = rr_map.get(&a.0).copied().unwrap_or(a.1 as f32);
                let rb = rr_map.get(&b.0).copied().unwrap_or(b.1 as f32);
                rb.partial_cmp(&ra)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
            });
        }

        let mut out = Vec::with_capacity(top_k.min(scored.len()));
        for (id, rrf) in scored {
            if out.len() >= top_k {
                break;
            }
            let Some(chunk) = chunk_map.get(&id) else {
                continue;
            };
            let bm = bm25_rank.get(&id).copied();
            let v = vec_rank.get(&id).copied();
            let rr = rerank_scores.as_ref().and_then(|m| m.get(&id).copied());
            let score = rr.unwrap_or(rrf as f32);
            out.push(RagHitSummary {
                chunk_id: id.clone(),
                source_path: chunk.source_path.clone(),
                heading: chunk.heading.clone(),
                snippet: snippet(&chunk.text),
                score,
                bm25_rank: bm,
                vector_rank: v,
                rerank_score: rr,
            });
        }
        Ok(out)
    }

    pub fn stats(&self) -> RagIndexStats {
        let (docs, chunks) = self.store.stats().unwrap_or((0, 0));
        RagIndexStats {
            total_documents: docs,
            total_chunks: chunks,
            embedding_provider: self.embedder.provider_name(),
            embedding_dimensions: self.embedder.dimensions(),
            last_indexed_at_ms: self.last_indexed_at_ms.load(Ordering::SeqCst),
        }
    }

    /// In-process MCP hook: dispatch `rag_index` / `rag_query` / `rag_stats` so `nexusd` can wrap
    /// this engine behind an MCP backend trait with a single adapter method.
    pub async fn mcp_call(
        &self,
        tool_name: &str,
        args: serde_json::Value,
    ) -> RagResult<serde_json::Value> {
        match tool_name {
            "rag_index" => {
                let path = args.get("path").and_then(|v| v.as_str());
                let source_path = args.get("source_path").and_then(|v| v.as_str());
                let text = args.get("text").and_then(|v| v.as_str());
                let kind = args
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .map(parse_kind)
                    .unwrap_or(SourceKind::PlainText);

                let stats = if let Some(p) = path {
                    self.index_path(Path::new(p)).await?
                } else if let (Some(sp), Some(t)) = (source_path, text) {
                    self.index_text(sp, t, kind).await?
                } else {
                    return Err(RagError::Embedding {
                        provider: self.embedder.provider_name(),
                        message: "rag_index requires 'path' or ('source_path' + 'text')".to_string(),
                    });
                };
                Ok(serde_json::to_value(stats)?)
            }
            "rag_query" => {
                let query = args
                    .get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let top_k = args
                    .get("top_k")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(5) as usize;
                let hits = self.query(query, top_k).await?;
                Ok(serde_json::to_value(hits)?)
            }
            "rag_stats" => Ok(serde_json::to_value(self.stats())?),
            other => Err(RagError::Embedding {
                provider: self.embedder.provider_name(),
                message: format!("unknown rag tool '{other}'"),
            }),
        }
    }
}

fn parse_kind(s: &str) -> SourceKind {
    match s.to_ascii_lowercase().as_str() {
        "markdown" | "md" => SourceKind::Markdown,
        "rust" | "rs" => SourceKind::Rust,
        "typescript" | "ts" | "javascript" | "js" => SourceKind::TypeScript,
        "python" | "py" => SourceKind::Python,
        "go" => SourceKind::Go,
        "pdf" => SourceKind::Pdf,
        _ => SourceKind::PlainText,
    }
}

fn snippet(text: &str) -> String {
    let cleaned = text.replace('\n', " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= SNIPPET_CHARS {
        cleaned
    } else {
        let cut = cleaned
            .char_indices()
            .nth(SNIPPET_CHARS)
            .map(|(i, _)| i)
            .unwrap_or(cleaned.len());
        format!("{}…", &cleaned[..cut])
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

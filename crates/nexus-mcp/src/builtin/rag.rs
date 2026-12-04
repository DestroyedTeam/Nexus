//! `nexus-rag`: first-party hybrid RAG MCP server (`rag_index` / `rag_query` / `rag_stats`).
//!
//! `nexus-mcp` intentionally does NOT depend on `nexus-rag` (avoiding a heavy-dependency cycle):
//! this module defines a `RagMcpBackend` seam plus a deterministic in-memory reference backend.
//! `nexusd` wires the real `nexus-rag::RagEngine` behind the same trait at M2.

use crate::error::McpError;
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::{RagHitSummary, RagIndexStats};
use parking_lot::RwLock;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// Pluggable RAG backend (real `nexus-rag` engine in `nexusd`, in-memory reference for tests).
#[async_trait]
pub trait RagMcpBackend: Send + Sync {
    async fn index(&self, path: &str) -> Result<RagIndexStats, McpError>;
    async fn query(&self, query: &str, limit: usize) -> Result<Vec<RagHitSummary>, McpError>;
    fn stats(&self) -> RagIndexStats;
}

#[derive(Debug, Clone)]
struct IndexedChunk {
    chunk_id: String,
    source_path: String,
    heading: Option<String>,
    text: String,
    tokens: Vec<String>,
}

#[derive(Default)]
struct IndexState {
    documents: Vec<String>,
    chunks: Vec<IndexedChunk>,
    last_indexed_at_ms: i64,
}

/// Deterministic in-memory reference RAG backend: naive heading-aware chunking + lexical
/// token-overlap scoring (no neural embedding), sufficient for offline tests and as a
/// standalone default until `nexusd` injects the real engine.
pub struct InMemoryRagBackend {
    state: RwLock<IndexState>,
}

impl Default for InMemoryRagBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryRagBackend {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(IndexState::default()),
        }
    }
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

fn chunk_document(source_path: &str, text: &str) -> Vec<IndexedChunk> {
    let mut chunks = Vec::new();
    let mut heading: Option<String> = None;
    let mut cur = String::new();

    fn flush(
        source_path: &str,
        heading: Option<String>,
        cur: &mut String,
        chunks: &mut Vec<IndexedChunk>,
    ) {
        let body = cur.trim().to_string();
        if !body.is_empty() {
            let tokens = tokenize(&body);
            chunks.push(IndexedChunk {
                chunk_id: format!("chk_{}", ulid::Ulid::new()),
                source_path: source_path.to_string(),
                heading,
                text: body,
                tokens,
            });
        }
        cur.clear();
    }

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(stripped) = trimmed.strip_prefix('#') {
            let title = stripped.trim_start_matches('#').trim().to_string();
            if !title.is_empty() {
                flush(source_path, heading.clone(), &mut cur, &mut chunks);
                heading = Some(title);
            }
            continue;
        }
        cur.push_str(line);
        cur.push('\n');
    }
    flush(source_path, heading, &mut cur, &mut chunks);
    chunks
}

impl InMemoryRagBackend {
    async fn do_index(&self, path: &str) -> Result<RagIndexStats, McpError> {
        let bytes = tokio::fs::read(path).await.map_err(McpError::Io)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let chunks = chunk_document(path, &text);
        let now = crate::error::now_epoch_ms();
        let mut state = self.state.write();
        // Replace any prior version of this source path.
        state.chunks.retain(|c| c.source_path != path);
        state.chunks.extend(chunks);
        if !state.documents.iter().any(|d| d == path) {
            state.documents.push(path.to_string());
        }
        state.last_indexed_at_ms = now;
        Ok(RagIndexStats {
            total_documents: state.documents.len(),
            total_chunks: state.chunks.len(),
            embedding_provider: "local_lexical".to_string(),
            embedding_dimensions: 0,
            last_indexed_at_ms: now,
        })
    }
}

#[async_trait]
impl RagMcpBackend for InMemoryRagBackend {
    async fn index(&self, path: &str) -> Result<RagIndexStats, McpError> {
        self.do_index(path).await
    }

    async fn query(&self, query: &str, limit: usize) -> Result<Vec<RagHitSummary>, McpError> {
        let q_tokens: BTreeMap<String, usize> = {
            let mut m = BTreeMap::new();
            for t in tokenize(query) {
                *m.entry(t).or_insert(0) += 1;
            }
            m
        };
        if q_tokens.is_empty() {
            return Ok(Vec::new());
        }
        let state = self.state.read();
        let mut scored: Vec<(usize, f32, RagHitSummary)> = state
            .chunks
            .iter()
            .enumerate()
            .map(|(idx, c)| {
                let mut score = 0.0f32;
                for t in &c.tokens {
                    if q_tokens.contains_key(t) {
                        score += 1.0;
                    }
                }
                let snippet = snippet(&c.text, 240);
                (idx, score, RagHitSummary {
                    chunk_id: c.chunk_id.clone(),
                    source_path: c.source_path.clone(),
                    heading: c.heading.clone(),
                    snippet,
                    score,
                    bm25_rank: None,
                    vector_rank: None,
                    rerank_score: None,
                })
            })
            .collect();

        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
        scored.truncate(limit.max(1));
        // Assign ranks to the positive hits.
        let mut rank = 0usize;
        let mut out: Vec<RagHitSummary> = scored
            .into_iter()
            .filter(|(_, s, _)| *s > 0.0)
            .map(|(_, s, mut hit)| {
                rank += 1;
                hit.bm25_rank = Some(rank);
                hit.score = s;
                hit
            })
            .collect();
        out.truncate(limit.max(1));
        Ok(out)
    }

    fn stats(&self) -> RagIndexStats {
        let state = self.state.read();
        RagIndexStats {
            total_documents: state.documents.len(),
            total_chunks: state.chunks.len(),
            embedding_provider: "local_lexical".to_string(),
            embedding_dimensions: 0,
            last_indexed_at_ms: state.last_indexed_at_ms,
        }
    }
}

fn snippet(text: &str, max_chars: usize) -> String {
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= max_chars {
        return compact;
    }
    let cut = compact
        .char_indices()
        .nth(max_chars)
        .map(|(i, _)| i)
        .unwrap_or(compact.len());
    format!("{}…", &compact[..cut])
}

pub struct NexusRagServer {
    backend: Arc<dyn RagMcpBackend>,
}

impl Default for NexusRagServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemoryRagBackend::new()))
    }
}

impl NexusRagServer {
    pub fn new(backend: Arc<dyn RagMcpBackend>) -> Self {
        Self { backend }
    }
}

#[async_trait]
impl InProcessMcpServer for NexusRagServer {
    fn server_id(&self) -> &str {
        "nexus-rag"
    }

    fn domain_summary(&self) -> &str {
        "Hybrid BM25 + dense-vector RAG indexing and query over the workspace knowledge base."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-rag",
                "rag_index",
                "Index a workspace document into the hybrid RAG knowledge base (incremental, content-hash skip).",
                json!({
                    "type": "object",
                    "required": ["path"],
                    "properties": { "path": { "type": "string" } }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-rag",
                "rag_query",
                "Query the hybrid RAG knowledge base (BM25 + dense RRF fusion, optional rerank).",
                json!({
                    "type": "object",
                    "required": ["query"],
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10 }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-rag",
                "rag_stats",
                "Return knowledge-base index statistics (documents, chunks, embedding provider).",
                json!({ "type": "object", "properties": {} }),
                true,
            ),
        ]
    }

    async fn call_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        args: Value,
    ) -> Result<Value, McpError> {
        match tool_name {
            "rag_index" => {
                #[derive(Deserialize)]
                struct Args {
                    path: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let resolved = resolve_workspace_path(ctx, &p.path);
                let stats = self.backend.index(&resolved).await?;
                Ok(serde_json::to_value(stats)?)
            }
            "rag_query" => {
                #[derive(Deserialize)]
                struct Args {
                    query: String,
                    #[serde(default = "default_limit")]
                    limit: usize,
                }
                fn default_limit() -> usize {
                    10
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let limit = p.limit.clamp(1, 50);
                let hits = self.backend.query(&p.query, limit).await?;
                Ok(json!({ "hits": hits, "stats": self.backend.stats() }))
            }
            "rag_stats" => Ok(serde_json::to_value(self.backend.stats())?),
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}

fn resolve_workspace_path(ctx: &McpCallContext, path: &str) -> String {
    let p = Path::new(path);
    if p.is_absolute() {
        return path.to_string();
    }
    match &ctx.workspace_root {
        Some(root) => root.join(path).to_string_lossy().into_owned(),
        None => path.to_string(),
    }
}

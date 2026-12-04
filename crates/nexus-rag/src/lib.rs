//! `nexus-rag`: production hybrid neural RAG engine — structure-aware chunking, pluggable
//! Magpie / OpenAI / Ollama / offline-hash embeddings, persistent SQLite vector + FTS5 storage,
//! BM25 + dense Reciprocal Rank Fusion, and pluggable cross-encoder / lexical-proximity reranking.
//!
//! Exposes a library API for `nexusd` integration plus an in-process MCP tool hook
//! (`RagEngine::mcp_call`) that dispatches `rag_index` / `rag_query` / `rag_stats`.

pub mod chunker;
pub mod embeddings;
pub mod engine;
pub mod error;
pub mod rerank;
pub mod store;

pub use chunker::{
    Chunk, ChunkConfig, SourceKind, chunk_code, chunk_markdown, chunk_plain_text, chunk_text,
    content_hash, extract_pdf_text, read_document,
};
pub use embeddings::{
    AutoEmbeddingProvider, DeterministicHashEmbeddingProvider, EmbeddingProvider,
    LOCAL_HASH_DIMENSIONS, LOCAL_HASH_PROVIDER, OpenAiCompatibleEmbeddingProvider, dot_product,
    hash_embed, l2_normalize, probe_ollama,
};
pub use engine::{RRF_K, RagEngine};
pub use error::{RagError, RagResult};
pub use rerank::{
    CrossEncoderHttpReranker, LexicalProximityReranker, RerankProvider,
};
pub use store::{StoredChunk, VectorStore};

pub const CRATE_NAME: &str = "nexus-rag";

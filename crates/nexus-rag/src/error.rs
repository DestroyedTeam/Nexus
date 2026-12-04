//! Unified `nexus-rag` error type.

use thiserror::Error;

/// Errors surfaced by the hybrid neural RAG engine (`nexus-rag`).
#[derive(Debug, Error)]
pub enum RagError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("embedding provider '{provider}' failed: {message}")]
    Embedding { provider: String, message: String },

    #[error("reranker '{reranker}' failed: {message}")]
    Rerank { reranker: String, message: String },

    #[error("embedding provider returned malformed response: {0}")]
    MalformedEmbeddingResponse(String),

    #[error("reranker returned malformed response: {0}")]
    MalformedRerankResponse(String),

    #[error("no embedding provider available")]
    NoEmbeddingProvider,

    #[error("embedding dimension mismatch: expected {expected}, got {actual}")]
    DimensionMismatch { expected: usize, actual: usize },

    #[error("SQLite store error: {0}")]
    Store(#[from] rusqlite::Error),

    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("unknown source kind '{0}'")]
    UnknownSourceKind(String),

    #[error("unsupported document: {0}")]
    UnsupportedDocument(String),
}

pub type RagResult<T> = Result<T, RagError>;

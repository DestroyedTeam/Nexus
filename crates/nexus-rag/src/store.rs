//! Persistent SQLite vector + FTS5 store: packed little-endian `f32` embedding BLOBs, a
//! `rag_chunks_fts` FTS5 virtual table for BM25 ranking, and an exact (SIMD-friendly) dot-product
//! cosine scan over normalized vectors.

use crate::chunker::{Chunk, content_hash};
use crate::embeddings::dot_product;
use crate::error::{RagError, RagResult};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::Mutex;

/// A stored chunk joined with its owning document's `source_path`.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredChunk {
    pub chunk_id: String,
    pub source_path: String,
    pub heading: Option<String>,
    pub text: String,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS rag_documents (
    doc_id TEXT PRIMARY KEY,
    source_path TEXT UNIQUE NOT NULL,
    content_hash TEXT NOT NULL,
    indexed_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS rag_chunks (
    chunk_id TEXT UNIQUE NOT NULL,
    doc_id TEXT NOT NULL,
    heading TEXT,
    text TEXT NOT NULL,
    start_line INTEGER,
    end_line INTEGER,
    seq INTEGER NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS rag_chunks_fts USING fts5(
    text,
    content='rag_chunks',
    content_rowid='rowid'
);
CREATE TABLE IF NOT EXISTS rag_embeddings (
    chunk_id TEXT PRIMARY KEY,
    dims INTEGER NOT NULL,
    provider TEXT NOT NULL,
    vec BLOB NOT NULL
);
"#;

pub struct VectorStore {
    conn: Mutex<Connection>,
}

impl VectorStore {
    /// Open (or create) an on-disk store.
    pub fn open(path: &Path) -> RagResult<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Open an in-memory store (tests / ephemeral sessions).
    pub fn open_in_memory() -> RagResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Incremental skip check: returns `true` when the document is already indexed with an
    /// identical content hash (so callers skip chunking/embedding entirely).
    pub fn is_unchanged(&self, source_path: &str, content: &str) -> bool {
        let hash = content_hash(content);
        let conn = self.conn.lock().expect("vector store mutex poisoned");
        conn.query_row(
            "SELECT content_hash FROM rag_documents WHERE source_path = ?1",
            params![source_path],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .map(|existing| existing == hash)
        .unwrap_or(false)
    }

    /// Atomically index a document: replace any prior version of `source_path` with fresh chunks
    /// and their embeddings. Returns the number of chunks written (0 when skipped as unchanged).
    pub fn index_document(
        &self,
        source_path: &str,
        content: &str,
        chunks: &[Chunk],
        embeddings: &[Vec<f32>],
        provider: &str,
        dims: usize,
    ) -> RagResult<usize> {
        if chunks.len() != embeddings.len() {
            return Err(RagError::DimensionMismatch {
                expected: chunks.len(),
                actual: embeddings.len(),
            });
        }
        let conn = self.conn.lock().expect("vector store mutex poisoned");
        let tx = conn.unchecked_transaction()?;

        let hash = content_hash(content);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let existing: Option<String> = tx
            .query_row(
                "SELECT doc_id FROM rag_documents WHERE source_path = ?1",
                params![source_path],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(doc_id) = existing {
            let existing_hash: String = tx.query_row(
                "SELECT content_hash FROM rag_documents WHERE doc_id = ?1",
                params![doc_id],
                |row| row.get(0),
            )?;
            if existing_hash == hash {
                drop(tx);
                return Ok(0); // unchanged, skip
            }
            // Remove stale chunks/embeddings/fts rows for the old version.
            let stale_ids: Vec<String> = tx
                .prepare("SELECT chunk_id FROM rag_chunks WHERE doc_id = ?1")?
                .query_map(params![doc_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for id in &stale_ids {
                tx.execute("DELETE FROM rag_embeddings WHERE chunk_id = ?1", params![id])?;
                tx.execute(
                    "DELETE FROM rag_chunks_fts WHERE rowid = (SELECT rowid FROM rag_chunks WHERE chunk_id = ?1)",
                    params![id],
                )?;
            }
            tx.execute("DELETE FROM rag_chunks WHERE doc_id = ?1", params![doc_id])?;
            tx.execute("DELETE FROM rag_documents WHERE doc_id = ?1", params![doc_id])?;
        }

        let doc_id = format!("doc_{}", ulid::Ulid::new());
        tx.execute(
            "INSERT INTO rag_documents (doc_id, source_path, content_hash, indexed_at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![doc_id, source_path, hash, now_ms],
        )?;

        for (seq, chunk) in chunks.iter().enumerate() {
            tx.execute(
                "INSERT INTO rag_chunks (chunk_id, doc_id, heading, text, start_line, end_line, seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    chunk.id,
                    doc_id,
                    chunk.heading,
                    chunk.text,
                    chunk.start_line,
                    chunk.end_line,
                    seq as i64,
                ],
            )?;
            let rowid = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO rag_chunks_fts (rowid, text) VALUES (?1, ?2)",
                params![rowid, chunk.text],
            )?;
            tx.execute(
                "INSERT INTO rag_embeddings (chunk_id, dims, provider, vec) VALUES (?1, ?2, ?3, ?4)",
                params![chunk.id, dims as i64, provider, pack(&embeddings[seq])],
            )?;
        }

        let count = chunks.len();
        tx.commit()?;
        Ok(count)
    }

    /// FTS5 BM25 lexical search; returns chunks ranked best-first with negated BM25 (higher=better).
    pub fn search_lexical(&self, query: &str, limit: usize) -> RagResult<Vec<(StoredChunk, f32)>> {
        let conn = self.conn.lock().expect("vector store mutex poisoned");
        let fts = fts_query(query);
        if fts.is_empty() {
            return Ok(Vec::new());
        }
        let sql = r#"
            SELECT c.chunk_id, d.source_path, c.heading, c.text, c.start_line, c.end_line, bm25(rag_chunks_fts)
            FROM rag_chunks_fts
            JOIN rag_chunks c ON c.rowid = rag_chunks_fts.rowid
            JOIN rag_documents d ON d.doc_id = c.doc_id
            WHERE rag_chunks_fts MATCH ?1
            ORDER BY bm25(rag_chunks_fts)
            LIMIT ?2
        "#;
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(params![fts, limit as i64], |row| {
                Ok((
                    StoredChunk {
                        chunk_id: row.get(0)?,
                        source_path: row.get(1)?,
                        heading: row.get(2)?,
                        text: row.get(3)?,
                        start_line: row.get(4)?,
                        end_line: row.get(5)?,
                    },
                    -row.get::<_, f64>(6)? as f32,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Exact dense cosine scan: load all embeddings of `dims`, dot-product against `query_vec`,
    /// return best-first `(chunk, cosine_similarity)`.
    pub fn search_dense(
        &self,
        query_vec: &[f32],
        dims: usize,
        limit: usize,
    ) -> RagResult<Vec<(StoredChunk, f32)>> {
        let conn = self.conn.lock().expect("vector store mutex poisoned");
        let sql = r#"
            SELECT c.chunk_id, d.source_path, c.heading, c.text, c.start_line, c.end_line, e.vec
            FROM rag_embeddings e
            JOIN rag_chunks c ON c.chunk_id = e.chunk_id
            JOIN rag_documents d ON d.doc_id = c.doc_id
            WHERE e.dims = ?1
        "#;
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(params![dims as i64], |row| {
                let vec_bytes: Vec<u8> = row.get(6)?;
                Ok((
                    StoredChunk {
                        chunk_id: row.get(0)?,
                        source_path: row.get(1)?,
                        heading: row.get(2)?,
                        text: row.get(3)?,
                        start_line: row.get(4)?,
                        end_line: row.get(5)?,
                    },
                    unpack(&vec_bytes),
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut scored: Vec<(StoredChunk, f32)> = rows
            .into_iter()
            .map(|(chunk, vec)| {
                let sim = if vec.len() == query_vec.len() {
                    dot_product(&vec, query_vec)
                } else {
                    0.0
                };
                (chunk, sim)
            })
            .collect();
        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        scored.truncate(limit);
        Ok(scored)
    }

    pub fn get_chunk(&self, chunk_id: &str) -> RagResult<Option<StoredChunk>> {
        let conn = self.conn.lock().expect("vector store mutex poisoned");
        let row = conn
            .query_row(
                r#"
                SELECT c.chunk_id, d.source_path, c.heading, c.text, c.start_line, c.end_line
                FROM rag_chunks c JOIN rag_documents d ON d.doc_id = c.doc_id
                WHERE c.chunk_id = ?1
                "#,
                params![chunk_id],
                |row| {
                    Ok(StoredChunk {
                        chunk_id: row.get(0)?,
                        source_path: row.get(1)?,
                        heading: row.get(2)?,
                        text: row.get(3)?,
                        start_line: row.get(4)?,
                        end_line: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn stats(&self) -> RagResult<(usize, usize)> {
        let conn = self.conn.lock().expect("vector store mutex poisoned");
        let docs: i64 = conn.query_row("SELECT COUNT(*) FROM rag_documents", [], |r| r.get(0))?;
        let chunks: i64 = conn.query_row("SELECT COUNT(*) FROM rag_chunks", [], |r| r.get(0))?;
        Ok((docs as usize, chunks as usize))
    }
}

fn pack(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn unpack(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// Build a safe FTS5 MATCH query by quoting each whitespace-separated token and OR-ing them.
fn fts_query(query: &str) -> String {
    let tokens: Vec<&str> = query
        .split_whitespace()
        .map(|t| t.trim_matches('"').trim_matches('*'))
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return String::new();
    }
    tokens
        .iter()
        .map(|t| format!("\"{t}\""))
        .collect::<Vec<_>>()
        .join(" OR ")
}

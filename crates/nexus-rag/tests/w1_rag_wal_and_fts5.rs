//! W1 RAG Store Tests: WAL mode, `busy_timeout`, legal external-content FTS5 re-indexing,
//! and lock-free on-disk dense search.

use nexus_rag::chunker::Chunk;
use nexus_rag::store::VectorStore;
use rusqlite::Connection;
use tempfile::TempDir;

#[test]
fn w1_rag_wal_mode_and_legal_fts5_reindex_integrity() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("rag.sqlite");
    let store = VectorStore::open(&db_path).unwrap();

    // Verify WAL mode is active on disk.
    let check_conn = Connection::open(&db_path).unwrap();
    let mode: String = check_conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_ascii_lowercase(), "wal");

    let chunk_v1 = Chunk {
        id: "c_v1".into(),
        heading: Some("Intro".into()),
        text: "alpha beta gamma original content".into(),
        start_line: Some(1),
        end_line: Some(2),
    };
    let written = store
        .index_document("doc.md", "v1 content", &[chunk_v1], &[vec![1.0, 0.0]], "test", 2)
        .unwrap();
    assert_eq!(written, 1);

    // Re-index the same source_path with new content -> exercises legal FTS5 external-content delete!
    let chunk_v2 = Chunk {
        id: "c_v2".into(),
        heading: Some("Updated".into()),
        text: "delta epsilon zeta replaced content".into(),
        start_line: Some(1),
        end_line: Some(3),
    };
    let written2 = store
        .index_document("doc.md", "v2 content", &[chunk_v2], &[vec![0.0, 1.0]], "test", 2)
        .unwrap();
    assert_eq!(written2, 1);

    // Old lexical tokens must be gone; new tokens must match!
    assert!(store.search_lexical("alpha", 5).unwrap().is_empty());
    let hits = store.search_lexical("delta", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0.chunk_id, "c_v2");

    // Dense search must find the updated vector cleanly.
    let dense = store.search_dense(&[0.0, 1.0], 2, 5).unwrap();
    assert_eq!(dense.len(), 1);
    assert_eq!(dense[0].0.chunk_id, "c_v2");

    // SQLite FTS5 internal integrity check MUST pass with zero index corruption!
    check_conn
        .execute(
            "INSERT INTO rag_chunks_fts(rag_chunks_fts) VALUES('integrity-check')",
            [],
        )
        .expect("FTS5 integrity-check must pass after re-indexing");
}

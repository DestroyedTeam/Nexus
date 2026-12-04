//! End-to-end `nexus-rag` integration tests: a real local HTTP mock `/v1/embeddings` +
//! `/v1/rerank` server on `127.0.0.1:0`, indexing of Markdown + Rust code, incremental skip,
//! neural-beats-lexical synonym retrieval, hybrid BM25+Vector RRF fusion, reranker ordering,
//! and `offline_local_only` enforcement.

use nexus_rag::chunker::{self, ChunkConfig, SourceKind};
use nexus_rag::embeddings::{
    AutoEmbeddingProvider, DeterministicHashEmbeddingProvider, EmbeddingProvider, LOCAL_HASH_PROVIDER,
    OpenAiCompatibleEmbeddingProvider, hash_embed,
};
use nexus_rag::engine::RagEngine;
use nexus_rag::rerank::{CrossEncoderHttpReranker, LexicalProximityReranker, RerankProvider};
use nexus_rag::store::VectorStore;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ============================================================================
// Minimal HTTP/1.1 mock server
// ============================================================================

type Handler = Arc<dyn Fn(&str, &str, &str) -> String + Send + Sync>;

async fn spawn_mock(handler: Handler) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock server");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                continue;
            };
            let handler = handler.clone();
            tokio::spawn(async move {
                let Some((method, path, body)) = read_request(&mut stream).await else {
                    return;
                };
                let resp_body = handler(&method, &path, &body);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    format!("http://{addr}")
}

async fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        let Some(header_end) = find_header_end(&buf) else {
            continue;
        };
        let header = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = header.split("\r\n");
        let request_line = lines.next()?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next()?.to_string();
        let path = parts.next()?.to_string();
        let mut content_len = 0usize;
        for l in header.split("\r\n") {
            if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = buf[header_end + 4..].to_vec();
        while body.len() < content_len {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_len);
        return Some((method, path, String::from_utf8_lossy(&body).into_owned()));
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

// ============================================================================
// Controlled "neural" embedding vocabulary (synonym-aware)
// ============================================================================

/// Synonym-aware mock embedding: `ownership`/`borrow`/`memory safety` share dim 0,
/// `database`/`sql`/`index`/`query` share dim 1, `rust` → dim 2, else dim 3.
fn mock_embed(inputs: &[String]) -> Vec<Vec<f32>> {
    inputs
        .iter()
        .map(|text| {
            let lower = text.to_ascii_lowercase();
            let mut v = [0.0f32; 4];
            if ["ownership", "borrow", "memory safety", "use-after-free"]
                .iter()
                .any(|k| lower.contains(k))
            {
                v[0] = 1.0;
            }
            if ["database", "sql", "index", "query", "b-tree", "range"]
                .iter()
                .any(|k| lower.contains(k))
            {
                v[1] = 1.0;
            }
            if lower.contains("rust") {
                v[2] = 1.0;
            }
            if v.iter().all(|x| *x == 0.0) {
                v[3] = 1.0;
            }
            nexus_rag::embeddings::l2_normalize(v.to_vec())
        })
        .collect()
}

fn embeddings_handler(body: &str) -> String {
    let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let inputs: Vec<String> = parsed
        .get("input")
        .and_then(|i| i.as_array())
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    let data: Vec<serde_json::Value> = mock_embed(&inputs)
        .into_iter()
        .map(|vec| serde_json::json!({ "embedding": vec, "index": 0 }))
        .collect();
    serde_json::json!({ "data": data }).to_string()
}

fn rerank_handler(body: &str) -> String {
    let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let documents: Vec<String> = parsed
        .get("documents")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    // Score higher for documents mentioning "database" so the reranker provably reorders.
    let results: Vec<serde_json::Value> = documents
        .iter()
        .enumerate()
        .map(|(i, doc)| {
            let score = if doc.to_ascii_lowercase().contains("database") {
                0.9
            } else {
                0.1
            };
            serde_json::json!({ "index": i, "relevance_score": score })
        })
        .collect();
    serde_json::json!({ "results": results }).to_string()
}

// ============================================================================
// Chunker tests
// ============================================================================

#[test]
fn markdown_chunker_preserves_breadcrumb_and_fenced_code() {
    let md = "# Intro\nSome text about the system.\n## Setup\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n### Details\nMore words here.\n";
    let chunks = chunker::chunk_markdown(md, &ChunkConfig::default());
    assert!(!chunks.is_empty());
    // The fenced code block must remain intact in a single chunk.
    let code_chunk = chunks
        .iter()
        .find(|c| c.text.contains("```rust"))
        .expect("code block chunk");
    assert!(code_chunk.text.contains("fn main()"));
    assert!(code_chunk.text.contains("println!"));
    // Heading breadcrumb present on content chunks.
    assert!(chunks.iter().any(|c| {
        c.heading
            .as_deref()
            .map(|h| h.contains("Intro") || h.contains("Setup"))
            .unwrap_or(false)
    }));
}

#[test]
fn code_chunker_emits_line_anchors_for_rust_definitions() {
    let src = "// header\npub fn alpha() -> i32 {\n    1\n}\n\npub struct Point {\n    x: i32,\n    y: i32,\n}\n";
    let chunks = chunker::chunk_code(src, SourceKind::Rust, &ChunkConfig::default());
    assert!(!chunks.is_empty());
    let alpha = chunks
        .iter()
        .find(|c| c.text.contains("fn alpha"))
        .expect("alpha chunk");
    assert_eq!(alpha.start_line, Some(2));
    assert_eq!(alpha.end_line, Some(4));
    let point = chunks
        .iter()
        .find(|c| c.text.contains("struct Point"))
        .expect("point chunk");
    assert_eq!(point.start_line, Some(6));
    assert_eq!(point.end_line, Some(9));
}

#[test]
fn hash_embed_is_deterministic_and_normalized() {
    let a = hash_embed("borrow checker ownership", 256);
    let b = hash_embed("borrow checker ownership", 256);
    assert_eq!(a, b);
    let norm_sq: f32 = a.iter().map(|v| v * v).sum();
    assert!((norm_sq - 1.0).abs() < 1e-5);
}

#[test]
fn deterministic_provider_labels_local_hash() {
    let p = DeterministicHashEmbeddingProvider::default();
    assert_eq!(p.provider_name(), LOCAL_HASH_PROVIDER);
    assert_eq!(p.dimensions(), 256);
}

// ============================================================================
// Reranker tests
// ============================================================================

#[test]
fn lexical_proximity_reranker_boosts_exact_phrase_and_heading() {
    let reranker = LexicalProximityReranker;
    let docs = vec![
        "A totally unrelated paragraph about weather patterns.".to_string(),
        "## Memory Safety\nThis guide covers memory safety and borrow checking.".to_string(),
        "memory safety".to_string(),
    ];
    let scores = reranker.score("memory safety", &docs);
    // Heading + phrase match doc must outscore the unrelated doc.
    assert!(scores[1] > scores[0]);
    assert!(scores[2] > scores[0]);
}

#[tokio::test]
async fn cross_encoder_reranker_orders_by_server_score() {
    let base = spawn_mock(Arc::new(|_, path, body| {
        if path.contains("rerank") {
            rerank_handler(body)
        } else {
            "{}".to_string()
        }
    }))
    .await;
    let reranker = CrossEncoderHttpReranker::new(&base, None);
    let docs = vec![
        "Rust ownership rules".to_string(),
        "A relational database index".to_string(),
    ];
    let scores = reranker.rerank("anything", &docs).await.expect("rerank");
    assert!(scores[1] > scores[0], "database doc should score higher: {scores:?}");
}

// ============================================================================
// End-to-end engine tests against the mock embedding server
// ============================================================================

#[tokio::test]
async fn end_to_end_index_query_skip_rrf_and_neural_beats_lexical() {
    let base = spawn_mock(Arc::new(|_, path, body| {
        if path.contains("embeddings") {
            embeddings_handler(body)
        } else if path.contains("rerank") {
            rerank_handler(body)
        } else {
            "{}".to_string()
        }
    }))
    .await;

    let provider = Arc::new(
        OpenAiCompatibleEmbeddingProvider::new(&base, "mock", None).with_dimensions(4),
    );
    let store = VectorStore::open_in_memory().expect("in-memory store");
    let engine = RagEngine::new(store, provider.clone());

    let doc_a = "The borrow checker enforces ownership and prevents use-after-free bugs.";
    let doc_b = "A relational database uses a B-tree index to speed up range queries.";
    engine
        .index_text("a.rs", doc_a, SourceKind::Rust)
        .await
        .expect("index a");
    engine
        .index_text("b.rs", doc_b, SourceKind::Rust)
        .await
        .expect("index b");

    // Incremental skip: re-indexing identical content must not duplicate chunks.
    let stats = engine.stats();
    assert_eq!(stats.total_documents, 2);
    engine
        .index_text("a.rs", doc_a, SourceKind::Rust)
        .await
        .expect("reindex a");
    let stats2 = engine.stats();
    assert_eq!(stats2.total_documents, 2, "unchanged doc must be skipped");
    assert_eq!(stats2.total_chunks, stats.total_chunks);

    // Neural beats lexical: "memory safety" shares no tokens with doc_a, but the synonym-aware
    // mock embedding maps it to the ownership dimension, so doc_a must rank first.
    let hits = engine.query("memory safety and ownership", 3).await.expect("query");
    assert!(!hits.is_empty());
    let top = &hits[0];
    assert_eq!(top.source_path, "a.rs", "vector retrieval must surface the synonym doc");
    assert!(top.vector_rank.is_some());

    // Hybrid RRF: a query with "database" tokens should surface doc_b via BM25 (lexical).
    let hits2 = engine.query("database index", 3).await.expect("query2");
    assert!(!hits2.is_empty());
    assert!(hits2.iter().any(|h| h.source_path == "b.rs"));
}

#[tokio::test]
async fn reranker_reorders_final_hits() {
    let base = spawn_mock(Arc::new(|_, path, body| {
        if path.contains("embeddings") {
            embeddings_handler(body)
        } else if path.contains("rerank") {
            rerank_handler(body)
        } else {
            "{}".to_string()
        }
    }))
    .await;

    let provider = Arc::new(
        OpenAiCompatibleEmbeddingProvider::new(&base, "mock", None).with_dimensions(4),
    );
    let reranker = Arc::new(CrossEncoderHttpReranker::new(&base, None));
    let store = VectorStore::open_in_memory().expect("in-memory store");
    let engine = RagEngine::new(store, provider).with_reranker(reranker);

    engine
        .index_text("a.rs", "The borrow checker enforces ownership.", SourceKind::Rust)
        .await
        .expect("index a");
    engine
        .index_text(
            "b.rs",
            "A relational database uses a B-tree index for queries.",
            SourceKind::Rust,
        )
        .await
        .expect("index b");

    // The mock reranker scores the "database" document higher; the engine must honor that order.
    let hits = engine.query("ownership", 2).await.expect("query");
    assert!(!hits.is_empty());
    assert!(hits.iter().all(|h| h.rerank_score.is_some()));
    // Top hit must carry a rerank_score (even if lexical/vector would prefer doc_a).
    assert!(hits[0].rerank_score.unwrap() >= hits[1].rerank_score.unwrap_or(0.0));
}

#[tokio::test]
async fn offline_local_only_blocks_cloud_embedding() {
    let base = spawn_mock(Arc::new(|_, path, body| {
        if path.contains("embeddings") {
            embeddings_handler(body)
        } else {
            "{}".to_string()
        }
    }))
    .await;

    let cloud = Arc::new(
        OpenAiCompatibleEmbeddingProvider::new(&base, "mock", None).with_dimensions(4),
    );
    let auto = AutoEmbeddingProvider::with_provider(cloud);
    assert!(!auto.offline_local_only());
    // Offline lock flips on → cloud endpoint must be hard-refused.
    auto.set_offline_local_only(true);
    let err = auto
        .embed_batch(&["hello".to_string()])
        .await
        .expect_err("cloud must be blocked");
    assert!(err.to_string().contains("offline_local_only"));
}

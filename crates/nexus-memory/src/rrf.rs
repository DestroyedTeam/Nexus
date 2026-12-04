//! Hybrid Reciprocal Rank Fusion (`RRF`) combining:
//! 1. Path-glob exact hit boost,
//! 2. SQLite FTS5 BM25 lexical rank (`SqliteStorage::search_memories_bm25`),
//! 3. Pure-Rust 256-dim signed feature-hashed character-3gram & word cosine similarity rank.

use crate::glob::path_matches_glob;
use nexus_types::{MemoryId, MemoryRecord};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

/// Dimensionality of local signed feature-hashed embeddings.
pub const EMBED_DIM: usize = 256;

/// Standard Reciprocal Rank Fusion smoothing constant (`k = 60.0`).
pub const RRF_K: f64 = 60.0;

/// Multiplier applied to explicit path-glob matches in RRF so rules scoped to an active file
/// reliably surface above incidental single-token lexical matches while staying on the RRF scale.
pub const PATH_GLOB_BOOST: f64 = 1.5;

/// Deterministic 64-bit FNV-1a + SplitMix64 finalizer (platform-independent, zero seed randomness).
fn hash_feature(tag: u8, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    h ^= u64::from(tag);
    h = h.wrapping_mul(0x0100_0000_01b3);
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // SplitMix64 avalanche finalizer
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

fn accumulate_signed(vec: &mut [f32; EMBED_DIM], h: u64, weight: f32) {
    let idx = (h as usize) & (EMBED_DIM - 1);
    let sign = if (h >> 63) == 0 { 1.0_f32 } else { -1.0_f32 };
    vec[idx] += sign * weight;
}

/// Pure-Rust deterministic 256-dim L2-normalized signed feature-hashed embedding over
/// word unigrams, word bigrams, character 3-grams, and CJK unigrams/bigrams.
pub fn embed_text_256(text: &str) -> [f32; EMBED_DIM] {
    let mut vec = [0.0_f32; EMBED_DIM];
    if text.trim().is_empty() {
        return vec;
    }

    let lower: String = text.chars().flat_map(char::to_lowercase).collect();

    // 1. Word unigrams & bigrams (splitting on non-alphanumeric; underscore/hyphen also emit subwords).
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
        accumulate_signed(&mut vec, hash_feature(1, word.as_bytes()), 2.0);

        // Intra-word character 3-grams with `^` / `$` boundary markers so morphological
        // variants (e.g. `verify` <-> `verification`, `authenticate` <-> `auth`) align cleanly
        // without cross-word whitespace noise.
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
            accumulate_signed(&mut vec, hash_feature(4, &utf8_buf[..len]), 1.0);
        }
    }
    for sub in &subwords {
        accumulate_signed(&mut vec, hash_feature(2, sub.as_bytes()), 1.25);
    }
    for pair in words.windows(2) {
        let mut buf = Vec::with_capacity(pair[0].len() + 1 + pair[1].len());
        buf.extend_from_slice(pair[0].as_bytes());
        buf.push(0x1f);
        buf.extend_from_slice(pair[1].as_bytes());
        accumulate_signed(&mut vec, hash_feature(3, &buf), 0.5);
    }

    // 2. Non-ASCII / CJK character 1-grams, 2-grams, and 3-grams (since CJK lacks spaces).
    let non_ascii_chars: Vec<char> = lower
        .chars()
        .filter(|c| !c.is_ascii() && !c.is_whitespace())
        .collect();
    let mut utf8_buf = [0u8; 16];
    for &ch in &non_ascii_chars {
        let encoded = ch.encode_utf8(&mut utf8_buf);
        accumulate_signed(&mut vec, hash_feature(5, encoded.as_bytes()), 1.5);
    }
    for pair in non_ascii_chars.windows(2) {
        let mut len = 0usize;
        for &ch in pair {
            len += ch.encode_utf8(&mut utf8_buf[len..]).len();
        }
        accumulate_signed(&mut vec, hash_feature(6, &utf8_buf[..len]), 1.5);
    }
    for tri in non_ascii_chars.windows(3) {
        let mut len = 0usize;
        for &ch in tri {
            len += ch.encode_utf8(&mut utf8_buf[len..]).len();
        }
        accumulate_signed(&mut vec, hash_feature(7, &utf8_buf[..len]), 1.0);
    }

    // L2 normalization
    let norm_sq: f32 = vec.iter().map(|v| v * v).sum();
    if norm_sq > 1e-12 {
        let inv_norm = 1.0_f32 / norm_sq.sqrt();
        for v in &mut vec {
            *v *= inv_norm;
        }
    }

    vec
}

/// Compute cosine similarity in `[-1.0, 1.0]` between two 256-dim vectors.
/// Returns `0.0` if either vector has near-zero norm.
pub fn cosine_similarity(a: &[f32; EMBED_DIM], b: &[f32; EMBED_DIM]) -> f32 {
    let mut dot = 0.0_f32;
    let mut norm_a = 0.0_f32;
    let mut norm_b = 0.0_f32;

    for i in 0..EMBED_DIM {
        dot += a[i] * b[i];
        norm_a += a[i] * a[i];
        norm_b += b[i] * b[i];
    }

    if norm_a <= 1e-12 || norm_b <= 1e-12 {
        return 0.0;
    }

    (dot / (norm_a.sqrt() * norm_b.sqrt())).clamp(-1.0, 1.0)
}

/// Compute cosine similarity between two arbitrary-length float slices in `[-1.0, 1.0]`.
/// Returns `0.0` on length mismatch or near-zero norm.
pub fn cosine_similarity_slices(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut norm_a = 0.0_f32;
    let mut norm_b = 0.0_f32;
    for i in 0..a.len() {
        dot += a[i] * b[i];
        norm_a += a[i] * a[i];
        norm_b += b[i] * b[i];
    }
    if norm_a <= 1e-12 || norm_b <= 1e-12 {
        return 0.0;
    }
    (dot / (norm_a.sqrt() * norm_b.sqrt())).clamp(-1.0, 1.0)
}

/// Batch embedding closure signature: maps input texts to L2-normalized vectors, one row per input.
pub type EmbedBatchFn = Arc<dyn Fn(&[String]) -> Vec<Vec<f32>> + Send + Sync>;

/// Optional neural embedding hook so `MemoryEngine` can use real vectors supplied by `nexus-rag`.
/// When `None`, `rank_candidates_rrf` falls back to the deterministic 256-dim local hash embedding.
#[derive(Clone)]
pub struct NeuralEmbeddingProvider {
    pub provider_name: String,
    pub dimensions: usize,
    /// Maps a batch of input texts to L2-normalized vectors (one row per input, order preserved).
    pub embed_batch: EmbedBatchFn,
}

/// Compute standard Reciprocal Rank Fusion score `sum(1.0 / (60.0 + rank_i))`
/// over 1-based ranks (`rank >= 1`). Ranks of `0` are ignored.
pub fn rrf_score(ranks: &[usize]) -> f64 {
    ranks
        .iter()
        .copied()
        .filter(|&r| r >= 1)
        .map(|r| 1.0 / (RRF_K + r as f64))
        .sum()
}

/// Per-memory hybrid ranking diagnostics produced by RRF fusion.
#[derive(Debug, Clone)]
pub struct RankedMemory {
    pub record: MemoryRecord,
    pub rrf_score: f64,
    pub glob_rank: Option<usize>,
    pub bm25_rank: Option<usize>,
    pub vector_rank: Option<usize>,
    pub cosine_sim: f32,
}

fn memory_embedding_text(record: &MemoryRecord) -> String {
    format!(
        "{} {} {} {} {}",
        record.title,
        record.summary_card,
        record.full_body,
        record.path_globs.join(" "),
        record.evidence_anchor
    )
}

/// Rank active candidate memories by fusing:
/// 1. Path-glob exact hit rank (`PATH_GLOB_BOOST / (60.0 + rank)`),
/// 2. SQLite FTS5 BM25 rank (`1.0 / (60.0 + rank)`),
/// 3. Vector cosine similarity rank (`1.0 / (60.0 + rank)`) — real neural vectors when a
///    `NeuralEmbeddingProvider` is supplied, otherwise the 256-dim local hashed vector.
pub fn rank_candidates_rrf_with_provider(
    candidates: &[MemoryRecord],
    bm25_hits: &[(MemoryId, f64)],
    query: &str,
    active_paths: &[String],
    provider: Option<&NeuralEmbeddingProvider>,
) -> Vec<RankedMemory> {
    if candidates.is_empty() {
        return Vec::new();
    }

    // 1. Path-glob exact hits
    let mut glob_matches: Vec<(usize, usize, usize)> = Vec::new(); // (candidate_idx, hit_count, max_specificity)
    if !active_paths.is_empty() {
        for (idx, mem) in candidates.iter().enumerate() {
            let mut hit_count = 0usize;
            let mut max_spec = 0usize;
            for active in active_paths {
                for glob in &mem.path_globs {
                    if path_matches_glob(active, glob) {
                        hit_count += 1;
                        let spec = glob.chars().filter(|&c| c != '*' && c != '?').count();
                        max_spec = max_spec.max(spec);
                    }
                }
            }
            if hit_count > 0 {
                glob_matches.push((idx, hit_count, max_spec));
            }
        }
    }

    glob_matches.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| {
                candidates[b.0]
                    .confidence
                    .partial_cmp(&candidates[a.0].confidence)
                    .unwrap_or(Ordering::Equal)
            })
            .then_with(|| {
                candidates[b.0]
                    .last_verified_ms
                    .cmp(&candidates[a.0].last_verified_ms)
            })
            .then_with(|| candidates[a.0].memory_id.cmp(&candidates[b.0].memory_id))
    });

    let mut glob_ranks: HashMap<&MemoryId, usize> = HashMap::with_capacity(glob_matches.len());
    for (pos, (cand_idx, _, _)) in glob_matches.iter().enumerate() {
        glob_ranks.insert(&candidates[*cand_idx].memory_id, pos + 1);
    }

    // 2. BM25 ranks (filtered to `candidates` and deduplicated in score-descending order)
    let candidate_ids: HashMap<&MemoryId, usize> = candidates
        .iter()
        .enumerate()
        .map(|(i, m)| (&m.memory_id, i))
        .collect();

    let mut filtered_bm25: Vec<(&MemoryId, f64)> = Vec::new();
    for (id, score) in bm25_hits {
        if let Some(&cand_idx) = candidate_ids.get(id) {
            let canonical_id = &candidates[cand_idx].memory_id;
            if let Some(existing) = filtered_bm25
                .iter_mut()
                .find(|(eid, _)| *eid == canonical_id)
            {
                if *score > existing.1 {
                    existing.1 = *score;
                }
            } else {
                filtered_bm25.push((canonical_id, *score));
            }
        }
    }
    filtered_bm25.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.0.cmp(b.0))
    });

    let mut bm25_ranks: HashMap<&MemoryId, usize> = HashMap::with_capacity(filtered_bm25.len());
    for (pos, (id, _)) in filtered_bm25.iter().enumerate() {
        bm25_ranks.insert(*id, pos + 1);
    }

    // 3. Vector similarity ranks (real neural vectors when supplied, else 256-dim local hash)
    let combined_query = if active_paths.is_empty() {
        query.trim().to_owned()
    } else if query.trim().is_empty() {
        active_paths.join(" ")
    } else {
        format!("{} {}", query.trim(), active_paths.join(" "))
    };

    let mut cosine_by_idx = vec![0.0_f32; candidates.len()];
    let mut vec_ranks: HashMap<&MemoryId, usize> = HashMap::new();

    if !combined_query.is_empty() {
        let query_vec: Vec<f32>;
        let doc_vecs: Vec<Vec<f32>>;

        if let Some(p) = provider {
            let mut texts: Vec<String> = Vec::with_capacity(1 + candidates.len());
            texts.push(combined_query.clone());
            for mem in candidates.iter() {
                texts.push(memory_embedding_text(mem));
            }
            let vecs = (p.embed_batch)(&texts);
            if vecs.len() == texts.len() {
                query_vec = vecs[0].clone();
                doc_vecs = vecs[1..].to_vec();
            } else {
                // Malformed provider output: fall back to the deterministic local hash embedding.
                query_vec = embed_text_256(&combined_query).to_vec();
                doc_vecs = candidates
                    .iter()
                    .map(|m| embed_text_256(&memory_embedding_text(m)).to_vec())
                    .collect();
            }
        } else {
            query_vec = embed_text_256(&combined_query).to_vec();
            doc_vecs = candidates
                .iter()
                .map(|m| embed_text_256(&memory_embedding_text(m)).to_vec())
                .collect();
        }

        let mut positive_sims: Vec<(usize, f32)> = Vec::new();
        for (idx, _mem) in candidates.iter().enumerate() {
            let sim = cosine_similarity_slices(&query_vec, &doc_vecs[idx]);
            cosine_by_idx[idx] = sim;
            if sim > 0.0 {
                positive_sims.push((idx, sim));
            }
        }

        positive_sims.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(Ordering::Equal)
                .then_with(|| {
                    candidates[b.0]
                        .confidence
                        .partial_cmp(&candidates[a.0].confidence)
                        .unwrap_or(Ordering::Equal)
                })
                .then_with(|| {
                    candidates[b.0]
                        .last_verified_ms
                        .cmp(&candidates[a.0].last_verified_ms)
                })
                .then_with(|| candidates[a.0].memory_id.cmp(&candidates[b.0].memory_id))
        });

        for (pos, (cand_idx, _)) in positive_sims.iter().enumerate() {
            vec_ranks.insert(&candidates[*cand_idx].memory_id, pos + 1);
        }
    }

    // 4. Fuse all 3 rank lists via RRF `score = sum(w_i / (60.0 + rank_i))`
    let mut ranked: Vec<RankedMemory> = Vec::new();
    for (idx, mem) in candidates.iter().enumerate() {
        let g_rank = glob_ranks.get(&mem.memory_id).copied();
        let b_rank = bm25_ranks.get(&mem.memory_id).copied();
        let v_rank = vec_ranks.get(&mem.memory_id).copied();

        if g_rank.is_none() && b_rank.is_none() && v_rank.is_none() {
            continue;
        }

        let mut score = 0.0_f64;
        if let Some(r) = g_rank {
            score += PATH_GLOB_BOOST / (RRF_K + r as f64);
        }
        if let Some(r) = b_rank {
            score += 1.0 / (RRF_K + r as f64);
        }
        if let Some(r) = v_rank {
            score += 1.0 / (RRF_K + r as f64);
        }

        ranked.push(RankedMemory {
            record: mem.clone(),
            rrf_score: score,
            glob_rank: g_rank,
            bm25_rank: b_rank,
            vector_rank: v_rank,
            cosine_sim: cosine_by_idx[idx],
        });
    }

    ranked.sort_by(|a, b| {
        b.rrf_score
            .partial_cmp(&a.rrf_score)
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.glob_rank.is_some().cmp(&a.glob_rank.is_some()))
            .then_with(|| {
                b.record
                    .confidence
                    .partial_cmp(&a.record.confidence)
                    .unwrap_or(Ordering::Equal)
            })
            .then_with(|| b.record.last_verified_ms.cmp(&a.record.last_verified_ms))
            .then_with(|| a.record.memory_id.cmp(&b.record.memory_id))
    });

    ranked
}

/// Backward-compatible wrapper using the deterministic 256-dim local hash embedding (no neural
/// provider). New callers wanting real neural vectors should use `rank_candidates_rrf_with_provider`.
pub fn rank_candidates_rrf(
    candidates: &[MemoryRecord],
    bm25_hits: &[(MemoryId, f64)],
    query: &str,
    active_paths: &[String],
) -> Vec<RankedMemory> {
    rank_candidates_rrf_with_provider(candidates, bm25_hits, query, active_paths, None)
}

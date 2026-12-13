//! T1 Backend: Four-tier memory engine (`Session` / `Projects` / `ProjectMemory` / `GlobalMemory`),
//! anti-poisoning quarantine guard, pure-Rust path glob & `O(stat)` evidence decay, hybrid
//! Glob + FTS5 BM25 + 256-dim local vector Reciprocal Rank Fusion, and KV-cache-friendly
//! proactive token-budgeted context injection.

pub mod engine;
pub mod glob;
pub mod guard;
pub mod rrf;

#[cfg(test)]
mod tests;

pub const CRATE_NAME: &str = "nexus-memory";

/// Maximum proactive token budget allocated to a Project Passport summary.
pub const MAX_PASSPORT_TOKENS: u32 = 300;

/// Maximum proactive token budget allocated to Global `CoreRule` memories in `static_prefix`.
pub const MAX_GLOBAL_CORE_RULES_TOKENS: u32 = 600;

/// Maximum proactive token budget allocated to per-turn RRF dynamic recall cards.
pub const MAX_DYNAMIC_RECALL_TOKENS: u32 = 1_200;

/// Hard ceiling on total proactive memory tokens (`300 + 600 + 1,200 = 2,100`).
pub const MAX_PROACTIVE_TOTAL_TOKENS: u32 = 2_100;

/// Maximum number of dynamic memory cards injected per turn.
pub const TOP_K_DYNAMIC_CARDS: usize = 5;

/// Maximum character count enforced on `MemoryRecord::summary_card`.
pub const MAX_SUMMARY_CARD_CHARS: usize = 280;

pub use engine::{
    InjectedMemoryBundle, MemoryEngine, MemoryError, MemoryWriteRequest, SessionSearchHit,
    extract_active_paths,
};
pub use glob::{
    path_matches_any_glob, path_matches_glob, strip_anchor_line_suffix,
    verify_evidence_anchor_exists,
};
pub use guard::{
    GuardDecision, MemoryWriteOrigin, evaluate_memory_write, inspect_for_prompt_injection,
};
pub use rrf::{
    EMBED_DIM, EmbedBatchFn, PATH_GLOB_BOOST, RRF_K, NeuralEmbeddingProvider, RankedMemory,
    cosine_similarity, cosine_similarity_slices, embed_text_256, rank_candidates_rrf,
    rank_candidates_rrf_with_provider, rrf_score,
};

#[inline]
fn char_quarter_tokens(ch: char) -> u64 {
    if ch.is_ascii() { 1 } else { 4 }
}

/// Conservative deterministic token estimator:
/// - ASCII characters count as `0.25` tokens (~4 chars/token),
/// - Non-ASCII / CJK / emoji characters count as `1.0` token (~1 char/token),
///
/// rounded up (`ceil`).
pub fn estimate_tokens(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let quarters: u64 = text.chars().map(char_quarter_tokens).sum();
    let tokens = quarters.div_ceil(4);
    u32::try_from(tokens).unwrap_or(u32::MAX)
}

/// Truncate `text` on UTF-8 character boundaries so `estimate_tokens(&result) <= max_tokens`.
pub fn truncate_to_token_budget(text: &str, max_tokens: u32) -> String {
    if max_tokens == 0 || text.is_empty() {
        return String::new();
    }
    if estimate_tokens(text) <= max_tokens {
        return text.to_owned();
    }

    let max_quarters = u64::from(max_tokens) * 4;
    // When max_tokens >= 2 (8 quarter-units), reserve 1 token (4 quarter-units) for '…'.
    let use_ellipsis = max_quarters >= 8;
    let content_budget = if use_ellipsis {
        max_quarters - 4
    } else {
        max_quarters
    };

    let mut used_quarters = 0u64;
    let mut end_byte = 0usize;

    for (byte_idx, ch) in text.char_indices() {
        let cost = char_quarter_tokens(ch);
        if used_quarters + cost > content_budget {
            break;
        }
        used_quarters += cost;
        end_byte = byte_idx + ch.len_utf8();
    }

    let prefix = text[..end_byte].trim_end();
    if use_ellipsis {
        let mut out = String::with_capacity(prefix.len() + '…'.len_utf8());
        out.push_str(prefix);
        out.push('…');
        out
    } else {
        text[..end_byte].to_owned()
    }
}

/// Truncate `text` on UTF-8 character boundaries to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 || text.is_empty() {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars == 1 {
        return "…".to_owned();
    }

    let keep = max_chars - 1;
    let end_byte = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(idx, _)| idx);
    let prefix = text[..end_byte].trim_end();
    let mut out = String::with_capacity(prefix.len() + '…'.len_utf8());
    out.push_str(prefix);
    out.push('…');
    out
}

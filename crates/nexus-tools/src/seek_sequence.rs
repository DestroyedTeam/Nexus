//! `codex-apply-patch`-inspired 4-Tier Tolerant Sequence Matcher (`seek_sequence`).
//!
//! Resolves search-and-replace hunks across 4 progressive normalization levels while strictly
//! rejecting ambiguous multi-location matches:
//!   1. `Exact` — byte-exact line sequence match.
//!   2. `TrailingWhitespace` — ignores `\r\n` vs `\n` and trailing spaces/tabs.
//!   3. `TrimmedWhitespace` — ignores leading & trailing whitespace per line.
//!   4. `UnicodeAndFuzzy` — normalizes typographic quotes/dashes/spaces + `similar` >= 0.92 similarity.

use crate::error::ToolError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum MatchTier {
    Exact,
    TrailingWhitespace,
    TrimmedWhitespace,
    UnicodeAndFuzzy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SearchReplaceHunk {
    pub search: String,
    pub replace: String,
    /// Optional 1-based line hint used only to disambiguate when multiple identical blocks exist.
    pub near_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TolerantPatchReport {
    pub new_content: String,
    pub tiers_used: Vec<MatchTier>,
}

pub fn seek_sequence(
    haystack_lines: &[String],
    needle_lines: &[String],
    near_line: Option<usize>,
) -> Result<(usize, MatchTier), SeekError> {
    if needle_lines.is_empty() || needle_lines.len() > haystack_lines.len() {
        return Err(SeekError::NotFound);
    }
    let window = needle_lines.len();

    // Tier 1: Exact
    let exact_hits: Vec<usize> = (0..=haystack_lines.len() - window)
        .filter(|&i| &haystack_lines[i..i + window] == needle_lines)
        .collect();
    if let Some(idx) = pick_unique_or_nearest(&exact_hits, near_line)? {
        return Ok((idx, MatchTier::Exact));
    }

    // Tier 2: Trailing whitespace normalized
    let needle_rtrim: Vec<&str> = needle_lines.iter().map(|s| s.trim_end()).collect();
    let rtrim_hits: Vec<usize> = (0..=haystack_lines.len() - window)
        .filter(|&i| {
            haystack_lines[i..i + window]
                .iter()
                .zip(&needle_rtrim)
                .all(|(h, n)| h.trim_end() == *n)
        })
        .collect();
    if let Some(idx) = pick_unique_or_nearest(&rtrim_hits, near_line)? {
        return Ok((idx, MatchTier::TrailingWhitespace));
    }

    // Tier 3: Leading + trailing whitespace trimmed
    let needle_trim: Vec<&str> = needle_lines.iter().map(|s| s.trim()).collect();
    let trim_hits: Vec<usize> = (0..=haystack_lines.len() - window)
        .filter(|&i| {
            haystack_lines[i..i + window]
                .iter()
                .zip(&needle_trim)
                .all(|(h, n)| h.trim() == *n)
        })
        .collect();
    if let Some(idx) = pick_unique_or_nearest(&trim_hits, near_line)? {
        return Ok((idx, MatchTier::TrimmedWhitespace));
    }

    // Tier 4: Unicode punctuation normalization + high-confidence `similar` line ratio (>= 0.92)
    let needle_norm: Vec<String> = needle_lines
        .iter()
        .map(|s| normalize_unicode_punctuation(s.trim()))
        .collect();
    let needle_joined = needle_norm.join("\n");

    let mut fuzzy_candidates: Vec<(usize, f64)> = Vec::new();
    for i in 0..=haystack_lines.len() - window {
        let cand_norm: Vec<String> = haystack_lines[i..i + window]
            .iter()
            .map(|s| normalize_unicode_punctuation(s.trim()))
            .collect();
        if cand_norm == needle_norm {
            fuzzy_candidates.push((i, 1.0));
            continue;
        }
        let cand_joined = cand_norm.join("\n");
        let ratio = similarity_ratio(&cand_joined, &needle_joined);
        if ratio >= 0.92 {
            fuzzy_candidates.push((i, ratio));
        }
    }

    if !fuzzy_candidates.is_empty() {
        // Keep exact unicode-normalized matches if present; otherwise top fuzzy cluster.
        let exact_unicode: Vec<usize> = fuzzy_candidates
            .iter()
            .filter(|(_, r)| (*r - 1.0).abs() < f64::EPSILON)
            .map(|(i, _)| *i)
            .collect();
        let hits: Vec<usize> = if !exact_unicode.is_empty() {
            exact_unicode
        } else {
            fuzzy_candidates.iter().map(|(i, _)| *i).collect()
        };
        if let Some(idx) = pick_unique_or_nearest(&hits, near_line)? {
            return Ok((idx, MatchTier::UnicodeAndFuzzy));
        }
    }

    Err(SeekError::NotFound)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekError {
    NotFound,
    Ambiguous(usize),
}

pub fn apply_tolerant_hunks(
    path_label: &str,
    original: &str,
    hunks: &[SearchReplaceHunk],
) -> Result<TolerantPatchReport, ToolError> {
    if hunks.is_empty() {
        return Err(ToolError::PatchMatchFailed {
            path: path_label.to_string(),
            snippet: "seek_sequence `hunks` must be a non-empty JSON array".to_string(),
        });
    }

    let uses_crlf = original.contains("\r\n");
    let had_trailing_newline = original.ends_with('\n');
    let mut working_lines = split_lines_owned(original);
    let mut tiers_used = Vec::with_capacity(hunks.len());

    for hunk in hunks {
        let needle = split_lines_owned(&hunk.search);
        if needle.is_empty() {
            return Err(ToolError::PatchMatchFailed {
                path: path_label.to_string(),
                snippet: "<empty search block>".to_string(),
            });
        }
        let replacement = split_lines_owned(&hunk.replace);
        match seek_sequence(&working_lines, &needle, hunk.near_line) {
            Ok((idx, tier)) => {
                let end = idx + needle.len();
                working_lines.splice(idx..end, replacement);
                tiers_used.push(tier);
            }
            Err(SeekError::NotFound) => {
                // Single-line inline substring fallback (fixes URL/token replacements inside a line
                // without demanding full-line transcription).
                if needle.len() == 1 && replacement.len() <= 1 {
                    let sub_needle = &needle[0];
                    let sub_repl = replacement.first().map(String::as_str).unwrap_or("");
                    let mut inline_hits: Vec<usize> = Vec::new();
                    for (line_idx, line) in working_lines.iter().enumerate() {
                        let count = line.matches(sub_needle.as_str()).count();
                        for _ in 0..count {
                            inline_hits.push(line_idx);
                        }
                    }
                    match pick_unique_or_nearest(&inline_hits, hunk.near_line) {
                        Ok(Some(line_idx)) => {
                            if working_lines[line_idx].matches(sub_needle.as_str()).count() == 1 {
                                working_lines[line_idx] = working_lines[line_idx]
                                    .replacen(sub_needle.as_str(), sub_repl, 1);
                                tiers_used.push(MatchTier::Exact);
                                continue;
                            }
                            return Err(ToolError::AmbiguousPatchMatch {
                                path: path_label.to_string(),
                                count: inline_hits.len(),
                            });
                        }
                        Err(SeekError::Ambiguous(count)) => {
                            return Err(ToolError::AmbiguousPatchMatch {
                                path: path_label.to_string(),
                                count,
                            });
                        }
                        _ => {}
                    }
                }
                let preview: String = hunk.search.chars().take(120).collect();
                return Err(ToolError::PatchMatchFailed {
                    path: path_label.to_string(),
                    snippet: preview,
                });
            }
            Err(SeekError::Ambiguous(count)) => {
                return Err(ToolError::AmbiguousPatchMatch {
                    path: path_label.to_string(),
                    count,
                });
            }
        }
    }

    let sep = if uses_crlf { "\r\n" } else { "\n" };
    let mut out = working_lines.join(sep);
    if (had_trailing_newline || original.is_empty()) && !out.is_empty() {
        out.push_str(sep);
    }

    Ok(TolerantPatchReport {
        new_content: out,
        tiers_used,
    })
}

fn pick_unique_or_nearest(
    hits: &[usize],
    near_line: Option<usize>,
) -> Result<Option<usize>, SeekError> {
    match hits.len() {
        0 => Ok(None),
        1 => Ok(Some(hits[0])),
        n => {
            if let Some(hint_1based) = near_line {
                let target = hint_1based.saturating_sub(1);
                let mut sorted: Vec<(usize, usize)> = hits
                    .iter()
                    .map(|&idx| (idx.abs_diff(target), idx))
                    .collect();
                sorted.sort_unstable();
                // Only disambiguate if the closest candidate is strictly closer than the runner-up.
                if sorted[0].0 < sorted[1].0 {
                    return Ok(Some(sorted[0].1));
                }
            }
            Err(SeekError::Ambiguous(n))
        }
    }
}

fn normalize_unicode_punctuation(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' => out.push('\''),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{2033}' => out.push('"'),
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2212}' => {
                out.push('-')
            }
            '\u{00A0}' | '\u{2007}' | '\u{202F}' | '\u{3000}' => out.push(' '),
            '\u{2026}' => out.push_str("..."),
            other => out.push(other),
        }
    }
    // Collapse internal runs of whitespace so single vs double space differences normalize.
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn similarity_ratio(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let diff = similar::TextDiff::from_chars(a, b);
    diff.ratio() as f64
}

fn split_lines_owned(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
    trimmed
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_seek_hunks_are_rejected() {
        let error = apply_tolerant_hunks("x.rs", "x\n", &[])
            .expect_err("empty hunks must not be a successful no-op");
        assert!(error.to_string().contains("hunks"));
    }
}

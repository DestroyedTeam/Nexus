//! Core Toolchain v2 flat `edit` engine, atomic `write_file_atomic`, and server-side
//! `SessionObservationLedger` (zero LLM BLAKE3 hash tax).
//!
//! Progressive 4-tier matching:
//! 1. `Exact` — exact byte substring match (supports BOTH inline substrings and multi-line blocks).
//! 2. `TrailingWhitespace` — normalizes CRLF/LF and trailing spaces/tabs per line.
//! 3. `IndentationFlexible` — matches ignoring uniform leading indentation shift and re-indents replacement.
//! 4. `UnicodeAndFuzzy` — normalizes typographic punctuation + `similar` ratio >= 0.90.

use crate::error::ToolError;
use crate::seek_sequence::MatchTier;
use nexus_types::SessionId;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Recorded server-side file observation for optimistic CAS without LLM hash bookkeeping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileObservation {
    pub blake3_hex: String,
    pub byte_len: usize,
    pub observed_at_ms: i64,
}

/// Thread-safe server-side ledger tracking the last observed BLAKE3 version per `(session_id, path)`.
#[derive(Debug, Default, Clone)]
pub struct SessionObservationLedger {
    entries: Arc<Mutex<HashMap<(SessionId, PathBuf), FileObservation>>>,
}

impl SessionObservationLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, session_id: &SessionId, canonical_path: &Path, blake3_hex: String, byte_len: usize) {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        self.entries.lock().insert(
            (session_id.clone(), canonical_path.to_path_buf()),
            FileObservation {
                blake3_hex,
                byte_len,
                observed_at_ms: now_ms,
            },
        );
    }

    pub fn get(&self, session_id: &SessionId, canonical_path: &Path) -> Option<FileObservation> {
        self.entries
            .lock()
            .get(&(session_id.clone(), canonical_path.to_path_buf()))
            .cloned()
    }

    pub fn remove(&self, session_id: &SessionId, canonical_path: &Path) {
        self.entries
            .lock()
            .remove(&(session_id.clone(), canonical_path.to_path_buf()));
    }

    /// Verifies that an existing file matches the server-side observed version if one was recorded.
    /// Returns `Ok(())` if versions match or if `require_prior_read` is false and not yet observed.
    pub fn check_version(
        &self,
        session_id: &SessionId,
        canonical_path: &Path,
        actual_blake3: &str,
        require_prior_read: bool,
    ) -> Result<(), EditV2Failure> {
        match self.get(session_id, canonical_path) {
            None if require_prior_read => Err(EditV2Failure {
                code: "FS_NOT_OBSERVED".into(),
                retryable: true,
                error: format!(
                    "cannot overwrite '{}': file has not been read in this session yet",
                    canonical_path.display()
                ),
                hint: "Call `read` on this file first to inspect its current content, then retry.".into(),
                details: json!({
                    "path": canonical_path.display().to_string(),
                }),
            }),
            None => Ok(()),
            Some(obs) if obs.blake3_hex == actual_blake3 => Ok(()),
            Some(obs) => Err(EditV2Failure {
                code: "FS_STALE_VERSION".into(),
                retryable: true,
                error: format!(
                    "file '{}' changed on disk since your last read (observed {}, current {})",
                    canonical_path.display(),
                    &obs.blake3_hex[..obs.blake3_hex.len().min(12)],
                    &actual_blake3[..actual_blake3.len().min(12)],
                ),
                hint: "Call `read` to refresh the latest file content, then re-apply your edit.".into(),
                details: json!({
                    "path": canonical_path.display().to_string(),
                    "observed_version": obs.blake3_hex,
                    "actual_version": actual_blake3,
                }),
            }),
        }
    }
}

/// Successful result of a flat `edit` operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditV2Outcome {
    pub new_content: String,
    pub replacements: usize,
    pub match_tier: MatchTier,
    pub match_lines: Vec<usize>,
}

/// Rich, self-correcting failure payload for `edit` and `write`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditV2Failure {
    pub code: String,
    pub retryable: bool,
    pub error: String,
    pub hint: String,
    pub details: Value,
}

impl EditV2Failure {
    pub fn to_envelope_json(&self) -> String {
        crate::envelope::ToolEnvelope::err(
            &self.code,
            self.retryable,
            &self.error,
            &self.hint,
            Some(self.details.clone()),
        )
        .to_json_string()
    }
}

/// Applies a flat `edit(old_string, new_string, replace_all)` transformation with progressive
/// 4-tier matching (inline substring + exact -> trailing whitespace -> indentation flexible ->
/// Unicode & fuzzy) and exact line-numbered diagnostics on ambiguity or mismatch.
pub fn apply_edit_v2(
    path_label: &str,
    original: &str,
    old_string: &str,
    new_string: &str,
    replace_all: bool,
) -> Result<EditV2Outcome, EditV2Failure> {
    if old_string.is_empty() {
        return Err(EditV2Failure {
            code: "FS_INVALID_EDIT".into(),
            retryable: true,
            error: format!("old_string must not be empty when editing '{path_label}'"),
            hint: "Provide the exact existing text snippet to replace, or use `write` to overwrite the entire file.".into(),
            details: json!({ "path": path_label }),
        });
    }
    if old_string == new_string {
        return Err(EditV2Failure {
            code: "FS_NOOP_EDIT".into(),
            retryable: true,
            error: format!("old_string and new_string are identical for '{path_label}'"),
            hint: "Provide a different `new_string` if you intend to modify the file.".into(),
            details: json!({ "path": path_label }),
        });
    }

    // Tier 1: Byte-exact substring match (handles BOTH inline substrings and multi-line blocks!)
    let exact_positions: Vec<usize> = original.match_indices(old_string).map(|(idx, _)| idx).collect();
    if !exact_positions.is_empty() {
        let match_lines: Vec<usize> = exact_positions
            .iter()
            .map(|&byte_idx| byte_offset_to_1based_line(original, byte_idx))
            .collect();
        if exact_positions.len() > 1 && !replace_all {
            return Err(ambiguous_error(path_label, original, &match_lines));
        }
        let new_content = if replace_all {
            original.replace(old_string, new_string)
        } else {
            let idx = exact_positions[0];
            let mut out = String::with_capacity(original.len() + new_string.len());
            out.push_str(&original[..idx]);
            out.push_str(new_string);
            out.push_str(&original[idx + old_string.len()..]);
            out
        };
        return Ok(EditV2Outcome {
            new_content,
            replacements: if replace_all { exact_positions.len() } else { 1 },
            match_tier: MatchTier::Exact,
            match_lines,
        });
    }

    // Normalize line endings if caller sent LF against CRLF (or vice versa)
    let uses_crlf = original.contains("\r\n");
    let orig_lf = if uses_crlf {
        original.replace("\r\n", "\n")
    } else {
        original.to_string()
    };
    let old_lf = old_string.replace("\r\n", "\n");
    let new_lf = new_string.replace("\r\n", "\n");

    if uses_crlf {
        let crlf_positions: Vec<usize> = orig_lf.match_indices(&old_lf).map(|(idx, _)| idx).collect();
        if !crlf_positions.is_empty() {
            let match_lines: Vec<usize> = crlf_positions
                .iter()
                .map(|&idx| byte_offset_to_1based_line(&orig_lf, idx))
                .collect();
            if crlf_positions.len() > 1 && !replace_all {
                return Err(ambiguous_error(path_label, &orig_lf, &match_lines));
            }
            let replaced_lf = if replace_all {
                orig_lf.replace(&old_lf, &new_lf)
            } else {
                let idx = crlf_positions[0];
                format!(
                    "{}{}{}",
                    &orig_lf[..idx],
                    new_lf,
                    &orig_lf[idx + old_lf.len()..]
                )
            };
            return Ok(EditV2Outcome {
                new_content: replaced_lf.replace('\n', "\r\n"),
                replacements: if replace_all { crlf_positions.len() } else { 1 },
                match_tier: MatchTier::TrailingWhitespace,
                match_lines,
            });
        }
    }

    // Line-based progressive tiers (Tier 2: trailing whitespace, Tier 3: flexible indentation, Tier 4: unicode/fuzzy)
    let had_trailing_nl = orig_lf.ends_with('\n');
    let orig_lines = split_lines_vec(&orig_lf);
    let old_lines = split_lines_vec(&old_lf);
    let new_lines = split_lines_vec(&new_lf);

    if !old_lines.is_empty() && old_lines.len() <= orig_lines.len() {
        let win = old_lines.len();

        // Tier 2: Trailing whitespace normalized
        let rtrim_hits: Vec<usize> = (0..=orig_lines.len() - win)
            .filter(|&i| {
                orig_lines[i..i + win]
                    .iter()
                    .zip(&old_lines)
                    .all(|(h, n)| h.trim_end() == n.trim_end())
            })
            .collect();
        if !rtrim_hits.is_empty() {
            return apply_line_hits(
                path_label,
                &orig_lf,
                &orig_lines,
                win,
                &rtrim_hits,
                &new_lines,
                replace_all,
                uses_crlf,
                had_trailing_nl,
                MatchTier::TrailingWhitespace,
                None,
            );
        }

        // Tier 3: Indentation-flexible match (preserves target block's base indentation)
        let trim_hits: Vec<usize> = (0..=orig_lines.len() - win)
            .filter(|&i| {
                orig_lines[i..i + win]
                    .iter()
                    .zip(&old_lines)
                    .all(|(h, n)| h.trim() == n.trim())
            })
            .collect();
        if !trim_hits.is_empty() {
            return apply_line_hits(
                path_label,
                &orig_lf,
                &orig_lines,
                win,
                &trim_hits,
                &new_lines,
                replace_all,
                uses_crlf,
                had_trailing_nl,
                MatchTier::TrimmedWhitespace,
                Some(&old_lines),
            );
        }

        // Tier 4: Unicode punctuation normalization + high-confidence fuzzy (>= 0.90)
        let needle_norm: Vec<String> = old_lines
            .iter()
            .map(|l| normalize_unicode_line(l))
            .collect();
        let needle_joined = needle_norm.join("\n");
        let mut exact_norm_hits = Vec::new();
        let mut fuzzy_hits: Vec<(usize, f64)> = Vec::new();
        for i in 0..=orig_lines.len() - win {
            let cand_norm: Vec<String> = orig_lines[i..i + win]
                .iter()
                .map(|l| normalize_unicode_line(l))
                .collect();
            if cand_norm == needle_norm {
                exact_norm_hits.push(i);
            } else if needle_joined.len() >= 40 {
                let ratio = similar::TextDiff::from_chars(&cand_norm.join("\n"), &needle_joined)
                    .ratio() as f64;
                if ratio >= 0.95 {
                    fuzzy_hits.push((i, ratio));
                }
            }
        }
        if !exact_norm_hits.is_empty() {
            return apply_line_hits(
                path_label,
                &orig_lf,
                &orig_lines,
                win,
                &exact_norm_hits,
                &new_lines,
                replace_all,
                uses_crlf,
                had_trailing_nl,
                MatchTier::UnicodeAndFuzzy,
                Some(&old_lines),
            );
        }
        if !fuzzy_hits.is_empty() {
            fuzzy_hits.sort_by(|a, b| b.1.total_cmp(&a.1));
            let best_score = fuzzy_hits[0].1;
            let top_hits: Vec<usize> = fuzzy_hits
                .iter()
                .filter(|(_, r)| (best_score - *r).abs() < 0.015)
                .map(|(idx, _)| *idx)
                .collect();
            return apply_line_hits(
                path_label,
                &orig_lf,
                &orig_lines,
                win,
                &top_hits,
                &new_lines,
                replace_all,
                uses_crlf,
                had_trailing_nl,
                MatchTier::UnicodeAndFuzzy,
                Some(&old_lines),
            );
        }
    }

    // Not found: build nearest-candidate preview so retry #2 succeeds on the first try!
    let (best_line, preview) = find_nearest_snippet(&orig_lines, &old_lines);
    Err(EditV2Failure {
        code: "FS_EDIT_NOT_FOUND".into(),
        retryable: true,
        error: format!("old_string did not match any location in '{path_label}'"),
        hint: if let Some(ln) = best_line {
            format!(
                "Closest lines in '{path_label}' are around line {ln} (see details.nearest_preview). Copy the exact surrounding lines or call `read` around line {ln} and retry."
            )
        } else {
            format!("Call `read` on '{path_label}' to verify its exact current lines before retrying.")
        },
        details: json!({
            "path": path_label,
            "nearest_line": best_line,
            "nearest_preview": preview,
            "total_lines": orig_lines.len(),
        }),
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_line_hits(
    path_label: &str,
    orig_lf: &str,
    orig_lines: &[String],
    win: usize,
    hits: &[usize],
    new_lines: &[String],
    replace_all: bool,
    uses_crlf: bool,
    had_trailing_nl: bool,
    tier: MatchTier,
    reindent_from_old: Option<&[String]>,
) -> Result<EditV2Outcome, EditV2Failure> {
    let match_lines: Vec<usize> = hits.iter().map(|&idx| idx + 1).collect();
    if hits.len() > 1 && !replace_all {
        return Err(ambiguous_error(path_label, orig_lf, &match_lines));
    }

    let mut working = orig_lines.to_vec();
    let mut selected: Vec<usize> = if replace_all {
        hits.to_vec()
    } else {
        vec![hits[0]]
    };
    // Remove overlapping matches if any (keep earliest non-overlapping)
    selected.sort_unstable();
    let mut non_overlapping = Vec::new();
    let mut next_allowed = 0usize;
    for idx in selected {
        if idx >= next_allowed {
            non_overlapping.push(idx);
            next_allowed = idx + win;
        }
    }

    // Splice in reverse order so earlier indices stay valid.
    for &idx in non_overlapping.iter().rev() {
        let replacement = if let Some(old_ref) = reindent_from_old {
            reindent_replacement(&orig_lines[idx..idx + win], old_ref, new_lines)
        } else {
            new_lines.to_vec()
        };
        working.splice(idx..idx + win, replacement);
    }

    let sep = if uses_crlf { "\r\n" } else { "\n" };
    let mut out = working.join(sep);
    if had_trailing_nl && !out.is_empty() {
        out.push_str(sep);
    }
    Ok(EditV2Outcome {
        new_content: out,
        replacements: non_overlapping.len(),
        match_tier: tier,
        match_lines: non_overlapping.iter().map(|&i| i + 1).collect(),
    })
}

fn reindent_replacement(
    actual_block: &[String],
    old_block: &[String],
    new_block: &[String],
) -> Vec<String> {
    let actual_indent = common_leading_indent(actual_block);
    let old_indent = common_leading_indent(old_block);
    if actual_indent == old_indent {
        return new_block.to_vec();
    }
    new_block
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else if let Some(stripped) = line.strip_prefix(&old_indent) {
                format!("{actual_indent}{stripped}")
            } else {
                format!("{actual_indent}{}", line.trim_start())
            }
        })
        .collect()
}

fn common_leading_indent(lines: &[String]) -> String {
    let mut common: Option<&str> = None;
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let indent_len = line.len() - line.trim_start().len();
        let indent = &line[..indent_len];
        common = Some(match common {
            None => indent,
            Some(prev) => {
                let shared = prev
                    .bytes()
                    .zip(indent.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                &prev[..shared]
            }
        });
    }
    common.unwrap_or("").to_string()
}

fn ambiguous_error(path_label: &str, text: &str, match_lines: &[usize]) -> EditV2Failure {
    let lines: Vec<&str> = text.lines().collect();
    let previews: Vec<Value> = match_lines
        .iter()
        .take(8)
        .map(|&ln| {
            let content = lines.get(ln.saturating_sub(1)).copied().unwrap_or("");
            json!({ "line": ln, "text": content.chars().take(120).collect::<String>() })
        })
        .collect();
    EditV2Failure {
        code: "FS_AMBIGUOUS_EDIT".into(),
        retryable: true,
        error: format!(
            "Multiple occurrences ({}) of old_string in '{}' at lines {:?}. Ensure old_string is unique or set replace_all=true.",
            match_lines.len(),
            path_label,
            match_lines
        ),
        hint: "Include 2–3 surrounding lines in `old_string` to uniquely target one location, or pass `replace_all: true` to update all occurrences.".into(),
        details: json!({
            "path": path_label,
            "occurrences": match_lines.len(),
            "match_lines": match_lines,
            "previews": previews,
        }),
    }
}

fn find_nearest_snippet(orig_lines: &[String], old_lines: &[String]) -> (Option<usize>, String) {
    if orig_lines.is_empty() || old_lines.is_empty() {
        return (None, String::new());
    }
    let needle = old_lines
        .iter()
        .map(|s| normalize_unicode_line(s))
        .collect::<Vec<_>>()
        .join("\n");
    let win = old_lines.len().min(orig_lines.len()).max(1);
    let mut best: Option<(usize, f64)> = None;
    for i in 0..=orig_lines.len() - win {
        let cand = orig_lines[i..i + win]
            .iter()
            .map(|s| normalize_unicode_line(s))
            .collect::<Vec<_>>()
            .join("\n");
        let ratio = similar::TextDiff::from_chars(&cand, &needle).ratio() as f64;
        if best.is_none_or(|(_, b)| ratio > b) {
            best = Some((i, ratio));
        }
    }
    let Some((idx, score)) = best else {
        return (None, String::new());
    };
    if score < 0.25 {
        return (None, String::new());
    }
    let start = idx.saturating_sub(2);
    let end = (idx + win + 2).min(orig_lines.len());
    let mut out = String::new();
    for (offset, line) in orig_lines[start..end].iter().enumerate() {
        out.push_str(&format!("{}: {line}\n", start + offset + 1));
    }
    (Some(idx + 1), out)
}

fn byte_offset_to_1based_line(text: &str, byte_offset: usize) -> usize {
    text[..byte_offset.min(text.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

fn split_lines_vec(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    trimmed.split('\n').map(str::to_string).collect()
}

fn normalize_unicode_line(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.trim().chars() {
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
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Atomically writes `bytes` to `target` using an exclusive sibling temp file, preserving existing
/// file permissions, `sync_all`, and atomic `rename` (zero torn writes on crash).
pub fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let existing_perms = std::fs::metadata(target).ok().map(|m| m.permissions());
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp_path = parent.join(format!(".{file_name}.nexus_tmp_{}", ulid::Ulid::new()));

    let write_res = (|| -> Result<(), std::io::Error> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Some(perms) = existing_perms {
            let _ = std::fs::set_permissions(&tmp_path, perms);
        }
        std::fs::rename(&tmp_path, target)?;
        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ToolError::Io(err));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn edit_v2_supports_inline_substring_crlf_indent_fuzzy_and_ambiguity_lines() {
        // 1. Inline substring (previously failed 3/5 times in nexus.db!)
        let sh = "curl -fsS http://127.0.0.1:3425/edge-healthz || exit 1\n";
        let res = apply_edit_v2(
            "auto-update.sh",
            sh,
            "http://127.0.0.1:3425/edge-healthz",
            "http://127.0.0.1:3333/healthz",
            false,
        )
        .unwrap();
        assert_eq!(res.match_tier, MatchTier::Exact);
        assert!(res.new_content.contains("http://127.0.0.1:3333/healthz"));

        // 2. Indentation-flexible match preserves target block indentation
        let rs = "fn demo() {\n        let a = 1;\n        let b = 2;\n}\n";
        let res = apply_edit_v2(
            "demo.rs",
            rs,
            "let a = 1;\nlet b = 2;",
            "let a = 10;\nlet b = 20;",
            false,
        )
        .unwrap();
        assert_eq!(res.match_tier, MatchTier::TrimmedWhitespace);
        assert!(res.new_content.contains("        let a = 10;\n        let b = 20;\n"));

        // 3. Ambiguity reports exact 1-based line numbers
        let dup = "alpha\ntarget()\nbeta\ntarget()\n";
        let err = apply_edit_v2("dup.rs", dup, "target()", "fixed()", false).unwrap_err();
        assert_eq!(err.code, "FS_AMBIGUOUS_EDIT");
        assert_eq!(err.details["match_lines"], json!([2, 4]));

        // 4. replace_all updates all occurrences cleanly
        let all = apply_edit_v2("dup.rs", dup, "target()", "fixed()", true).unwrap();
        assert_eq!(all.replacements, 2);
        assert_eq!(all.new_content, "alpha\nfixed()\nbeta\nfixed()\n");

        // 5. Not found returns nearest snippet preview
        let miss = apply_edit_v2("demo.rs", rs, "let a = 999;\nlet b = 2;", "x", false).unwrap_err();
        assert_eq!(miss.code, "FS_EDIT_NOT_FOUND");
        assert!(miss.details["nearest_line"].as_u64().is_some());
    }

    #[test]
    fn write_file_atomic_preserves_permissions_and_observation_ledger_detects_staleness() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("script.sh");
        write_file_atomic(&file, b"#!/bin/sh\necho v1\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();

        let sid = SessionId::new();
        let ledger = SessionObservationLedger::new();
        let h1 = blake3::hash(b"#!/bin/sh\necho v1\n").to_hex().to_string();
        ledger.record(&sid, &file, h1.clone(), 18);
        assert!(ledger.check_version(&sid, &file, &h1, true).is_ok());

        write_file_atomic(&file, b"#!/bin/sh\necho v2\n").unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);

        let h2 = blake3::hash(b"#!/bin/sh\necho v2\n").to_hex().to_string();
        let stale = ledger.check_version(&sid, &file, &h2, true).unwrap_err();
        assert_eq!(stale.code, "FS_STALE_VERSION");
    }
}

//! `oh-my-pi`-inspired Hashline Engine.
//!
//! Anchors every 1-based source line with a 4-hex-character BLAKE3 content tag (`12#a3f9| code`),
//! cutting edit tool output tokens by 40-65% while preventing stale line-number edits from
//! corrupting drifted files.

use crate::error::ToolError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default +/- line window searched when exact line tags shifted due to non-conflicting edits.
pub const DEFAULT_RELOCATION_WINDOW: usize = 24;

/// Computes a deterministic 4-hex-char BLAKE3 tag for a single line (ignoring trailing `\r`).
pub fn hashline_tag(line: &str) -> String {
    let clean = line.strip_suffix('\r').unwrap_or(line);
    let digest = blake3::hash(clean.as_bytes());
    let bytes = digest.as_bytes();
    format!("{:02x}{:02x}", bytes[0], bytes[1])
}

/// Renders a 1-based inclusive line slice of `content` in canonical Hashline format:
/// `12#a3f9| fn example() {`
pub fn format_with_hashlines(
    content: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
) -> String {
    let lines: Vec<&str> = split_logical_lines(content);
    if lines.is_empty() {
        return String::new();
    }
    let s = start_line.unwrap_or(1).max(1);
    let e = end_line.unwrap_or(lines.len()).min(lines.len());
    if s > e || s > lines.len() {
        return String::new();
    }
    let mut out = String::new();
    for line_no in s..=e {
        let raw = lines[line_no - 1];
        let tag = hashline_tag(raw);
        out.push_str(&format!("{line_no}#{tag}| {raw}\n"));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HashlineEditOp {
    ReplaceSpan {
        start_line: usize,
        start_tag: String,
        end_line: usize,
        end_tag: String,
        replacement: String,
    },
    InsertAfter {
        anchor_line: usize,
        anchor_tag: String,
        content: String,
    },
    InsertBefore {
        anchor_line: usize,
        anchor_tag: String,
        content: String,
    },
    DeleteSpan {
        start_line: usize,
        start_tag: String,
        end_line: usize,
        end_tag: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HashlineApplyReport {
    pub new_content: String,
    pub relocated_ops: usize,
}

#[derive(Debug, Clone)]
struct ResolvedEdit {
    /// 0-based inclusive start index (for pure insert_before at line 0, uses special handling)
    start_idx: usize,
    /// 0-based exclusive end index (`start_idx == end_idx` for pure insertions)
    end_idx: usize,
    /// Order key among operations at the same index
    order_rank: usize,
    replacement_lines: Vec<String>,
    relocated: bool,
}

pub fn apply_hashline_ops(
    path_label: &str,
    original: &str,
    ops: &[HashlineEditOp],
    relocation_window: usize,
) -> Result<HashlineApplyReport, ToolError> {
    if ops.is_empty() {
        return Err(ToolError::PatchMatchFailed {
            path: path_label.to_string(),
            snippet: "hashline `ops` must be a non-empty JSON array".to_string(),
        });
    }

    let uses_crlf = original.contains("\r\n");
    let had_trailing_newline = original.ends_with('\n');
    let lines: Vec<&str> = split_logical_lines(original);
    let total = lines.len();

    let mut resolved: Vec<ResolvedEdit> = Vec::with_capacity(ops.len());

    for (order_rank, op) in ops.iter().enumerate() {
        match op {
            HashlineEditOp::ReplaceSpan {
                start_line,
                start_tag,
                end_line,
                end_tag,
                replacement,
            } => {
                let (s_idx, e_idx, relocated) = resolve_span(
                    path_label,
                    &lines,
                    *start_line,
                    start_tag,
                    *end_line,
                    end_tag,
                    relocation_window,
                )?;
                resolved.push(ResolvedEdit {
                    start_idx: s_idx,
                    end_idx: e_idx + 1,
                    order_rank,
                    replacement_lines: split_replacement_lines(replacement),
                    relocated,
                });
            }
            HashlineEditOp::DeleteSpan {
                start_line,
                start_tag,
                end_line,
                end_tag,
            } => {
                let (s_idx, e_idx, relocated) = resolve_span(
                    path_label,
                    &lines,
                    *start_line,
                    start_tag,
                    *end_line,
                    end_tag,
                    relocation_window,
                )?;
                resolved.push(ResolvedEdit {
                    start_idx: s_idx,
                    end_idx: e_idx + 1,
                    order_rank,
                    replacement_lines: Vec::new(),
                    relocated,
                });
            }
            HashlineEditOp::InsertAfter {
                anchor_line,
                anchor_tag,
                content,
            } => {
                let (a_idx, _, relocated) = resolve_span(
                    path_label,
                    &lines,
                    *anchor_line,
                    anchor_tag,
                    *anchor_line,
                    anchor_tag,
                    relocation_window,
                )?;
                resolved.push(ResolvedEdit {
                    start_idx: a_idx + 1,
                    end_idx: a_idx + 1,
                    order_rank,
                    replacement_lines: split_replacement_lines(content),
                    relocated,
                });
            }
            HashlineEditOp::InsertBefore {
                anchor_line,
                anchor_tag,
                content,
            } => {
                let (a_idx, _, relocated) = resolve_span(
                    path_label,
                    &lines,
                    *anchor_line,
                    anchor_tag,
                    *anchor_line,
                    anchor_tag,
                    relocation_window,
                )?;
                resolved.push(ResolvedEdit {
                    start_idx: a_idx,
                    end_idx: a_idx,
                    order_rank,
                    replacement_lines: split_replacement_lines(content),
                    relocated,
                });
            }
        }
    }

    // Sort ascending by (start_idx, end_idx, order_rank) to check non-overlap cleanly.
    resolved.sort_by_key(|r| (r.start_idx, r.end_idx, r.order_rank));
    for pair in resolved.windows(2) {
        let prev = &pair[0];
        let next = &pair[1];
        if prev.end_idx > next.start_idx
            || (prev.start_idx == next.start_idx && prev.end_idx > prev.start_idx)
        {
            return Err(ToolError::OverlappingEditSpans {
                path: path_label.to_string(),
            });
        }
    }

    let relocated_ops = resolved.iter().filter(|r| r.relocated).count();
    let mut result_lines: Vec<String> = Vec::with_capacity(total + 16);
    let mut cursor = 0usize;

    for edit in &resolved {
        while cursor < edit.start_idx {
            result_lines.push(lines[cursor].to_string());
            cursor += 1;
        }
        result_lines.extend(edit.replacement_lines.iter().cloned());
        cursor = edit.end_idx;
    }
    while cursor < total {
        result_lines.push(lines[cursor].to_string());
        cursor += 1;
    }

    let sep = if uses_crlf { "\r\n" } else { "\n" };
    let mut joined = result_lines.join(sep);
    if (had_trailing_newline || original.is_empty()) && !joined.is_empty() {
        joined.push_str(sep);
    }

    Ok(HashlineApplyReport {
        new_content: joined,
        relocated_ops,
    })
}

fn resolve_span(
    path_label: &str,
    lines: &[&str],
    start_line: usize,
    start_tag: &str,
    end_line: usize,
    end_tag: &str,
    relocation_window: usize,
) -> Result<(usize, usize, bool), ToolError> {
    if start_line == 0 || end_line == 0 || start_line > end_line || lines.is_empty() {
        return Err(ToolError::InvalidLineSpan {
            start_line,
            end_line,
            total_lines: lines.len(),
        });
    }
    let span_len = end_line - start_line;
    let norm_start = start_tag
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase();
    let norm_end = end_tag.trim().trim_start_matches('#').to_ascii_lowercase();

    // 1. Try exact 1-based anchor first.
    if end_line <= lines.len() {
        let actual_s = hashline_tag(lines[start_line - 1]);
        let actual_e = hashline_tag(lines[end_line - 1]);
        if actual_s == norm_start && actual_e == norm_end {
            return Ok((start_line - 1, end_line - 1, false));
        }
    }

    // 2. Try bounded anti-drift relocation only if a UNIQUE matching span exists within +/- window.
    if relocation_window > 0 && span_len < lines.len() {
        let center = (start_line - 1).min(lines.len().saturating_sub(1 + span_len));
        let min_s = center.saturating_sub(relocation_window);
        let max_s = (center + relocation_window).min(lines.len() - 1 - span_len);
        let mut candidates = Vec::new();
        for cand_s in min_s..=max_s {
            let cand_e = cand_s + span_len;
            if hashline_tag(lines[cand_s]) == norm_start && hashline_tag(lines[cand_e]) == norm_end
            {
                candidates.push((cand_s, cand_e));
            }
        }
        if candidates.len() == 1 {
            let (cs, ce) = candidates[0];
            return Ok((cs, ce, true));
        }
    }

    // 3. Report deterministic drift conflict with fresh surrounding Hashlines.
    let probe_line = start_line.clamp(1, lines.len());
    let actual_tag = hashline_tag(lines[probe_line - 1]);
    let ctx_start = probe_line.saturating_sub(3).max(1);
    let ctx_end = (probe_line + 3).min(lines.len());
    let mut fresh_context = String::new();
    for ln in ctx_start..=ctx_end {
        let t = hashline_tag(lines[ln - 1]);
        fresh_context.push_str(&format!("{ln}#{t}| {}\n", lines[ln - 1]));
    }

    Err(ToolError::HashlineDriftConflict {
        path: path_label.to_string(),
        line: start_line,
        expected_tag: norm_start,
        actual_tag,
        fresh_context,
    })
}

fn split_logical_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
    trimmed
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

fn split_replacement_lines(replacement: &str) -> Vec<String> {
    if replacement.is_empty() {
        return Vec::new();
    }
    let trimmed = replacement.strip_suffix('\n').unwrap_or(replacement);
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
    fn empty_hashline_ops_are_rejected() {
        let error = apply_hashline_ops("x.rs", "x\n", &[], DEFAULT_RELOCATION_WINDOW)
            .expect_err("empty ops must not be a successful no-op");
        assert!(error.to_string().contains("ops"));
    }
}

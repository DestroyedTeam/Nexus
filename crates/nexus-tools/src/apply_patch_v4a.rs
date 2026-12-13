//! Codex V4A `apply_patch` parser and atomic multi-file executor (Create / Update / Move / Delete).
//!
//! Zero JSON escaping or BLAKE3 hash tax for the model: parses V4A patch text, applies each hunk
//! via `seek_sequence` 4-tier matching, stages all mutations, commits atomically with `write_file_atomic`,
//! and rolls back every touched file in reverse order on any error.

use crate::edit_v2::write_file_atomic;
use crate::seek_sequence::{MatchTier, SeekError, seek_sequence};
use serde::{Deserialize, Serialize};
use similar::TextDiff;
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum V4aFileOp {
    Add {
        path: String,
        content: String,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        move_to: Option<String>,
        hunks: Vec<V4aUpdateHunk>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V4aUpdateHunk {
    pub change_context: Option<String>,
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
    pub is_end_of_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V4aAppliedFile {
    pub path: String,
    pub moved_to: Option<String>,
    pub action: String,
    pub pre_blake3: Option<String>,
    pub post_blake3: Option<String>,
    pub unified_diff: String,
    pub tiers_used: Vec<MatchTier>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V4aPatchReceipt {
    pub files: Vec<V4aAppliedFile>,
}

/// Parses Codex V4A patch text into structured file operations.
pub fn parse_v4a_patch(raw: &str) -> Result<Vec<V4aFileOp>, String> {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut i = 0usize;

    // Skip optional leading whitespace / `*** Begin Patch`
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    if i < lines.len() && lines[i].trim() == "*** Begin Patch" {
        i += 1;
    }

    let mut ops = Vec::new();
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if trimmed == "*** End Patch" {
            break;
        }

        if let Some(path) = trimmed.strip_prefix("*** Add File: ") {
            let path = path.trim().to_string();
            if path.is_empty() {
                return Err("V4A patch: `*** Add File:` requires a non-empty path".into());
            }
            i += 1;
            let mut added = Vec::new();
            while i < lines.len() && !lines[i].starts_with("*** ") {
                if let Some(rest) = lines[i].strip_prefix('+') {
                    added.push(rest);
                } else {
                    return Err(format!(
                        "V4A patch: expected '+' line inside `*** Add File: {path}` at line {}",
                        i + 1
                    ));
                }
                i += 1;
            }
            let mut content = added.join("\n");
            if !added.is_empty() {
                content.push('\n');
            }
            ops.push(V4aFileOp::Add { path, content });
            continue;
        }

        if let Some(path) = trimmed.strip_prefix("*** Delete File: ") {
            let path = path.trim().to_string();
            if path.is_empty() {
                return Err("V4A patch: `*** Delete File:` requires a non-empty path".into());
            }
            i += 1;
            ops.push(V4aFileOp::Delete { path });
            continue;
        }

        if let Some(path) = trimmed.strip_prefix("*** Update File: ") {
            let path = path.trim().to_string();
            if path.is_empty() {
                return Err("V4A patch: `*** Update File:` requires a non-empty path".into());
            }
            i += 1;
            let mut move_to = None;
            if i < lines.len()
                && let Some(dest) = lines[i].trim().strip_prefix("*** Move to: ")
            {
                let dest = dest.trim().to_string();
                if !dest.is_empty() {
                    move_to = Some(dest);
                }
                i += 1;
            }

            let mut hunks = Vec::new();
            while i < lines.len() && !lines[i].starts_with("*** ") {
                let mut context = None;
                if let Some(header) = lines[i].strip_prefix("@@") {
                    let h = header.trim();
                    if !h.is_empty() {
                        context = Some(h.to_string());
                    }
                    i += 1;
                }
                let mut old_lines = Vec::new();
                let mut new_lines = Vec::new();
                let mut is_eof = false;
                while i < lines.len()
                    && !lines[i].starts_with("*** ")
                    && !lines[i].starts_with("@@")
                {
                    let l = lines[i];
                    if l.trim() == "*** End of File" {
                        is_eof = true;
                        i += 1;
                        break;
                    }
                    if let Some(rest) = l.strip_prefix(' ') {
                        old_lines.push(rest.to_string());
                        new_lines.push(rest.to_string());
                    } else if let Some(rest) = l.strip_prefix('-') {
                        old_lines.push(rest.to_string());
                    } else if let Some(rest) = l.strip_prefix('+') {
                        new_lines.push(rest.to_string());
                    } else if l.is_empty() {
                        old_lines.push(String::new());
                        new_lines.push(String::new());
                    } else {
                        return Err(format!(
                            "V4A patch: unexpected line prefix in `*** Update File: {path}` at line {}: {l:?}",
                            i + 1
                        ));
                    }
                    i += 1;
                }
                if !old_lines.is_empty() || !new_lines.is_empty() {
                    hunks.push(V4aUpdateHunk {
                        change_context: context,
                        old_lines,
                        new_lines,
                        is_end_of_file: is_eof,
                    });
                }
            }
            if hunks.is_empty() && move_to.is_none() {
                return Err(format!(
                    "V4A patch: `*** Update File: {path}` contains no hunks and no `*** Move to:` directive"
                ));
            }
            ops.push(V4aFileOp::Update {
                path,
                move_to,
                hunks,
            });
            continue;
        }

        return Err(format!(
            "V4A patch: unexpected directive at line {}: {trimmed:?}",
            i + 1
        ));
    }

    if ops.is_empty() {
        return Err("V4A patch contains no file operations".into());
    }
    Ok(ops)
}

struct StagedMutation {
    display_path: String,
    moved_to_display: Option<String>,
    action: &'static str,
    src_path: PathBuf,
    dst_path: Option<PathBuf>,
    pre_bytes: Option<Vec<u8>>,
    pre_blake3: Option<String>,
    post_bytes: Option<Vec<u8>>,
    post_blake3: Option<String>,
    unified_diff: String,
    tiers_used: Vec<MatchTier>,
}

/// Applies a parsed or raw Codex V4A patch atomically across all referenced files, validating
/// every source and destination path via `resolve_write_path`.
pub fn execute_v4a_patch<F>(
    raw_patch: &str,
    mut resolve_write_path: F,
) -> Result<V4aPatchReceipt, String>
where
    F: FnMut(&str) -> Result<PathBuf, String>,
{
    let ops = parse_v4a_patch(raw_patch)?;
    let mut touched = BTreeSet::new();
    let mut staged: Vec<StagedMutation> = Vec::with_capacity(ops.len());

    // Phase 1: Validate every path, read existing bytes, compute patched bytes in memory.
    for op in ops {
        match op {
            V4aFileOp::Add { path, content } => {
                let target = resolve_write_path(&path)?;
                if !touched.insert(target.clone()) {
                    return Err(format!("duplicate path in patch: '{path}'"));
                }
                if target.exists() {
                    return Err(format!(
                        "cannot `*** Add File: {path}` because file already exists; use `*** Update File:` instead"
                    ));
                }
                let post_bytes = content.into_bytes();
                let post_blake3 = blake3::hash(&post_bytes).to_hex().to_string();
                let diff = TextDiff::from_lines("", std::str::from_utf8(&post_bytes).unwrap_or(""))
                    .unified_diff()
                    .header("/dev/null", &format!("b/{path}"))
                    .to_string();
                staged.push(StagedMutation {
                    display_path: path,
                    moved_to_display: None,
                    action: "add",
                    src_path: target,
                    dst_path: None,
                    pre_bytes: None,
                    pre_blake3: None,
                    post_bytes: Some(post_bytes),
                    post_blake3: Some(post_blake3),
                    unified_diff: diff,
                    tiers_used: Vec::new(),
                });
            }
            V4aFileOp::Delete { path } => {
                let target = resolve_write_path(&path)?;
                if !touched.insert(target.clone()) {
                    return Err(format!("duplicate path in patch: '{path}'"));
                }
                if !target.exists() {
                    return Err(format!("cannot `*** Delete File: {path}`: file does not exist"));
                }
                let pre_bytes = std::fs::read(&target)
                    .map_err(|e| format!("failed to read '{path}': {e}"))?;
                let pre_blake3 = blake3::hash(&pre_bytes).to_hex().to_string();
                let diff = TextDiff::from_lines(std::str::from_utf8(&pre_bytes).unwrap_or(""), "")
                    .unified_diff()
                    .header(&format!("a/{path}"), "/dev/null")
                    .to_string();
                staged.push(StagedMutation {
                    display_path: path,
                    moved_to_display: None,
                    action: "delete",
                    src_path: target,
                    dst_path: None,
                    pre_bytes: Some(pre_bytes),
                    pre_blake3: Some(pre_blake3),
                    post_bytes: None,
                    post_blake3: None,
                    unified_diff: diff,
                    tiers_used: Vec::new(),
                });
            }
            V4aFileOp::Update {
                path,
                move_to,
                hunks,
            } => {
                let src = resolve_write_path(&path)?;
                if !touched.insert(src.clone()) {
                    return Err(format!("duplicate path in patch: '{path}'"));
                }
                if !src.exists() {
                    return Err(format!("cannot `*** Update File: {path}`: file does not exist"));
                }
                let dst = if let Some(ref dest_rel) = move_to {
                    let d = resolve_write_path(dest_rel)?;
                    if d != src && !touched.insert(d.clone()) {
                        return Err(format!("duplicate destination path in patch: '{dest_rel}'"));
                    }
                    Some(d)
                } else {
                    None
                };
                let pre_bytes = std::fs::read(&src)
                    .map_err(|e| format!("failed to read '{path}': {e}"))?;
                let pre_text = std::str::from_utf8(&pre_bytes)
                    .map_err(|_| format!("cannot patch binary file '{path}'"))?;
                let pre_blake3 = blake3::hash(&pre_bytes).to_hex().to_string();

                let (new_text, tiers_used) = apply_v4a_hunks(&path, pre_text, &hunks)?;
                let post_bytes = new_text.as_bytes().to_vec();
                let post_blake3 = blake3::hash(&post_bytes).to_hex().to_string();
                let diff = TextDiff::from_lines(pre_text, &new_text)
                    .unified_diff()
                    .header(
                        &format!("a/{path}"),
                        &format!("b/{}", move_to.as_deref().unwrap_or(&path)),
                    )
                    .to_string();
                staged.push(StagedMutation {
                    display_path: path,
                    moved_to_display: move_to,
                    action: if dst.is_some() { "move" } else { "update" },
                    src_path: src,
                    dst_path: dst,
                    pre_bytes: Some(pre_bytes),
                    pre_blake3: Some(pre_blake3),
                    post_bytes: Some(post_bytes),
                    post_blake3: Some(post_blake3),
                    unified_diff: diff,
                    tiers_used,
                });
            }
        }
    }

    // Phase 2: Commit with reverse-order rollback on any I/O fault.
    for (committed, item) in staged.iter().enumerate() {
        let res: Result<(), String> = match item.action {
            "add" | "update" => {
                let bytes = item.post_bytes.as_deref().unwrap_or(&[]);
                write_file_atomic(&item.src_path, bytes).map_err(|e| e.to_string())
            }
            "delete" => std::fs::remove_file(&item.src_path)
                .map_err(|e| format!("delete '{}' failed: {e}", item.display_path)),
            "move" => {
                let dst = item.dst_path.as_ref().unwrap_or(&item.src_path);
                let bytes = item.post_bytes.as_deref().unwrap_or(&[]);
                write_file_atomic(dst, bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|_| {
                        if *dst != item.src_path {
                            std::fs::remove_file(&item.src_path)
                                .map_err(|e| format!("remove moved source '{}' failed: {e}", item.display_path))
                        } else {
                            Ok(())
                        }
                    })
            }
            _ => Ok(()),
        };
        if let Err(err) = res {
            // Reverse rollback of all previously committed entries
            for prev in staged[..committed].iter().rev() {
                match prev.action {
                    "add" => {
                        let _ = std::fs::remove_file(&prev.src_path);
                    }
                    "delete" | "update" => {
                        if let Some(ref pre) = prev.pre_bytes {
                            let _ = write_file_atomic(&prev.src_path, pre);
                        }
                    }
                    "move" => {
                        if let Some(ref pre) = prev.pre_bytes {
                            let _ = write_file_atomic(&prev.src_path, pre);
                        }
                        if let Some(ref dst) = prev.dst_path
                            && *dst != prev.src_path
                        {
                            let _ = std::fs::remove_file(dst);
                        }
                    }
                    _ => {}
                }
            }
            return Err(format!(
                "apply_patch aborted on '{}' ({err}); rolled back {committed} file(s)",
                item.display_path
            ));
        }
    }

    Ok(V4aPatchReceipt {
        files: staged
            .into_iter()
            .map(|s| V4aAppliedFile {
                path: s.display_path,
                moved_to: s.moved_to_display,
                action: s.action.to_string(),
                pre_blake3: s.pre_blake3,
                post_blake3: s.post_blake3,
                unified_diff: s.unified_diff,
                tiers_used: s.tiers_used,
            })
            .collect(),
    })
}

fn apply_v4a_hunks(
    path_label: &str,
    original: &str,
    hunks: &[V4aUpdateHunk],
) -> Result<(String, Vec<MatchTier>), String> {
    let uses_crlf = original.contains("\r\n");
    let had_trailing_nl = original.ends_with('\n');
    let orig_lf = if uses_crlf {
        original.replace("\r\n", "\n")
    } else {
        original.to_string()
    };
    let mut lines: Vec<String> = if orig_lf.is_empty() {
        Vec::new()
    } else {
        orig_lf
            .strip_suffix('\n')
            .unwrap_or(&orig_lf)
            .split('\n')
            .map(str::to_string)
            .collect()
    };
    let mut tiers = Vec::with_capacity(hunks.len());

    for (hidx, hunk) in hunks.iter().enumerate() {
        if hunk.old_lines.is_empty() {
            // Pure insertion (either at end of file or after change_context line)
            let insert_at = if hunk.is_end_of_file {
                lines.len()
            } else if let Some(ref ctx) = hunk.change_context {
                lines
                    .iter()
                    .position(|l| l.contains(ctx.as_str()))
                    .map(|p| p + 1)
                    .unwrap_or(lines.len())
            } else {
                lines.len()
            };
            lines.splice(insert_at..insert_at, hunk.new_lines.clone());
            tiers.push(MatchTier::Exact);
            continue;
        }

        let near_line = hunk.change_context.as_deref().and_then(|ctx| {
            lines
                .iter()
                .position(|l| l.contains(ctx))
                .map(|p| p + 1)
        });

        match seek_sequence(&lines, &hunk.old_lines, near_line) {
            Ok((idx, tier)) => {
                lines.splice(idx..idx + hunk.old_lines.len(), hunk.new_lines.clone());
                tiers.push(tier);
            }
            Err(SeekError::NotFound) => {
                let preview = hunk
                    .old_lines
                    .first()
                    .map(String::as_str)
                    .unwrap_or("<empty>");
                return Err(format!(
                    "V4A hunk #{} did not match in '{path_label}' (first line: {preview:?})",
                    hidx + 1
                ));
            }
            Err(SeekError::Ambiguous(count)) => {
                return Err(format!(
                    "V4A hunk #{} matched {count} ambiguous locations in '{path_label}'; add more context lines or an `@@ <symbol>` header",
                    hidx + 1
                ));
            }
        }
    }

    let sep = if uses_crlf { "\r\n" } else { "\n" };
    let mut out = lines.join(sep);
    if (had_trailing_nl || original.is_empty()) && !out.is_empty() {
        out.push_str(sep);
    }
    Ok((out, tiers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn v4a_patch_creates_updates_moves_and_deletes_atomically() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("old.rs"), "pub fn a() -> i32 {\n    1\n}\n").unwrap();
        std::fs::write(tmp.path().join("obsolete.txt"), "bye\n").unwrap();

        let patch = r#"*** Begin Patch
*** Add File: created.rs
+pub const HI: &str = "nexus";
*** Update File: old.rs
*** Move to: renamed.rs
@@ pub fn a()
 pub fn a() -> i32 {
-    1
+    42
 }
*** Delete File: obsolete.txt
*** End Patch"#;

        let receipt = execute_v4a_patch(patch, |rel| Ok(tmp.path().join(rel))).unwrap();
        assert_eq!(receipt.files.len(), 3);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("created.rs")).unwrap(),
            "pub const HI: &str = \"nexus\";\n"
        );
        assert!(!tmp.path().join("old.rs").exists());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("renamed.rs")).unwrap(),
            "pub fn a() -> i32 {\n    42\n}\n"
        );
        assert!(!tmp.path().join("obsolete.txt").exists());
    }
}

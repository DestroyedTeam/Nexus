//! Pure-Rust zero-regex-backtracking path glob matcher (`*`, `**`, `?`) and `O(stat)`
//! workspace evidence anchor existence validator.

use std::path::{Component, Path};

/// Match a single path segment (no `'/'`) against a segment pattern supporting `*` and `?`
/// using an iterative two-pointer state machine (`O(|text| * |pattern|)` worst case, zero recursion).
fn segment_matches(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();

    let mut ti = 0usize;
    let mut pi = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut match_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

fn split_normalized_segments(raw: &str) -> Vec<String> {
    let normalized = raw.trim().replace('\\', "/");
    let trimmed = normalized
        .strip_prefix("./")
        .unwrap_or(&normalized)
        .trim_matches('/');

    if trimmed.is_empty() {
        return Vec::new();
    }

    trimmed
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .map(str::to_owned)
        .collect()
}

/// Match `rel_path` against a single glob pattern supporting `*` (intra-segment),
/// `**` (zero or more directory segments), and `?` (single non-separator character),
/// with zero regex compilation and zero exponential backtracking.
pub fn path_matches_glob(rel_path: &str, glob: &str) -> bool {
    let p_segs = split_normalized_segments(rel_path);
    let g_segs = split_normalized_segments(glob);

    if p_segs.is_empty() || g_segs.is_empty() {
        return false;
    }

    let mut pi = 0usize;
    let mut gi = 0usize;
    let mut doublestar_gi: Option<usize> = None;
    let mut match_pi = 0usize;

    while pi < p_segs.len() {
        if gi < g_segs.len() && g_segs[gi] == "**" {
            doublestar_gi = Some(gi);
            match_pi = pi;
            gi += 1;
        } else if gi < g_segs.len() && segment_matches(&p_segs[pi], &g_segs[gi]) {
            pi += 1;
            gi += 1;
        } else if let Some(ds) = doublestar_gi {
            gi = ds + 1;
            match_pi += 1;
            pi = match_pi;
        } else {
            return false;
        }
    }

    while gi < g_segs.len() && g_segs[gi] == "**" {
        gi += 1;
    }

    gi == g_segs.len()
}

/// Returns `true` if `rel_path` matches at least one glob pattern in `globs`.
pub fn path_matches_any_glob(rel_path: &str, globs: &[String]) -> bool {
    globs.iter().any(|glob| path_matches_glob(rel_path, glob))
}

fn is_symbolic_anchor(anchor: &str) -> bool {
    anchor.is_empty()
        || anchor.eq_ignore_ascii_case("user_explicit")
        || anchor.eq_ignore_ascii_case("global")
}

fn is_line_or_col_suffix(suffix: &str) -> bool {
    if suffix.is_empty() {
        return false;
    }
    // Matches `:42`, `:10-20`, `:L10-L20`, `:42:8` (stripped iteratively from right).
    let stripped = suffix.strip_prefix('L').unwrap_or(suffix);
    !stripped.is_empty()
        && stripped.bytes().any(|b| b.is_ascii_digit())
        && stripped
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-' || b == b'L')
}

/// Strip optional `#L10-L20` fragment or `:42` / `:10-20` / `:42:5` line-range suffixes
/// from a file-based evidence anchor.
pub fn strip_anchor_line_suffix(anchor: &str) -> &str {
    let trimmed = anchor.trim();
    let without_hash = trimmed.split('#').next().unwrap_or(trimmed).trim();

    let mut clean = without_hash;
    while let Some((left, right)) = clean.rsplit_once(':') {
        if !left.is_empty() && is_line_or_col_suffix(right) {
            clean = left;
        } else {
            break;
        }
    }
    clean.trim()
}

/// Verify in `O(stat)` (`std::fs::metadata`) whether a memory's `evidence_anchor` still exists
/// under `workspace_root`.
///
/// - Empty anchors (`""`) or symbolic non-file anchors (`"user_explicit"`, `"global"`) return `true`.
/// - File anchors strip optional `#L10-L20` or `:42` line suffixes, reject parent-dir (`..`) escapes,
///   and check `std::fs::metadata(workspace_root.join(clean_rel_path)).is_ok()`.
pub fn verify_evidence_anchor_exists(workspace_root: &Path, anchor: &str) -> bool {
    let trimmed = anchor.trim();
    if is_symbolic_anchor(trimmed) {
        return true;
    }

    let clean_rel = strip_anchor_line_suffix(trimmed);
    if clean_rel.is_empty() {
        return false;
    }

    let normalized = clean_rel.strip_prefix("./").unwrap_or(clean_rel);
    let rel_path = Path::new(normalized);

    // Reject absolute paths (unless already inside workspace_root) and `..` traversal components.
    if rel_path.is_absolute() {
        if !rel_path.starts_with(workspace_root) {
            return false;
        }
        return std::fs::metadata(rel_path).is_ok();
    }

    if rel_path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
    {
        return false;
    }

    std::fs::metadata(workspace_root.join(rel_path)).is_ok()
}

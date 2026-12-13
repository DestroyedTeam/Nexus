//! Safe workspace-confined `fs_read` engine with Hashline formatting, BLAKE3 CAS stamps,
//! and anti-truncation media integrity precheck (PNG `IEND`, JPEG `EOI`, WebP `RIFF`, GIF `;` + full decode).

use crate::error::ToolError;
use crate::hashline::format_with_hashlines;
use base64::Engine;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

pub const DEFAULT_MAX_INLINE_BYTES: usize = 40 * 1024; // 40 KiB inline cap before spillover notice
pub const MANAGED_SPILL_DIR_NAME: &str = "nexus-tool-outputs";

/// The only daemon-managed directory that read-only tools may access outside a workspace.
pub fn managed_tool_output_dir() -> PathBuf {
    std::env::temp_dir().join(MANAGED_SPILL_DIR_NAME)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsReadRequest {
    pub path: String,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    #[serde(default = "default_true")]
    pub include_hashlines: bool,
    pub max_inline_bytes: Option<usize>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FsReadResponse {
    Text {
        path: String,
        blake3_hex: String,
        total_lines: usize,
        shown_start_line: usize,
        shown_end_line: usize,
        truncated_by_byte_cap: bool,
        rendered: String,
    },
    VerifiedMedia {
        path: String,
        blake3_hex: String,
        mime_type: String,
        width: u32,
        height: u32,
        byte_len: usize,
        base64_data: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MediaIntegrityMeta {
    pub format: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub byte_len: usize,
    pub blake3_hex: String,
}

/// Resolves `candidate` strictly inside `workspace_root`, rejecting `..` escapes and external symlinks.
pub fn resolve_confined_path(workspace_root: &Path, candidate: &str) -> Result<PathBuf, ToolError> {
    let canon_root =
        std::fs::canonicalize(workspace_root).map_err(|_| ToolError::WorkspaceEscape {
            path: candidate.to_string(),
            workspace_root: workspace_root.to_path_buf(),
        })?;

    let raw = Path::new(candidate);
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        canon_root.join(raw)
    };

    // Normalize lexically first to reject obvious `..` escapes even when target does not yet exist.
    let mut normalized = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::Prefix(p) => normalized.push(p.as_os_str()),
            Component::RootDir => normalized.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(ToolError::WorkspaceEscape {
                        path: candidate.to_string(),
                        workspace_root: canon_root,
                    });
                }
            }
            Component::Normal(seg) => normalized.push(seg),
        }
    }

    if !normalized.starts_with(&canon_root) {
        return Err(ToolError::WorkspaceEscape {
            path: candidate.to_string(),
            workspace_root: canon_root,
        });
    }

    // Walk `lstat` (`symlink_metadata`) rather than `exists()` so dangling symlinks pointing
    // outside the workspace are caught immediately instead of acting as a host oracle or escape.
    let mut probe = normalized.as_path();
    let mut tail_segments: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        match std::fs::symlink_metadata(probe) {
            Ok(_meta) => {
                // Entry exists in directory table (including symlinks). `canonicalize` resolves
                // live symlinks and fails on dangling symlinks — both escape cases map to WorkspaceEscape.
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(name) = probe.file_name() {
                    tail_segments.push(name);
                }
                match probe.parent() {
                    Some(p) => probe = p,
                    None => break,
                }
            }
            Err(_) => {
                return Err(ToolError::WorkspaceEscape {
                    path: candidate.to_string(),
                    workspace_root: canon_root,
                });
            }
        }
    }
    let mut resolved = std::fs::canonicalize(probe).map_err(|_| ToolError::WorkspaceEscape {
        path: candidate.to_string(),
        workspace_root: canon_root.clone(),
    })?;
    if !resolved.starts_with(&canon_root) {
        return Err(ToolError::WorkspaceEscape {
            path: candidate.to_string(),
            workspace_root: canon_root,
        });
    }
    for seg in tail_segments.into_iter().rev() {
        resolved.push(seg);
    }
    if !resolved.starts_with(&canon_root) {
        return Err(ToolError::WorkspaceEscape {
            path: candidate.to_string(),
            workspace_root: canon_root,
        });
    }
    Ok(resolved)
}

/// Resolves a read-only path in either the workspace or the daemon's managed spill directory.
/// The spill directory is deliberately separate from `resolve_confined_path`: mutation engines
/// must never inherit this read-only escape hatch.
pub fn resolve_readonly_path(workspace_root: &Path, candidate: &str) -> Result<PathBuf, ToolError> {
    if let Ok(path) = resolve_confined_path(workspace_root, candidate) {
        return Ok(path);
    }

    let spill_root = std::fs::canonicalize(managed_tool_output_dir()).map_err(|_| {
        ToolError::WorkspaceEscape {
            path: candidate.to_string(),
            workspace_root: workspace_root.to_path_buf(),
        }
    })?;
    let raw = Path::new(candidate);
    if !raw.is_absolute() {
        return Err(ToolError::WorkspaceEscape {
            path: candidate.to_string(),
            workspace_root: workspace_root.to_path_buf(),
        });
    }
    let target = std::fs::canonicalize(raw).map_err(|_| ToolError::WorkspaceEscape {
        path: candidate.to_string(),
        workspace_root: spill_root.clone(),
    })?;
    if !target.starts_with(&spill_root) || !target.is_file() {
        return Err(ToolError::WorkspaceEscape {
            path: candidate.to_string(),
            workspace_root: spill_root,
        });
    }
    Ok(target)
}

/// Canonicalize `path` by resolving its deepest existing ancestor (including symlinks and
/// macOS `/var` -> `/private/var`), then appending any non-existent normalized tail components.
pub fn canonicalize_with_deepest_ancestor(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => normalized.push(p.as_os_str()),
            Component::RootDir => normalized.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(seg) => normalized.push(seg),
        }
    }
    let mut probe = normalized.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if std::fs::symlink_metadata(probe).is_ok() {
            if let Ok(mut resolved) = std::fs::canonicalize(probe) {
                for seg in tail.into_iter().rev() {
                    resolved.push(seg);
                }
                return resolved;
            }
            break;
        }
        if let Some(name) = probe.file_name() {
            tail.push(name.to_os_string());
        }
        match probe.parent() {
            Some(p) if p != probe => probe = p,
            _ => break,
        }
    }
    normalized
}

/// Pre-parsed workspace `.nexusignore` matcher so `glob`/`grep` avoid re-reading `.nexusignore`
/// on every visited entry.
pub struct NexusIgnoreMatcher {
    root: PathBuf,
    patterns: Vec<String>,
}

impl NexusIgnoreMatcher {
    pub fn load(workspace_root: &Path) -> Option<Self> {
        let root = std::fs::canonicalize(workspace_root).ok()?;
        let patterns = std::fs::read_to_string(root.join(".nexusignore"))
            .ok()
            .map(|contents| {
                contents
                    .lines()
                    .map(str::trim)
                    .filter(|p| !p.is_empty() && !p.starts_with('#'))
                    .map(|p| p.trim_start_matches('/').to_string())
                    .collect()
            })
            .unwrap_or_default();
        Some(Self { root, patterns })
    }

    pub fn is_ignored(&self, target: &Path) -> bool {
        if self.patterns.is_empty() {
            return false;
        }
        let canonical_target = canonicalize_with_deepest_ancestor(target);
        let Ok(rel) = canonical_target.strip_prefix(&self.root) else {
            return false;
        };
        let relative = rel.to_string_lossy().replace('\\', "/");
        let is_dir = canonical_target.is_dir();
        self.patterns
            .iter()
            .any(|pattern| simple_glob_match(pattern, &relative, is_dir))
    }
}

/// Reject paths matched by workspace-root `.nexusignore` after resolving symlinks and ancestors.
pub fn check_nexusignore(workspace_root: &Path, target: &Path) -> Result<(), ToolError> {
    let root = std::fs::canonicalize(workspace_root).map_err(|_| ToolError::WorkspaceEscape {
        path: target.display().to_string(),
        workspace_root: workspace_root.to_path_buf(),
    })?;
    let canonical_target = canonicalize_with_deepest_ancestor(target);
    let relative = canonical_target
        .strip_prefix(&root)
        .map_err(|_| ToolError::WorkspaceEscape {
            path: target.display().to_string(),
            workspace_root: root.clone(),
        })?
        .to_string_lossy()
        .replace('\\', "/");
    let ignore = root.join(".nexusignore");
    let Ok(contents) = std::fs::read_to_string(ignore) else {
        return Ok(());
    };
    for raw in contents.lines() {
        let pattern = raw.trim();
        if pattern.is_empty() || pattern.starts_with('#') {
            continue;
        }
        let pattern = pattern.trim_start_matches('/');
        if simple_glob_match(pattern, &relative, canonical_target.is_dir()) {
            return Err(ToolError::NexusIgnoreDenied(target.to_path_buf()));
        }
    }
    Ok(())
}

fn simple_glob_match(pattern: &str, path: &str, target_is_dir: bool) -> bool {
    let path = path.trim_start_matches("./");
    if let Some(prefix) = pattern.strip_suffix('/') {
        let pattern: Vec<&str> = prefix.split('/').filter(|s| !s.is_empty()).collect();
        let mut components: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if !target_is_dir { components.pop(); }
        for start in 0..components.len() {
            for end in (start + 1)..=components.len() {
                if glob_path_segments(&pattern, &components[start..end]) { return true; }
            }
        }
        return false;
    }
    if !pattern.contains('/') {
        return path.split('/').any(|part| wildcard_component(pattern, part));
    }
    let patterns: Vec<&str> = pattern.split('/').collect();
    let paths: Vec<&str> = path.split('/').collect();
    glob_path_segments(&patterns, &paths)
}

fn glob_path_segments(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() { return path.is_empty(); }
    if pattern[0] == "**" {
        return (0..=path.len()).any(|skip| glob_path_segments(&pattern[1..], &path[skip..]));
    }
    !path.is_empty() && wildcard_component(pattern[0], path[0]) && glob_path_segments(&pattern[1..], &path[1..])
}

fn wildcard_component(pattern: &str, text: &str) -> bool {
    let (mut p, mut t, mut star, mut retry) = (0usize, 0usize, None, 0usize);
    let pb = pattern.as_bytes();
    let tb = text.as_bytes();
    while t < tb.len() {
        if p < pb.len() && pb[p] == tb[t] {
            p += 1;
            t += 1;
        } else if p < pb.len() && pb[p] == b'*' {
            star = Some(p);
            p += 1;
            retry = t;
        } else if let Some(s) = star {
            p = s + 1;
            retry += 1;
            t = retry;
        } else {
            return false;
        }
    }
    while p < pb.len() && pb[p] == b'*' {
        p += 1;
    }
    p == pb.len()
}

#[derive(Debug, Clone)]
pub struct FsReadEngine {
    workspace_root: PathBuf,
}

impl FsReadEngine {
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
        }
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn read(&self, req: &FsReadRequest) -> Result<FsReadResponse, ToolError> {
        let target = resolve_readonly_path(&self.workspace_root, &req.path)?;
        if let Ok(spill_root) = std::fs::canonicalize(managed_tool_output_dir())
            && target.starts_with(spill_root)
        {
            // Managed spill files are daemon-owned and do not inherit workspace ignore rules.
        } else {
            check_nexusignore(&self.workspace_root, &target)?;
        }
        self.read_resolved(&target, req)
    }

    /// Reads an already policy-verified canonical target path (supporting `PathPolicy`
    /// `allowed_paths` and `FullAccess` unsandboxed reads) and gracefully lists 2-level
    /// directory trees instead of failing with `Is a directory (os error 21)`.
    pub fn read_resolved(
        &self,
        target: &Path,
        req: &FsReadRequest,
    ) -> Result<FsReadResponse, ToolError> {
        if !target.exists() {
            return Err(ToolError::FileNotFound(target.to_path_buf()));
        }
        if target.is_dir() {
            let listing = render_directory_tree_2level(target, 200);
            let blake3_hex = blake3::hash(listing.as_bytes()).to_hex().to_string();
            let total_lines = listing.lines().count();
            return Ok(FsReadResponse::Text {
                path: req.path.clone(),
                blake3_hex,
                total_lines,
                shown_start_line: if total_lines == 0 { 0 } else { 1 },
                shown_end_line: total_lines,
                truncated_by_byte_cap: false,
                rendered: listing,
            });
        }
        let bytes = std::fs::read(target)?;
        let blake3_hex = blake3::hash(&bytes).to_hex().to_string();

        if is_media_path_or_magic(target, &bytes) {
            let meta = verify_media_bytes(target, &bytes)?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            return Ok(FsReadResponse::VerifiedMedia {
                path: req.path.clone(),
                blake3_hex,
                mime_type: meta.mime_type,
                width: meta.width,
                height: meta.height,
                byte_len: bytes.len(),
                base64_data: b64,
            });
        }

        // Guard against arbitrary binary blobs.
        if bytes.iter().take(8192).any(|&b| b == 0) {
            return Err(ToolError::BinaryFileUnsupported(target.to_path_buf()));
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| ToolError::BinaryFileUnsupported(target.to_path_buf()))?;

        let total_lines = if text.is_empty() {
            0
        } else {
            let t = text.strip_suffix('\n').unwrap_or(text);
            t.split('\n').count()
        };
        let s = req.start_line.unwrap_or(1).max(1);
        let e = req
            .end_line
            .unwrap_or(total_lines.max(1))
            .min(total_lines.max(1));

        let mut rendered = if req.include_hashlines {
            format_with_hashlines(text, Some(s), Some(e))
        } else {
            slice_plain_lines(text, s, e)
        };

        let cap = req.max_inline_bytes.unwrap_or(DEFAULT_MAX_INLINE_BYTES);
        let mut truncated = false;
        if rendered.len() > cap {
            // Truncate cleanly at a UTF-8 char & line boundary.
            let mut cut = cap;
            while cut > 0 && !rendered.is_char_boundary(cut) {
                cut -= 1;
            }
            if let Some(nl) = rendered[..cut].rfind('\n') {
                cut = nl + 1;
            }
            rendered.truncate(cut);
            rendered.push_str(&format!(
                "... [truncated inline output > {cap} bytes; file blake3={blake3_hex}]\n"
            ));
            truncated = true;
        }

        let shown_end_line = if total_lines == 0 {
            0
        } else if truncated {
            rendered
                .lines()
                .filter_map(|line| {
                    let digits: String = line
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    digits.parse::<usize>().ok()
                })
                .next_back()
                .unwrap_or_else(|| s.saturating_sub(1))
        } else {
            e
        };

        Ok(FsReadResponse::Text {
            path: req.path.clone(),
            blake3_hex,
            total_lines,
            shown_start_line: if total_lines == 0 { 0 } else { s },
            shown_end_line,
            truncated_by_byte_cap: truncated,
            rendered,
        })
    }
}

/// Lists up to 2 levels of a directory (skipping noisy VCS/build folders) so calling `read` on a
/// directory returns a clean, actionable listing instead of `Is a directory (os error 21)`.
pub fn render_directory_tree_2level(dir: &Path, max_entries: usize) -> String {
    const SKIP: &[&str] = &[".git", "target", "node_modules", "__pycache__", ".DS_Store"];
    let mut lines = vec![format!("[directory] {}", dir.display())];
    let mut emitted = 0usize;
    let Ok(rd) = std::fs::read_dir(dir) else {
        return lines.join("\n");
    };
    let mut top: Vec<(String, PathBuf, bool)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            if SKIP.contains(&name.as_str()) {
                return None;
            }
            let p = e.path();
            let is_dir = e.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
            Some((name, p, is_dir))
        })
        .collect();
    top.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

    for (name, path, is_dir) in top {
        if emitted >= max_entries {
            lines.push(format!("... (truncated at {max_entries} entries)"));
            break;
        }
        if is_dir {
            lines.push(format!("{name}/"));
            emitted += 1;
            if let Ok(sub_rd) = std::fs::read_dir(&path) {
                let mut children: Vec<(String, bool)> = sub_rd
                    .filter_map(Result::ok)
                    .filter_map(|ce| {
                        let cname = ce.file_name().to_str()?.to_string();
                        if SKIP.contains(&cname.as_str()) {
                            return None;
                        }
                        let cdir = ce.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
                        Some((cname, cdir))
                    })
                    .collect();
                children.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                for (cname, cdir) in children.into_iter().take(40) {
                    if emitted >= max_entries {
                        break;
                    }
                    if cdir {
                        lines.push(format!("  {name}/{cname}/"));
                    } else {
                        lines.push(format!("  {name}/{cname}"));
                    }
                    emitted += 1;
                }
            }
        } else {
            lines.push(name);
            emitted += 1;
        }
    }
    lines.join("\n")
}

/// Finds the nearest existing ancestor directory for a missing path and lists up to 12 entries so
/// `ENOENT` tool errors immediately point the model to the right sibling path.
pub fn nearest_existing_ancestor_hint(path: &Path) -> Option<String> {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir.is_dir() {
            let mut entries: Vec<String> = std::fs::read_dir(dir)
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .filter_map(|e| {
                    let name = e.file_name().to_str()?.to_string();
                    let suffix = if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        "/"
                    } else {
                        ""
                    };
                    Some(format!("{name}{suffix}"))
                })
                .collect();
            entries.sort();
            entries.truncate(12);
            return Some(format!(
                "Nearest existing directory: '{}' (entries: [{}])",
                dir.display(),
                entries.join(", ")
            ));
        }
        cur = dir.parent();
    }
    None
}

/// Strictly validates that an image buffer is non-empty, structurally complete up to its format
/// trailer (`IEND` for PNG, `FFD9` for JPEG, exact `RIFF` payload size for WebP, `;` for GIF),
/// and decodes cleanly without truncated scanlines.
pub fn verify_media_bytes(path: &Path, bytes: &[u8]) -> Result<MediaIntegrityMeta, ToolError> {
    if bytes.is_empty() {
        return Err(ToolError::CorruptOrTruncatedMedia {
            path: path.to_path_buf(),
            format: "unknown".to_string(),
            reason: "empty 0-byte media file".to_string(),
        });
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let blake3_hex = blake3::hash(bytes).to_hex().to_string();

    // 1. PNG check
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") || ext == "png" {
        verify_png_framing(path, bytes)?;
        let img =
            image::load_from_memory_with_format(bytes, image::ImageFormat::Png).map_err(|e| {
                ToolError::CorruptOrTruncatedMedia {
                    path: path.to_path_buf(),
                    format: "png".to_string(),
                    reason: format!("PNG pixel decode failed: {e}"),
                }
            })?;
        return Ok(MediaIntegrityMeta {
            format: "png".to_string(),
            mime_type: "image/png".to_string(),
            width: img.width(),
            height: img.height(),
            byte_len: bytes.len(),
            blake3_hex,
        });
    }

    // 2. JPEG check
    if bytes.starts_with(&[0xFF, 0xD8]) || ext == "jpg" || ext == "jpeg" {
        verify_jpeg_framing(path, bytes)?;
        let img =
            image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).map_err(|e| {
                ToolError::CorruptOrTruncatedMedia {
                    path: path.to_path_buf(),
                    format: "jpeg".to_string(),
                    reason: format!("JPEG pixel decode failed: {e}"),
                }
            })?;
        return Ok(MediaIntegrityMeta {
            format: "jpeg".to_string(),
            mime_type: "image/jpeg".to_string(),
            width: img.width(),
            height: img.height(),
            byte_len: bytes.len(),
            blake3_hex,
        });
    }

    // 3. WebP check
    if (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP") || ext == "webp" {
        verify_webp_framing(path, bytes)?;
        let img =
            image::load_from_memory_with_format(bytes, image::ImageFormat::WebP).map_err(|e| {
                ToolError::CorruptOrTruncatedMedia {
                    path: path.to_path_buf(),
                    format: "webp".to_string(),
                    reason: format!("WebP pixel decode failed: {e}"),
                }
            })?;
        return Ok(MediaIntegrityMeta {
            format: "webp".to_string(),
            mime_type: "image/webp".to_string(),
            width: img.width(),
            height: img.height(),
            byte_len: bytes.len(),
            blake3_hex,
        });
    }

    // 4. GIF check
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") || ext == "gif" {
        let (w, h) = verify_gif_framing(path, bytes)?;
        return Ok(MediaIntegrityMeta {
            format: "gif".to_string(),
            mime_type: "image/gif".to_string(),
            width: w,
            height: h,
            byte_len: bytes.len(),
            blake3_hex,
        });
    }

    Err(ToolError::CorruptOrTruncatedMedia {
        path: path.to_path_buf(),
        format: ext,
        reason: "unrecognized or corrupt media header".to_string(),
    })
}

fn verify_png_framing(path: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(ToolError::CorruptOrTruncatedMedia {
            path: path.to_path_buf(),
            format: "png".to_string(),
            reason: "missing 8-byte PNG signature".to_string(),
        });
    }
    let mut offset = 8usize;
    let mut saw_ihdr = false;
    let mut saw_iend = false;
    while offset < bytes.len() {
        if offset + 12 > bytes.len() {
            return Err(ToolError::CorruptOrTruncatedMedia {
                path: path.to_path_buf(),
                format: "png".to_string(),
                reason: "truncated PNG chunk header".to_string(),
            });
        }
        let len = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let chunk_type = &bytes[offset + 4..offset + 8];
        let next = offset
            .checked_add(12)
            .and_then(|v| v.checked_add(len))
            .ok_or_else(|| ToolError::CorruptOrTruncatedMedia {
                path: path.to_path_buf(),
                format: "png".to_string(),
                reason: "PNG chunk length overflow".to_string(),
            })?;
        if next > bytes.len() {
            return Err(ToolError::CorruptOrTruncatedMedia {
                path: path.to_path_buf(),
                format: "png".to_string(),
                reason: format!(
                    "truncated PNG chunk {:?}: needed {} bytes, file ends at {}",
                    std::str::from_utf8(chunk_type).unwrap_or("?"),
                    next,
                    bytes.len()
                ),
            });
        }
        if chunk_type == b"IHDR" {
            saw_ihdr = true;
        }
        if chunk_type == b"IEND" {
            saw_iend = true;
            offset = next;
            break;
        }
        offset = next;
    }
    if !saw_ihdr || !saw_iend || offset != bytes.len() {
        return Err(ToolError::CorruptOrTruncatedMedia {
            path: path.to_path_buf(),
            format: "png".to_string(),
            reason: "missing terminal IEND chunk or trailing garbage".to_string(),
        });
    }
    Ok(())
}

fn verify_jpeg_framing(path: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(ToolError::CorruptOrTruncatedMedia {
            path: path.to_path_buf(),
            format: "jpeg".to_string(),
            reason: "missing JPEG SOI (FFD8) marker".to_string(),
        });
    }
    // Trim trailing NUL/whitespace padding rarely emitted by cameras, then require FFD9 EOI.
    let mut end = bytes.len();
    while end > 2 && matches!(bytes[end - 1], b'\n' | b'\r' | b' ') {
        end -= 1;
    }
    if end < 4 || bytes[end - 2] != 0xFF || bytes[end - 1] != 0xD9 {
        return Err(ToolError::CorruptOrTruncatedMedia {
            path: path.to_path_buf(),
            format: "jpeg".to_string(),
            reason: "missing JPEG EOI (FFD9) trailer — likely truncated write".to_string(),
        });
    }
    Ok(())
}

fn verify_webp_framing(path: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    if bytes.len() < 16 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Err(ToolError::CorruptOrTruncatedMedia {
            path: path.to_path_buf(),
            format: "webp".to_string(),
            reason: "missing RIFF/WEBP header".to_string(),
        });
    }
    let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if riff_size + 8 != bytes.len() {
        return Err(ToolError::CorruptOrTruncatedMedia {
            path: path.to_path_buf(),
            format: "webp".to_string(),
            reason: format!(
                "RIFF declared payload {} bytes (+8), actual file is {} bytes",
                riff_size,
                bytes.len()
            ),
        });
    }
    Ok(())
}

fn verify_gif_framing(path: &Path, bytes: &[u8]) -> Result<(u32, u32), ToolError> {
    let bad = |reason: &str| ToolError::CorruptOrTruncatedMedia {
        path: path.to_path_buf(),
        format: "gif".to_string(),
        reason: reason.to_string(),
    };
    if bytes.len() < 14 || (!bytes.starts_with(b"GIF87a") && !bytes.starts_with(b"GIF89a")) {
        return Err(bad("missing GIF87a/GIF89a header"));
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    if width == 0 || height == 0 {
        return Err(bad("zero logical screen dimensions"));
    }
    let packed = bytes[10];
    let mut pos = 13usize;
    if (packed & 0x80) != 0 {
        let gct_len = 3usize << ((packed & 0x07) + 1);
        pos = pos
            .checked_add(gct_len)
            .ok_or_else(|| bad("GCT overflow"))?;
    }
    if pos >= bytes.len() {
        return Err(bad("truncated GIF global color table"));
    }

    let mut saw_image_frame = false;
    loop {
        if pos >= bytes.len() {
            return Err(bad("unexpected EOF before GIF 0x3B trailer"));
        }
        match bytes[pos] {
            0x3B => {
                pos += 1;
                break;
            }
            0x21 => {
                // Extension block: introducer (0x21) + label + sub-blocks terminated by 0x00.
                if pos + 2 >= bytes.len() {
                    return Err(bad("truncated GIF extension header"));
                }
                pos += 2;
                loop {
                    if pos >= bytes.len() {
                        return Err(bad("truncated GIF extension sub-block"));
                    }
                    let sub_len = bytes[pos] as usize;
                    pos += 1;
                    if sub_len == 0 {
                        break;
                    }
                    pos = pos
                        .checked_add(sub_len)
                        .ok_or_else(|| bad("GIF extension sub-block overflow"))?;
                    if pos > bytes.len() {
                        return Err(bad("truncated GIF extension payload"));
                    }
                }
            }
            0x2C => {
                // Image Descriptor (10 bytes incl 0x2C) + optional LCT + LZW min code + sub-blocks.
                if pos + 10 > bytes.len() {
                    return Err(bad("truncated GIF image descriptor"));
                }
                let img_w = u16::from_le_bytes([bytes[pos + 5], bytes[pos + 6]]);
                let img_h = u16::from_le_bytes([bytes[pos + 7], bytes[pos + 8]]);
                if img_w == 0 || img_h == 0 {
                    return Err(bad("zero GIF frame dimensions"));
                }
                let img_packed = bytes[pos + 9];
                pos += 10;
                if (img_packed & 0x80) != 0 {
                    let lct_len = 3usize << ((img_packed & 0x07) + 1);
                    pos = pos
                        .checked_add(lct_len)
                        .ok_or_else(|| bad("LCT overflow"))?;
                }
                if pos >= bytes.len() {
                    return Err(bad("missing GIF LZW minimum code size"));
                }
                let lzw_min_code = bytes[pos];
                if !(2..=11).contains(&lzw_min_code) {
                    return Err(bad("invalid GIF LZW minimum code size"));
                }
                pos += 1;
                let mut lzw_data_bytes = 0usize;
                loop {
                    if pos >= bytes.len() {
                        return Err(bad("truncated GIF LZW data sub-block"));
                    }
                    let sub_len = bytes[pos] as usize;
                    pos += 1;
                    if sub_len == 0 {
                        break;
                    }
                    lzw_data_bytes += sub_len;
                    pos = pos
                        .checked_add(sub_len)
                        .ok_or_else(|| bad("GIF LZW sub-block overflow"))?;
                    if pos > bytes.len() {
                        return Err(bad("truncated GIF LZW scanline data"));
                    }
                }
                if lzw_data_bytes == 0 {
                    return Err(bad("empty GIF LZW frame data"));
                }
                saw_image_frame = true;
            }
            other => {
                return Err(bad(&format!("unknown GIF block sentinel 0x{other:02x}")));
            }
        }
    }
    if !saw_image_frame || pos != bytes.len() {
        return Err(bad(
            "GIF has zero image frames or trailing garbage after 0x3B",
        ));
    }
    Ok((width, height))
}

fn is_media_path_or_magic(path: &Path, bytes: &[u8]) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
        return true;
    }
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || (bytes.len() >= 3 && bytes[0..3] == [0xFF, 0xD8, 0xFF])
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
}

fn slice_plain_lines(text: &str, start_line: usize, end_line: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let t = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = t.split('\n').collect();
    if start_line > end_line || start_line > lines.len() {
        return String::new();
    }
    let e = end_line.min(lines.len());
    let mut out = String::new();
    for ln in start_line..=e {
        out.push_str(&format!("{ln}: {}\n", lines[ln - 1]));
    }
    out
}

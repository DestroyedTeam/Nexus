//! Structure-aware document chunking: Markdown heading-hierarchy, source-code boundary
//! (function / struct / impl / class) chunking with line-range anchors, plain-text sliding
//! windows, and a `pdftotext`-based PDF text-stream adapter with graceful fallback.

use crate::error::{RagError, RagResult};
use regex::Regex;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

/// A single indexed chunk with optional Markdown heading breadcrumb and 1-based line anchors
/// (`start_line..end_line`, both inclusive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub id: String,
    pub text: String,
    pub heading: Option<String>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
}

/// Tunable chunking budget.
#[derive(Debug, Clone, Copy)]
pub struct ChunkConfig {
    pub max_chars: usize,
    pub overlap_chars: usize,
}

impl Default for ChunkConfig {
    fn default() -> Self {
        Self {
            max_chars: 2_048,
            overlap_chars: 128,
        }
    }
}

/// Recognized source kinds for boundary-aware chunking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Markdown,
    Rust,
    TypeScript,
    Python,
    Go,
    PlainText,
    Pdf,
}

impl SourceKind {
    /// Detect a source kind from a file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "md" | "markdown" | "mdx" => Self::Markdown,
            "rs" => Self::Rust,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Self::TypeScript,
            "py" => Self::Python,
            "go" => Self::Go,
            "pdf" => Self::Pdf,
            "txt" | "log" | "csv" | "json" | "yaml" | "yml" | "toml" => Self::PlainText,
            _ => Self::PlainText,
        }
    }
}

/// Stable content hash used for incremental re-index skip (unchanged files are ignored).
pub fn content_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

static HEADING_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.*?)\s*#*\s*$").expect("valid heading regex"));

fn heading_level_of(line: &str) -> Option<(usize, String)> {
    HEADING_RE.captures(line).map(|c| {
        let level = c.get(1).map(|m| m.as_str().len()).unwrap_or(1);
        let title = c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
        (level, title)
    })
}

fn is_fence_open(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let marker = format!("```{}", rest.trim_end_matches('`').trim_end());
        return Some(marker);
    }
    if let Some(rest) = trimmed.strip_prefix("~~~") {
        let marker = format!("~~~{}", rest.trim_end_matches('~').trim_end());
        return Some(marker);
    }
    None
}

fn is_fence_close(line: &str, opener: &str) -> bool {
    let trimmed = line.trim_start();
    let fence_char = if opener.starts_with("```") { '`' } else { '~' };
    let run = trimmed.chars().take_while(|&c| c == fence_char).count();
    run >= 3
}

fn push_chunk(
    chunks: &mut Vec<Chunk>,
    heading: Option<String>,
    start_line: Option<u32>,
    end_line: u32,
    text: String,
) {
    let cleaned = text.trim().to_string();
    if cleaned.is_empty() {
        return;
    }
    let id = format!("chk_{}", ulid::Ulid::new());
    chunks.push(Chunk {
        id,
        text: cleaned,
        heading,
        start_line,
        end_line: Some(end_line),
    });
}

/// Markdown heading-hierarchy chunker preserving breadcrumb headings (`# H1 > ## H2 > ### H3`)
/// and keeping fenced code blocks intact.
pub fn chunk_markdown(text: &str, cfg: &ChunkConfig) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut cur = String::new();
    let mut cur_heading: Option<String> = None;
    let mut cur_start: Option<u32> = None;
    let mut cur_end: u32 = 0;
    let mut in_fence: Option<String> = None;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let line = raw_line.trim_end_matches('\r');

        // Inside a fenced code block: keep everything intact until the closing fence.
        if let Some(opener) = &in_fence {
            if cur.is_empty() {
                cur_start = Some(line_no);
                cur_heading = breadcrumb(&stack);
            }
            cur.push_str(raw_line);
            cur.push('\n');
            cur_end = line_no;
            if is_fence_close(line, opener) {
                in_fence = None;
            }
            continue;
        }

        // Start a fenced code block.
        if let Some(opener) = is_fence_open(line) {
            flush(&mut chunks, &mut cur, &mut cur_heading, cur_start, cur_end);
            in_fence = Some(opener);
            cur_start = Some(line_no);
            cur_heading = breadcrumb(&stack);
            cur.push_str(raw_line);
            cur.push('\n');
            cur_end = line_no;
            continue;
        }

        // Heading: flush current buffer, update the breadcrumb stack, start a new buffer.
        if let Some((level, title)) = heading_level_of(line) {
            flush(&mut chunks, &mut cur, &mut cur_heading, cur_start, cur_end);
            while let Some(&(lvl, _)) = stack.last() {
                if lvl >= level {
                    stack.pop();
                } else {
                    break;
                }
            }
            stack.push((level, title));
            cur_start = Some(line_no);
            cur_heading = breadcrumb(&stack);
            cur.push_str(raw_line);
            cur.push('\n');
            cur_end = line_no;
            continue;
        }

        // Ordinary text: accumulate, respecting the char budget (with overlap).
        if cur.is_empty() {
            cur_start = Some(line_no);
            cur_heading = breadcrumb(&stack);
        }
        cur.push_str(raw_line);
        cur.push('\n');
        cur_end = line_no;

        if cur.len() >= cfg.max_chars {
            let text = take_with_overlap(&mut cur, cfg);
            push_chunk(&mut chunks, cur_heading.clone(), cur_start, cur_end, text);
            cur_start = Some(line_no);
            cur_heading = breadcrumb(&stack);
        }
    }

    if in_fence.is_some() {
        // Unterminated fence: emit the accumulated block as-is.
        flush(&mut chunks, &mut cur, &mut cur_heading, cur_start, cur_end);
    }
    flush(&mut chunks, &mut cur, &mut cur_heading, cur_start, cur_end);
    chunks
}

fn breadcrumb(stack: &[(usize, String)]) -> Option<String> {
    if stack.is_empty() {
        None
    } else {
        Some(
            stack
                .iter()
                .map(|(_, t)| t.clone())
                .collect::<Vec<_>>()
                .join(" > "),
        )
    }
}

fn flush(
    chunks: &mut Vec<Chunk>,
    cur: &mut String,
    cur_heading: &mut Option<String>,
    start: Option<u32>,
    end: u32,
) {
    if !cur.trim().is_empty() {
        push_chunk(chunks, cur_heading.clone(), start, end, std::mem::take(cur));
    } else {
        cur.clear();
    }
}

fn take_with_overlap(cur: &mut String, cfg: &ChunkConfig) -> String {
    // Split at the last newline within budget so we don't break mid-line.
    let budget = cfg.max_chars;
    if cur.len() <= budget {
        return std::mem::take(cur);
    }
    let cut = cur
        .char_indices()
        .take_while(|&(i, _)| i < budget)
        .map(|(i, _)| i)
        .last()
        .unwrap_or(budget);
    let split_idx = cur[..cut]
        .rfind('\n')
        .map(|p| p + 1)
        .unwrap_or(cut);
    let head: String = cur[..split_idx].to_string();
    let tail = cur[split_idx..].to_string();

    // Carry overlap from the tail into the next chunk.
    let overlap = cfg.overlap_chars.min(tail.len());
    let mut carry = String::new();
    if overlap > 0 {
        let overlap_cut = tail
            .char_indices()
            .nth(overlap)
            .map(|(i, _)| i)
            .unwrap_or(tail.len());
        carry.push_str(&tail[..overlap_cut]);
    }
    *cur = carry;
    head
}

/// Source-code boundary chunker for Rust / TypeScript / Python / Go definitions
/// (functions, structs, impl blocks, classes, interfaces) with line-range anchors.
pub fn chunk_code(text: &str, kind: SourceKind, cfg: &ChunkConfig) -> Vec<Chunk> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let def_ranges = definition_ranges(&lines, kind);
    if def_ranges.is_empty() {
        return chunk_plain_text(text, cfg);
    }

    let mut chunks = Vec::new();
    for (start, end) in def_ranges {
        // 0-based inclusive indices.
        let block = lines[start..=end].join("\n");
        if block.trim().is_empty() {
            continue;
        }
        if block.chars().count() > cfg.max_chars {
            // Split oversized definitions at blank lines first, then hard-cut.
            for sub in split_oversized(&block, cfg) {
                chunks.push(Chunk {
                    id: format!("chk_{}", ulid::Ulid::new()),
                    text: sub.trim().to_string(),
                    heading: None,
                    start_line: Some((start + 1) as u32),
                    end_line: Some((end + 1) as u32),
                });
            }
        } else {
            chunks.push(Chunk {
                id: format!("chk_{}", ulid::Ulid::new()),
                text: block.trim().to_string(),
                heading: None,
                start_line: Some((start + 1) as u32),
                end_line: Some((end + 1) as u32),
            });
        }
    }
    chunks
}

fn split_oversized(block: &str, cfg: &ChunkConfig) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in block.lines() {
        if !cur.is_empty() && cur.len() + line.len() + 1 > cfg.max_chars {
            out.push(std::mem::take(&mut cur));
        }
        cur.push_str(line);
        cur.push('\n');
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Returns inclusive `(start, end)` 0-based line ranges for top-level definitions.
fn definition_ranges(lines: &[&str], kind: SourceKind) -> Vec<(usize, usize)> {
    match kind {
        SourceKind::Python => python_definition_ranges(lines),
        _ => brace_definition_ranges(lines, kind),
    }
}

fn is_def_line(line: &str, kind: SourceKind) -> bool {
    static RUST_DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(pub\s+)?(async\s+)?(unsafe\s+)?fn\s+\w+|^\s*(pub\s+)?(struct|enum|trait|union)\s+\w+|^\s*(pub\s+)?mod\s+\w+|^\s*impl(\b|\s*<)")
            .expect("valid rust def regex")
    });
    static TS_DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(export\s+)?(default\s+)?(async\s+)?function\s+\w+|^\s*(export\s+)?(default\s+)?class\s+\w+|^\s*(export\s+)?(interface|type)\s+\w+")
            .expect("valid ts def regex")
    });
    static GO_DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*func\s+(\([^)]*\)\s*)?\w+|^\s*type\s+\w+\s+(struct|interface)")
            .expect("valid go def regex")
    });
    static PY_DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(async\s+)?def\s+\w+|^class\s+\w+").expect("valid python def regex")
    });

    match kind {
        SourceKind::Rust => RUST_DEF.is_match(line),
        SourceKind::TypeScript => TS_DEF.is_match(line),
        SourceKind::Go => GO_DEF.is_match(line),
        SourceKind::Python => PY_DEF.is_match(line),
        _ => false,
    }
}

fn brace_definition_ranges(lines: &[&str], kind: SourceKind) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        if !is_def_line(lines[i], kind) {
            i += 1;
            continue;
        }
        let start = i;
        let mut depth = 0i32;
        let mut opened = false;
        let mut end = i;
        let mut j = i;
        while j < lines.len() {
            let (open, close) = brace_delta(lines[j]);
            depth += open - close;
            if depth > 0 {
                opened = true;
                end = j;
            }
            if opened && depth <= 0 {
                end = j;
                break;
            }
            j += 1;
        }
        if !opened {
            // No braces (one-liner / macro / signature-only): extend to the next definition.
            let mut k = i;
            while k + 1 < lines.len() && !is_def_line(lines[k + 1], kind) {
                k += 1;
            }
            end = k;
        }
        ranges.push((start, end));
        i = end + 1;
    }
    ranges
}

fn brace_delta(line: &str) -> (i32, i32) {
    // Count braces outside of string/char literals and comments (approximate but robust
    // enough for boundary detection).
    let mut open = 0i32;
    let mut close = 0i32;
    let mut in_str = false;
    let mut in_char = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let bytes = line.as_bytes();
    let mut k = 0usize;
    while k < bytes.len() {
        let c = bytes[k] as char;
        let next = if k + 1 < bytes.len() {
            bytes[k + 1] as char
        } else {
            '\0'
        };

        if in_line_comment {
            break;
        }
        if in_block_comment {
            if c == '*' && next == '/' {
                in_block_comment = false;
                k += 1;
            }
            k += 1;
            continue;
        }
        if in_str {
            if c == '\\' {
                k += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            k += 1;
            continue;
        }
        if in_char {
            if c == '\\' {
                k += 2;
                continue;
            }
            if c == '\'' {
                in_char = false;
            }
            k += 1;
            continue;
        }

        match c {
            '/' if next == '/' => {
                in_line_comment = true;
                k += 2;
                continue;
            }
            '/' if next == '*' => {
                in_block_comment = true;
                k += 2;
                continue;
            }
            '"' => {
                in_str = true;
                k += 1;
                continue;
            }
            '\'' => {
                in_char = true;
                k += 1;
                continue;
            }
            '{' => open += 1,
            '}' => close += 1,
            _ => {}
        }
        k += 1;
    }
    (open, close)
}

fn python_definition_ranges(lines: &[&str]) -> Vec<(usize, usize)> {
    // Python: top-level `def` / `class` at column 0; a block runs until the next top-level
    // definition or the first line with zero indentation.
    let mut starts = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if is_def_line(line, SourceKind::Python) && !line.starts_with(' ') && !line.starts_with('\t') {
            starts.push(i);
        }
    }
    if starts.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    for (idx, &start) in starts.iter().enumerate() {
        let end = if idx + 1 < starts.len() {
            starts[idx + 1] - 1
        } else {
            lines.len() - 1
        };
        ranges.push((start, end));
    }
    ranges
}

/// Plain-text chunker: paragraph-preserving sliding windows.
pub fn chunk_plain_text(text: &str, cfg: &ChunkConfig) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut heading: Option<String> = None;
    let mut start_line: Option<u32> = None;
    let mut end_line: u32 = 0;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        if cur.is_empty() {
            start_line = Some(line_no);
        }
        cur.push_str(raw_line);
        cur.push('\n');
        end_line = line_no;

        if cur.len() >= cfg.max_chars {
            let head = take_with_overlap(&mut cur, cfg);
            push_chunk(&mut chunks, None, start_line, end_line, head);
            start_line = Some(line_no);
        }
    }
    flush(&mut chunks, &mut cur, &mut heading, start_line, end_line);
    chunks
}

/// Extract PDF text via the `pdftotext` CLI when present on `PATH`; returns `None` otherwise.
pub fn extract_pdf_text(path: &Path) -> Option<String> {
    let out = Command::new("pdftotext")
        .arg(path)
        .arg("-")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Dispatch chunking based on the detected source kind.
pub fn chunk_text(text: &str, kind: SourceKind, cfg: &ChunkConfig) -> Vec<Chunk> {
    match kind {
        SourceKind::Markdown => chunk_markdown(text, cfg),
        SourceKind::Rust | SourceKind::TypeScript | SourceKind::Python | SourceKind::Go => {
            chunk_code(text, kind, cfg)
        }
        SourceKind::PlainText => chunk_plain_text(text, cfg),
        SourceKind::Pdf => chunk_plain_text(text, cfg),
    }
}

/// Read a document from disk, extract text (using `pdftotext` for PDFs), and return
/// `(SourceKind, text)` for indexing.
pub fn read_document(path: &Path) -> RagResult<(SourceKind, String)> {
    let kind = SourceKind::from_path(path);
    if kind == SourceKind::Pdf {
        if let Some(text) = extract_pdf_text(path) {
            return Ok((SourceKind::Pdf, text));
        }
        return Err(RagError::UnsupportedDocument(format!(
            "PDF at '{}' requires 'pdftotext' on PATH",
            path.display()
        )));
    }
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok((kind, text))
}

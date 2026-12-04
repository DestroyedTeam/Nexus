//! `code_intel`: AST Symbol Indexer (`syn` full Rust AST + multi-language structural parser +
//! pluggable external `tree-sitter` grammar hook) and Warm LSP Client Pool supporting
//! 150ms post-write automatic LSP Diagnostics attachment.

use crate::error::ToolError;
use async_trait::async_trait;
use bytes::{Buf, BytesMut};
use parking_lot::RwLock;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use syn::spanned::Spanned;
use syn::visit::Visit;

pub const POST_WRITE_DIAGNOSTIC_BUDGET: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Module,
    Const,
    TypeAlias,
    Class,
    Interface,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodeSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub file_path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub signature: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LspDiagnostic {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub severity: DiagnosticSeverity,
    pub code: Option<String>,
    pub message: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LspLocation {
    pub path: String,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

/// Pluggable syntax grammar trait so external C-linked `tree-sitter` language packs can also
/// register alongside the built-in zero-C `syn` Rust AST and structural TS/Python/Go indexers.
pub trait SyntaxSymbolExtractor: Send + Sync {
    fn supports_extension(&self, ext: &str) -> bool;
    fn extract_symbols(&self, path_label: &str, source: &str) -> Vec<CodeSymbol>;
}

#[async_trait]
pub trait LspLanguageClient: Send + Sync {
    fn language_id(&self) -> &str;
    fn is_healthy(&self) -> bool;
    async fn notify_did_save(&self, path: &str, content: &str) -> Result<Vec<LspDiagnostic>, ToolError>;
    async fn goto_definition(
        &self,
        path: &str,
        line: u32,
        col: u32,
    ) -> Result<Vec<LspLocation>, ToolError>;
    async fn hover(&self, path: &str, line: u32, col: u32) -> Result<Option<String>, ToolError>;
}

/// Standard LSP JSON-RPC `Content-Length: <N>\r\n\r\n<payload>` wire encoder.
pub fn encode_lsp_jsonrpc_frame(payload: &serde_json::Value) -> Result<Vec<u8>, ToolError> {
    let body = serde_json::to_vec(payload)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut frame = Vec::with_capacity(header.len() + body.len());
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Standard LSP JSON-RPC `Content-Length` incremental stream decoder.
pub fn try_decode_lsp_jsonrpc_frame(
    buf: &mut BytesMut,
) -> Result<Option<serde_json::Value>, ToolError> {
    let Some(sep_pos) = find_double_crlf(buf) else {
        return Ok(None);
    };
    let header_str = std::str::from_utf8(&buf[..sep_pos])
        .map_err(|e| ToolError::Lsp(format!("invalid UTF-8 in LSP header: {e}")))?;
    let mut content_len: Option<usize> = None;
    for line in header_str.split("\r\n") {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_len = Some(
                v.trim()
                    .parse::<usize>()
                    .map_err(|e| ToolError::Lsp(format!("bad Content-Length: {e}")))?,
            );
        }
    }
    let len = content_len.ok_or_else(|| ToolError::Lsp("missing Content-Length header".into()))?;
    let body_start = sep_pos + 4;
    if buf.len() < body_start + len {
        return Ok(None);
    }
    buf.advance(body_start);
    let body = buf.split_to(len);
    let val = serde_json::from_slice(&body)?;
    Ok(Some(val))
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

struct WarmPoolEntry {
    client: Arc<dyn LspLanguageClient>,
    last_used: Instant,
    hit_count: u64,
}

pub struct CodeIntelEngine {
    workspace_root: PathBuf,
    warm_lsp_pool: RwLock<BTreeMap<String, WarmPoolEntry>>,
    symbol_cache: RwLock<BTreeMap<String, (String, Vec<CodeSymbol>)>>,
    custom_extractors: RwLock<Vec<Arc<dyn SyntaxSymbolExtractor>>>,
    diagnostic_budget: Duration,
}

impl CodeIntelEngine {
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            warm_lsp_pool: RwLock::new(BTreeMap::new()),
            symbol_cache: RwLock::new(BTreeMap::new()),
            custom_extractors: RwLock::new(Vec::new()),
            diagnostic_budget: POST_WRITE_DIAGNOSTIC_BUDGET,
        }
    }

    pub fn with_diagnostic_budget(mut self, budget: Duration) -> Self {
        self.diagnostic_budget = budget;
        self
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn register_custom_extractor(&self, extractor: Arc<dyn SyntaxSymbolExtractor>) {
        self.custom_extractors.write().push(extractor);
    }

    pub fn register_warm_lsp_client(&self, client: Arc<dyn LspLanguageClient>) {
        let key = client.language_id().to_ascii_lowercase();
        self.warm_lsp_pool.write().insert(
            key,
            WarmPoolEntry {
                client,
                last_used: Instant::now(),
                hit_count: 0,
            },
        );
    }

    pub fn warm_lsp_hit_count(&self, language_id: &str) -> u64 {
        self.warm_lsp_pool
            .read()
            .get(&language_id.to_ascii_lowercase())
            .map(|e| e.hit_count)
            .unwrap_or(0)
    }

    /// Indexes symbols for a file with BLAKE3 memoization so unchanged files cost O(1).
    pub fn index_source_symbols(&self, path_label: &str, source: &str) -> Vec<CodeSymbol> {
        let digest = blake3::hash(source.as_bytes()).to_hex().to_string();
        if let Some((cached_hash, cached_syms)) = self.symbol_cache.read().get(path_label)
            && cached_hash == &digest
        {
            return cached_syms.clone();
        }

        let ext = Path::new(path_label)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let symbols = {
            let extractors = self.custom_extractors.read();
            if let Some(custom) = extractors.iter().find(|ex| ex.supports_extension(&ext)) {
                custom.extract_symbols(path_label, source)
            } else if ext == "rs" {
                extract_rust_ast_symbols(path_label, source)
            } else {
                extract_structural_symbols(path_label, &ext, source)
            }
        };

        self.symbol_cache
            .write()
            .insert(path_label.to_string(), (digest, symbols.clone()));
        symbols
    }

    /// Triggered automatically after `fs_edit_cas` commits. Collects diagnostics from warm LSP
    /// clients within the strict 150ms post-write budget (`(diagnostics, timed_out)`).
    pub async fn collect_post_write_diagnostics(
        &self,
        written_files: &[(String, String)],
    ) -> (Vec<LspDiagnostic>, bool) {
        let budget = self.diagnostic_budget;
        let fut = async {
            let mut all_diags = Vec::new();
            for (rel_path, content) in written_files {
                let Some(lang) = language_id_for_path(rel_path) else {
                    continue;
                };
                let client_opt = {
                    let mut pool = self.warm_lsp_pool.write();
                    pool.get_mut(lang).and_then(|entry| {
                        if entry.client.is_healthy() {
                            entry.last_used = Instant::now();
                            entry.hit_count += 1;
                            Some(entry.client.clone())
                        } else {
                            None
                        }
                    })
                };
                if let Some(client) = client_opt
                    && let Ok(diags) = client.notify_did_save(rel_path, content).await
                {
                    all_diags.extend(diags);
                }
            }
            all_diags
        };

        match tokio::time::timeout(budget, fut).await {
            Ok(diags) => (diags, false),
            Err(_) => (Vec::new(), true),
        }
    }

    pub async fn goto_definition(
        &self,
        rel_path: &str,
        line: u32,
        col: u32,
    ) -> Result<Vec<LspLocation>, ToolError> {
        let lang = language_id_for_path(rel_path)
            .ok_or_else(|| ToolError::Lsp(format!("unsupported language for '{rel_path}'")))?;
        let client = {
            let mut pool = self.warm_lsp_pool.write();
            let entry = pool
                .get_mut(lang)
                .ok_or_else(|| ToolError::Lsp(format!("no warm LSP session for '{lang}'")))?;
            entry.last_used = Instant::now();
            entry.hit_count += 1;
            entry.client.clone()
        };
        client.goto_definition(rel_path, line, col).await
    }
}

pub fn language_id_for_path(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rust"),
        "ts" | "tsx" => Some("typescript"),
        "js" | "jsx" => Some("javascript"),
        "py" => Some("python"),
        "go" => Some("go"),
        _ => None,
    }
}

struct RustSymbolVisitor<'a> {
    path_label: &'a str,
    lines: Vec<&'a str>,
    symbols: Vec<CodeSymbol>,
}

impl<'a> RustSymbolVisitor<'a> {
    fn record(&mut self, name: String, kind: SymbolKind, span: proc_macro2::Span) {
        let start_line = span.start().line.max(1) as u32;
        let end_line = span.end().line.max(start_line as usize) as u32;
        let sig = self
            .lines
            .get((start_line - 1) as usize)
            .map(|l| l.trim().to_string())
            .unwrap_or_else(|| name.clone());
        self.symbols.push(CodeSymbol {
            name,
            kind,
            file_path: self.path_label.to_string(),
            start_line,
            end_line,
            signature: sig,
        });
    }
}

impl<'ast, 'a> Visit<'ast> for RustSymbolVisitor<'a> {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.record(node.sig.ident.to_string(), SymbolKind::Function, node.span());
        syn::visit::visit_item_fn(self, node);
    }

    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        self.record(node.ident.to_string(), SymbolKind::Struct, node.span());
        syn::visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast syn::ItemEnum) {
        self.record(node.ident.to_string(), SymbolKind::Enum, node.span());
        syn::visit::visit_item_enum(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.record(node.ident.to_string(), SymbolKind::Trait, node.span());
        syn::visit::visit_item_trait(self, node);
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        let ty_name = quote_self_ty(&node.self_ty);
        let label = if let Some((_, tr, _)) = &node.trait_ {
            let tr_ident = tr
                .segments
                .last()
                .map(|s| s.ident.to_string())
                .unwrap_or_else(|| "Trait".to_string());
            format!("{tr_ident} for {ty_name}")
        } else {
            ty_name
        };
        self.record(label, SymbolKind::Impl, node.span());
        syn::visit::visit_item_impl(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.record(node.sig.ident.to_string(), SymbolKind::Function, node.span());
        syn::visit::visit_impl_item_fn(self, node);
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        self.record(node.ident.to_string(), SymbolKind::Module, node.span());
        syn::visit::visit_item_mod(self, node);
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.record(node.ident.to_string(), SymbolKind::Const, node.span());
        syn::visit::visit_item_const(self, node);
    }

    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        self.record(node.ident.to_string(), SymbolKind::TypeAlias, node.span());
        syn::visit::visit_item_type(self, node);
    }
}

fn quote_self_ty(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(tp) => tp
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::"),
        _ => "Self".to_string(),
    }
}

fn extract_rust_ast_symbols(path_label: &str, source: &str) -> Vec<CodeSymbol> {
    if let Ok(ast) = syn::parse_file(source) {
        let mut visitor = RustSymbolVisitor {
            path_label,
            lines: source.lines().collect(),
            symbols: Vec::new(),
        };
        visitor.visit_file(&ast);
        return visitor.symbols;
    }
    // Resilient lexical fallback if file currently has a mid-edit syntax error.
    extract_structural_symbols(path_label, "rs", source)
}

fn extract_structural_symbols(path_label: &str, ext: &str, source: &str) -> Vec<CodeSymbol> {
    let lines: Vec<&str> = source.lines().collect();
    let mut out = Vec::new();
    let re_ts = regex::Regex::new(
        r"^\s*(?:export\s+)?(?:async\s+)?(function|class|interface|type|enum)\s+([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid ts regex");
    let re_py = regex::Regex::new(r"^\s*(?:async\s+)?(def|class)\s+([A-Za-z_][A-Za-z0-9_]*)")
        .expect("valid py regex");
    let re_go_rs = regex::Regex::new(
        r"^\s*(?:pub\s+)?(?:async\s+)?(fn|func|struct|enum|trait|type)\s+([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid go/rs regex");

    for (idx, line) in lines.iter().enumerate() {
        let start_line = (idx + 1) as u32;
        let matched = match ext {
            "ts" | "tsx" | "js" | "jsx" => re_ts.captures(line).map(|c| {
                let kind = match &c[1] {
                    "class" => SymbolKind::Class,
                    "interface" => SymbolKind::Interface,
                    "type" => SymbolKind::TypeAlias,
                    "enum" => SymbolKind::Enum,
                    _ => SymbolKind::Function,
                };
                (c[2].to_string(), kind)
            }),
            "py" => re_py.captures(line).map(|c| {
                let kind = if &c[1] == "class" {
                    SymbolKind::Class
                } else {
                    SymbolKind::Function
                };
                (c[2].to_string(), kind)
            }),
            _ => re_go_rs.captures(line).map(|c| {
                let kind = match &c[1] {
                    "struct" => SymbolKind::Struct,
                    "enum" => SymbolKind::Enum,
                    "trait" => SymbolKind::Trait,
                    "type" => SymbolKind::TypeAlias,
                    _ => SymbolKind::Function,
                };
                (c[2].to_string(), kind)
            }),
        };
        if let Some((name, kind)) = matched {
            let end_line = estimate_block_end(&lines, idx, ext == "py") as u32;
            out.push(CodeSymbol {
                name,
                kind,
                file_path: path_label.to_string(),
                start_line,
                end_line,
                signature: line.trim().to_string(),
            });
        }
    }
    out
}

fn estimate_block_end(lines: &[&str], start_idx: usize, indent_based: bool) -> usize {
    if indent_based {
        let base_indent = lines[start_idx]
            .chars()
            .take_while(|c| c.is_whitespace())
            .count();
        let mut last = start_idx + 1;
        for (i, line) in lines.iter().enumerate().skip(start_idx + 1) {
            if line.trim().is_empty() {
                continue;
            }
            let ind = line.chars().take_while(|c| c.is_whitespace()).count();
            if ind <= base_indent {
                break;
            }
            last = i + 1;
        }
        return last;
    }
    let mut depth = 0i32;
    let mut opened = false;
    for (i, line) in lines.iter().enumerate().skip(start_idx) {
        for ch in line.chars() {
            if ch == '{' {
                depth += 1;
                opened = true;
            } else if ch == '}' {
                depth -= 1;
                if opened && depth <= 0 {
                    return i + 1;
                }
            }
        }
        if !opened && line.trim_end().ends_with(';') {
            return i + 1;
        }
    }
    start_idx + 1
}

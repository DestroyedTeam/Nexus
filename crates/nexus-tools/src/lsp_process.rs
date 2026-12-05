//! Real external LSP language-server subprocess client.
//!
//! Unlike the in-memory warm mock clients exercised by the `code_intel` unit tests, this module
//! spawns an actual language server (`rust-analyzer`, `pylsp`, `pyright`, `typescript-language-server`,
//! `gopls`, `clangd`, …) as a child process over piped stdio, speaks the full LSP
//! `Content-Length` framing protocol (`initialize` → `initialized` → `didOpen`/`didChange` →
//! `publishDiagnostics`) and caches the latest real compiler diagnostics asynchronously.
//!
//! The child is spawned with `kill_on_drop(true)` and every handle is owned by the client, so a
//! dropped client can never leak a zombie/orphan language server.

use crate::code_intel::{
    DiagnosticSeverity, LspDiagnostic, LspLanguageClient, LspLocation, encode_lsp_jsonrpc_frame,
    try_decode_lsp_jsonrpc_frame,
};
use crate::error::ToolError;
use async_trait::async_trait;
use bytes::BytesMut;
use parking_lot::Mutex as StdMutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};

/// Cold-start `initialize` handshake budget. Real servers (especially `rust-analyzer`) can take a
/// while on first launch, but must never hang the caller indefinitely.
pub const LSP_INIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Per JSON-RPC request budget (`initialize`, `definition`, `hover`, …).
pub const LSP_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Default post-write `publishDiagnostics` collection budget.
pub const LSP_DIAGNOSTIC_TIMEOUT: Duration = Duration::from_secs(3);
/// How often [`RealStdioLspClient::spawn`] polls `has_crashed()` while the `initialize` handshake is
/// in flight, so a mis-installed server (e.g. a `rustup` proxy whose toolchain lacks the component,
/// or any binary that exits immediately) fails fast instead of stalling the caller for the full
/// [`LSP_INIT_TIMEOUT`].
const CRASH_POLL_INTERVAL: Duration = Duration::from_millis(150);

/// A detected language server binary for a source-file extension.
#[derive(Debug, Clone)]
pub struct DetectedLanguageServer {
    /// LSP `languageId` reported to the server (`rust`, `python`, `typescript`, …).
    pub language_id: &'static str,
    /// Resolved executable (absolute path when available) that launches the server.
    pub binary: String,
    /// Extra argv passed after the binary (e.g. `typescript-language-server --stdio`).
    pub args: Vec<String>,
}

/// Auto-detects a locally installed language server for `ext` (e.g. `"py"`, `"rs"`, `"ts"`).
///
/// Returns `None` when no known server for the language is installed on this machine; callers
/// then fall back to syntax-only indexing and must label it `syntax_fallback` — never masquerade
/// the absence of a process as real LSP diagnostics.
pub fn detect_language_server(ext: &str) -> Option<DetectedLanguageServer> {
    let ext = ext.to_ascii_lowercase();
    let (language_id, names, extras, needs_stdio): (&'static str, &[&str], &[&str], bool) = match ext
        .as_str()
    {
        "rs" => (
            "rust",
            &["rust-analyzer"],
            &["$HOME/.cargo/bin/rust-analyzer", "/usr/local/bin/rust-analyzer"],
            false,
        ),
        "py" => (
            "python",
            &["basedpyright-langserver", "pyright-langserver", "pylsp"],
            &[
                "/opt/anaconda3/bin/pylsp",
                "/opt/anaconda3/bin/pyright-langserver",
                "/opt/anaconda3/bin/basedpyright-langserver",
                "/usr/local/bin/pylsp",
                "/usr/local/bin/pyright-langserver",
                "/opt/homebrew/bin/pylsp",
            ],
            false,
        ),
        "ts" | "tsx" => (
            "typescript",
            &["typescript-language-server", "vtsls"],
            &[],
            true,
        ),
        "js" | "jsx" => (
            "javascript",
            &["typescript-language-server", "vtsls"],
            &[],
            true,
        ),
        "go" => ("go", &["gopls"], &["/usr/local/bin/gopls", "/opt/homebrew/bin/gopls"], false),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" => (
            "cpp",
            &["clangd"],
            &["/usr/bin/clangd", "/usr/local/bin/clangd", "/opt/homebrew/bin/clangd"],
            false,
        ),
        _ => return None,
    };

    for name in names {
        if let Some(binary) = resolve_executable(name) {
            return Some(DetectedLanguageServer {
                language_id,
                binary,
                args: if needs_stdio {
                    vec!["--stdio".to_string()]
                } else {
                    Vec::new()
                },
            });
        }
    }
    for extra in extras {
        let expanded = expand_home(extra);
        if Path::new(&expanded).is_file() {
            return Some(DetectedLanguageServer {
                language_id,
                binary: expanded,
                args: if needs_stdio {
                    vec!["--stdio".to_string()]
                } else {
                    Vec::new()
                },
            });
        }
    }
    None
}

/// Resolves an executable name to an absolute path, honouring `~` and `$HOME` for literal paths.
fn resolve_executable(name: &str) -> Option<String> {
    if name.contains('/') {
        let expanded = expand_home(name);
        return Path::new(&expanded).is_file().then_some(expanded);
    }
    find_in_path(name)
}

fn expand_home(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("$HOME/")
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{home}/{rest}");
    }
    if path == "$HOME" {
        return std::env::var("HOME").unwrap_or_default();
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{home}/{rest}");
    }
    path.to_string()
}

fn find_in_path(name: &str) -> Option<String> {
    let path_env = std::env::var("PATH").ok()?;
    for dir in path_env.split(':') {
        if dir.is_empty() {
            continue;
        }
        let full = Path::new(dir).join(name);
        if full.is_file() {
            return Some(full.to_string_lossy().into_owned());
        }
    }
    None
}

/// Shared mutable state owned by the reader task and the client.
struct Inner {
    next_id: u64,
    pending: HashMap<u64, oneshot::Sender<Result<Value, String>>>,
    /// Absolute path → (monotonic sequence, diagnostics). Updated on every `publishDiagnostics`.
    diagnostics: HashMap<String, (u64, Vec<LspDiagnostic>)>,
    global_diag_seq: u64,
    crashed: bool,
    open_docs: HashSet<String>,
}

/// A live, real stdio JSON-RPC LSP client. Implements [`LspLanguageClient`] so it drops into the
/// existing `CodeIntelEngine` warm pool verbatim.
pub struct RealStdioLspClient {
    language_id: String,
    workspace_root: PathBuf,
    binary_label: String,
    inner: Arc<StdMutex<Inner>>,
    /// Owned process handle — `kill_on_drop(true)` guarantees no orphan/zombie on drop.
    child: Arc<StdMutex<Option<Child>>>,
    writer_tx: Option<mpsc::Sender<Vec<u8>>>,
    diag_watch: watch::Sender<u64>,
    diagnostic_timeout: Duration,
}

impl RealStdioLspClient {
    /// Detects the server for `rel_path`, spawns it and completes the `initialize` handshake.
    ///
    /// Returns `Ok(None)` when no language server for the file's extension is installed.
    pub async fn spawn_for_path(
        workspace_root: impl Into<PathBuf>,
        rel_path: &str,
    ) -> Result<Option<Self>, ToolError> {
        let ext = Path::new(rel_path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(det) = detect_language_server(&ext) else {
            return Ok(None);
        };
        Self::spawn(det, workspace_root.into()).await.map(Some)
    }

    /// Spawns the given detected server and completes the `initialize` handshake.
    pub async fn spawn(
        det: DetectedLanguageServer,
        workspace_root: PathBuf,
    ) -> Result<Self, ToolError> {
        let binary_label = format!("real_process:{}", det.binary);
        let mut cmd = Command::new(&det.binary);
        cmd.args(&det.args);
        cmd.current_dir(&workspace_root);
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::null());
        cmd.kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| ToolError::Lsp(format!("failed to spawn '{}': {e}", det.binary)))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| ToolError::Lsp(format!("'{}' has no stdin", det.binary)))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ToolError::Lsp(format!("'{}' has no stdout", det.binary)))?;

        let inner = Arc::new(StdMutex::new(Inner {
            next_id: 0,
            pending: HashMap::new(),
            diagnostics: HashMap::new(),
            global_diag_seq: 0,
            crashed: false,
            open_docs: HashSet::new(),
        }));
        let child_arc = Arc::new(StdMutex::new(Some(child)));
        let (diag_watch, _) = watch::channel(0u64);

        // Writer task: owns stdin, frames are pushed through the channel (no lock held across await).
        let (writer_tx, mut writer_rx) = mpsc::channel::<Vec<u8>>(256);
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(frame) = writer_rx.recv().await {
                if stdin.write_all(&frame).await.is_err() {
                    break;
                }
                if stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        // Reader task: owns stdout, decodes frames, routes responses + `publishDiagnostics`.
        // It must NOT hold a clone of the `Child` handle, or `kill_on_drop` would never fire
        // (the reader would keep the process alive until stdout EOF, which only happens on death).
        let inner_r = inner.clone();
        let diag_tx = diag_watch.clone();
        let writer_rx = writer_tx.clone();
        tokio::spawn(async move {
            let mut stdout = stdout;
            let mut buf = BytesMut::new();
            let mut read_buf = vec![0u8; 8192];
            loop {
                let n = match stdout.read(&mut read_buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&read_buf[..n]);
                loop {
                    match try_decode_lsp_jsonrpc_frame(&mut buf) {
                        Ok(Some(msg)) => handle_message(&inner_r, &diag_tx, &writer_rx, msg),
                        Ok(None) => break,
                        Err(_) => {
                            // Resync on a corrupt frame instead of spinning forever.
                            buf.clear();
                            break;
                        }
                    }
                }
            }
            inner_r.lock().crashed = true;
        });

        let client = Self {
            language_id: det.language_id.to_string(),
            workspace_root,
            binary_label: binary_label.clone(),
            inner,
            child: child_arc,
            writer_tx: Some(writer_tx),
            diag_watch,
            diagnostic_timeout: LSP_DIAGNOSTIC_TIMEOUT,
        };
        client
            .initialize_with_crash_watch(&det.binary)
            .await?;
        Ok(client)
    }

    /// Label for the `source` field of every diagnostic this client produces.
    pub fn lsp_source_label(&self) -> String {
        self.binary_label.clone()
    }

    /// Resolved executable name (e.g. `/opt/anaconda3/bin/pylsp`).
    pub fn binary_name(&self) -> &str {
        // `binary_label` is `real_process:<binary>`; the label is stored verbatim.
        self.binary_label
            .strip_prefix("real_process:")
            .unwrap_or(&self.binary_label)
    }

    /// PID of the spawned language server, if still attached.
    pub fn pid(&self) -> Option<u32> {
        self.child
            .lock()
            .as_ref()
            .and_then(|c| c.id())
    }

    /// Whether the underlying process has exited or the reader observed stdout EOF.
    pub fn has_crashed(&self) -> bool {
        let inner = self.inner.lock();
        if inner.crashed {
            return true;
        }
        drop(inner);
        match self.child.lock().as_mut() {
            Some(child) => !matches!(child.try_wait(), Ok(None)),
            None => true,
        }
    }

    /// `didOpen`/`didChange` + bounded wait for real `publishDiagnostics` for `path`.
    pub async fn collect_diagnostics(
        &self,
        path: &str,
        content: &str,
        timeout: Duration,
    ) -> Result<Vec<LspDiagnostic>, ToolError> {
        if !self.is_healthy() {
            return Err(ToolError::Lsp(format!(
                "LSP process '{}' has crashed",
                self.binary_name()
            )));
        }
        let abs = self.abs_path(path);
        let uri = file_uri(&abs);
        let mut rx = self.diag_watch.subscribe();
        let start_seq = self.inner.lock().global_diag_seq;

        let opened = self.inner.lock().open_docs.contains(&uri);
        if opened {
            self.did_change(&uri, content).await?;
        } else {
            self.did_open(&uri, content).await?;
        }
        self.did_save(&uri, content).await?;

        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let g = self.inner.lock();
                if let Some((seq, diags)) = g.diagnostics.get(&abs)
                    && *seq > start_seq
                {
                    return Ok(finalize_diags(diags, path, &self.binary_label));
                }
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            match tokio::time::timeout_at(deadline, rx.changed()).await {
                Ok(Ok(())) => continue,
                _ => break,
            }
        }
        // Timed out waiting for a fresh publish: return whatever we already cached (possibly empty).
        let g = self.inner.lock();
        Ok(finalize_diags(
            g.diagnostics
                .get(&abs)
                .map(|(_, d)| d.as_slice())
                .unwrap_or(&[]),
            path,
            &self.binary_label,
        ))
    }

    fn abs_path(&self, path: &str) -> String {
        let p = Path::new(path);
        if p.is_absolute() {
            path.to_string()
        } else {
            self.workspace_root.join(path).to_string_lossy().into_owned()
        }
    }

    async fn initialize(&self) -> Result<(), ToolError> {
        let root_uri = file_uri(&self.workspace_root.to_string_lossy());
        let params = json!({
            "processId": null,
            "rootUri": root_uri,
            "rootPath": self.workspace_root.to_string_lossy(),
            "capabilities": {
                "textDocument": { "publishDiagnostics": { "relatedInformation": true } }
            },
            "workspaceFolders": [{ "uri": root_uri, "name": "nexus-workspace" }]
        });
        let _ = self
            .request_with_timeout("initialize", params, LSP_INIT_TIMEOUT)
            .await?;
        self.notify("initialized", json!({})).await?;
        Ok(())
    }

    /// Completes the `initialize` handshake but aborts fast when the spawned process exits before it
    /// finishes, instead of waiting out [`LSP_INIT_TIMEOUT`]. This covers mis-installed servers — a
    /// `rustup` proxy whose toolchain lacks `rust-analyzer`, or any binary that dies on launch — so a
    /// dead server can never stall a post-write diagnostics pass for tens of seconds.
    async fn initialize_with_crash_watch(&self, binary: &str) -> Result<(), ToolError> {
        let init = self.initialize();
        tokio::pin!(init);
        loop {
            tokio::select! {
                res = &mut init => return res,
                _ = tokio::time::sleep(CRASH_POLL_INTERVAL) => {
                    if self.has_crashed() {
                        return Err(ToolError::Lsp(format!(
                            "LSP process '{binary}' exited before completing the initialize handshake (is it installed?)"
                        )));
                    }
                }
            }
        }
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, ToolError> {
        self.request_with_timeout(method, params, LSP_REQUEST_TIMEOUT)
            .await
    }

    async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ToolError> {
        let id = {
            let mut g = self.inner.lock();
            g.next_id += 1;
            g.next_id
        };
        let (tx, rx) = oneshot::channel();
        self.inner.lock().pending.insert(id, tx);
        let frame = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let bytes = encode_lsp_jsonrpc_frame(&frame)?;
        if let Some(tx) = &self.writer_tx {
            tx.send(bytes)
                .await
                .map_err(|e| ToolError::Lsp(format!("LSP writer closed: {e}")))?;
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res.map_err(ToolError::Lsp),
            Ok(Err(_)) => {
                self.inner.lock().pending.remove(&id);
                Err(ToolError::Lsp("LSP request channel dropped".into()))
            }
            Err(_) => {
                self.inner.lock().pending.remove(&id);
                Err(ToolError::Lsp(format!(
                    "LSP request '{method}' timed out after {timeout:?}"
                )))
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), ToolError> {
        let frame = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        let bytes = encode_lsp_jsonrpc_frame(&frame)?;
        if let Some(tx) = &self.writer_tx {
            tx.send(bytes)
                .await
                .map_err(|e| ToolError::Lsp(format!("LSP writer closed: {e}")))?;
        }
        Ok(())
    }

    async fn did_open(&self, uri: &str, content: &str) -> Result<(), ToolError> {
        let params = json!({
            "textDocument": {
                "uri": uri,
                "languageId": self.language_id,
                "version": 1,
                "text": content
            }
        });
        self.notify("textDocument/didOpen", params).await?;
        self.inner.lock().open_docs.insert(uri.to_string());
        Ok(())
    }

    async fn did_change(&self, uri: &str, content: &str) -> Result<(), ToolError> {
        let params = json!({
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [{ "text": content }]
        });
        self.notify("textDocument/didChange", params).await
    }

    async fn did_save(&self, uri: &str, content: &str) -> Result<(), ToolError> {
        let params = json!({ "textDocument": { "uri": uri }, "text": content });
        self.notify("textDocument/didSave", params).await
    }
}

fn file_uri(abs_path: &str) -> String {
    format!("file://{abs_path}")
}

fn uri_to_path(uri: &str) -> Option<String> {
    url::Url::parse(uri)
        .ok()?
        .to_file_path()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

fn finalize_diags(diags: &[LspDiagnostic], rel_path: &str, source: &str) -> Vec<LspDiagnostic> {
    diags
        .iter()
        .cloned()
        .map(|mut d| {
            d.path = rel_path.to_string();
            d.source = source.to_string();
            d
        })
        .collect()
}

fn handle_message(
    inner: &Arc<StdMutex<Inner>>,
    diag_tx: &watch::Sender<u64>,
    writer: &mpsc::Sender<Vec<u8>>,
    msg: Value,
) {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).map(str::to_string);
    match (id, method) {
        // Response to one of our requests.
        (Some(id), None) => {
            if let Some(id_num) = id.as_u64()
                && let Some(tx) = inner.lock().pending.remove(&id_num)
            {
                let result = if msg.get("error").is_some() {
                    Err(format!("LSP error response: {msg}"))
                } else {
                    Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                };
                let _ = tx.send(result);
            }
        }
        // Server→client request (e.g. `window/workDoneProgress/create`); answer `null` so servers
        // that gate on the reply (rust-analyzer, some pyright builds) do not stall.
        (Some(id), Some(_method)) => {
            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": null });
            if let Ok(bytes) = encode_lsp_jsonrpc_frame(&resp) {
                let _ = writer.try_send(bytes);
            }
        }
        // Notification.
        (None, Some(method)) => {
            if method == "textDocument/publishDiagnostics"
                && let Some(params) = msg.get("params")
            {
                let uri = params
                    .get("uri")
                    .and_then(|u| u.as_str())
                    .unwrap_or("")
                    .to_string();
                let path = uri_to_path(&uri).unwrap_or(uri);
                let diags = parse_diagnostics(params);
                let mut g = inner.lock();
                g.global_diag_seq += 1;
                let seq = g.global_diag_seq;
                g.diagnostics.insert(path, (seq, diags));
                let _ = diag_tx.send_replace(seq);
            }
        }
        (None, None) => {}
    }
}

fn parse_diagnostics(params: &Value) -> Vec<LspDiagnostic> {
    let Some(arr) = params.get("diagnostics").and_then(|d| d.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for d in arr {
        let severity = match d.get("severity").and_then(|s| s.as_i64()).unwrap_or(0) {
            1 => DiagnosticSeverity::Error,
            2 => DiagnosticSeverity::Warning,
            3 => DiagnosticSeverity::Information,
            _ => DiagnosticSeverity::Hint,
        };
        let start = d
            .get("range")
            .and_then(|r| r.get("start"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        // LSP positions are 0-based; expose 1-based line/column for human consistency.
        let line = start.get("line").and_then(|l| l.as_u64()).unwrap_or(0) as u32 + 1;
        let column = start
            .get("character")
            .and_then(|c| c.as_u64())
            .unwrap_or(0) as u32
            + 1;
        out.push(LspDiagnostic {
            path: String::new(),
            line,
            column,
            severity,
            code: d.get("code").map(|c| c.to_string()),
            message: d
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .to_string(),
            source: String::new(),
        });
    }
    out
}

fn parse_locations(result: Value) -> Vec<LspLocation> {
    fn one(loc: &Value) -> Option<LspLocation> {
        let uri = loc.get("uri")?.as_str()?;
        let path = uri_to_path(uri)?;
        let range = loc.get("range")?;
        let start = range.get("start")?;
        let end = range.get("end")?;
        Some(LspLocation {
            path,
            start_line: start.get("line")?.as_u64()? as u32 + 1,
            start_col: start.get("character")?.as_u64()? as u32 + 1,
            end_line: end.get("line")?.as_u64()? as u32 + 1,
            end_col: end.get("character")?.as_u64()? as u32 + 1,
        })
    }
    match result {
        Value::Null => Vec::new(),
        Value::Array(arr) => arr.iter().filter_map(one).collect(),
        other => one(&other).into_iter().collect(),
    }
}

fn parse_hover(result: Value) -> Option<String> {
    match result {
        Value::Null => None,
        other => {
            let contents = other.get("contents").cloned().unwrap_or(other);
            match contents {
                Value::String(s) => Some(s),
                Value::Array(arr) => arr
                    .iter()
                    .filter_map(|v| v.as_str().or_else(|| v.get("value")?.as_str()))
                    .map(str::to_string)
                    .reduce(|a, b| format!("{a}\n{b}")),
                Value::Object(o) => o
                    .get("value")
                    .and_then(Value::as_str)
                    .or_else(|| o.get("language").and_then(Value::as_str))
                    .map(str::to_string),
                _ => None,
            }
        }
    }
}

#[async_trait]
impl LspLanguageClient for RealStdioLspClient {
    fn language_id(&self) -> &str {
        &self.language_id
    }

    fn is_healthy(&self) -> bool {
        !self.has_crashed()
    }

    async fn notify_did_save(
        &self,
        path: &str,
        content: &str,
    ) -> Result<Vec<LspDiagnostic>, ToolError> {
        self.collect_diagnostics(path, content, self.diagnostic_timeout)
            .await
    }

    async fn goto_definition(
        &self,
        path: &str,
        line: u32,
        col: u32,
    ) -> Result<Vec<LspLocation>, ToolError> {
        let abs = self.abs_path(path);
        let params = json!({
            "textDocument": { "uri": file_uri(&abs) },
            "position": { "line": line.saturating_sub(1), "character": col.saturating_sub(1) }
        });
        let resp = self.request("textDocument/definition", params).await?;
        Ok(parse_locations(resp))
    }

    async fn hover(&self, path: &str, line: u32, col: u32) -> Result<Option<String>, ToolError> {
        let abs = self.abs_path(path);
        let params = json!({
            "textDocument": { "uri": file_uri(&abs) },
            "position": { "line": line.saturating_sub(1), "character": col.saturating_sub(1) }
        });
        let resp = self.request("textDocument/hover", params).await?;
        Ok(parse_hover(resp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_is_total_and_maps_extensions_to_languages() {
        // These must simply not panic; presence of the binary is environment-dependent.
        let _ = detect_language_server("rs");
        let _ = detect_language_server("py");
        let _ = detect_language_server("ts");
        let _ = detect_language_server("go");
        let _ = detect_language_server("cpp");
        // Unsupported extensions must return None deterministically.
        assert!(detect_language_server("txt").is_none());
        assert!(detect_language_server("").is_none());
    }

    #[test]
    fn file_uri_and_percent_decoding_round_trip() {
        let uri = file_uri("/tmp/nexus ws/bad file.py");
        assert_eq!(uri_to_path(&uri).as_deref(), Some("/tmp/nexus ws/bad file.py"));
    }

    #[test]
    fn diagnostic_parsing_maps_severity_and_positions() {
        let params = json!({
            "uri": "file:///tmp/bad.py",
            "diagnostics": [
                { "range": { "start": { "line": 0, "character": 3 }, "end": { "line": 0, "character": 4 } },
                  "severity": 1, "code": "E0001", "message": "invalid syntax" }
            ]
        });
        let diags = parse_diagnostics(&params);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diags[0].line, 1);
        assert_eq!(diags[0].column, 4);
        assert_eq!(diags[0].message, "invalid syntax");
    }
}

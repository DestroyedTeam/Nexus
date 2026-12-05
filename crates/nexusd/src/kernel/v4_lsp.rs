//! Real external LSP language-server subprocess pool keyed by `(workspace_root, language)`.
//!
//! The pool keeps a warm, resident [`RealStdioLspClient`] per workspace+language so post-write
//! diagnostics come from a real compiler (rust-analyzer / pylsp / pyright / gopls / clangd / …)
//! rather than a syntax-only fallback. Crashed clients are transparently recycled (re-spawned) on
//! the next request, and every returned diagnostic carries `source = "real_process:<binary>"` so a
//! real process can never be confused with `syntax_fallback`.

use nexus_tools::{LspDiagnostic, LspLanguageClient, RealStdioLspClient};
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Default post-write diagnostic budget applied per file by the pool.
pub(crate) const LSP_POOL_DIAGNOSTIC_BUDGET: Duration = Duration::from_secs(3);

pub(crate) struct LspPool {
    clients: RwLock<BTreeMap<(String, String), Arc<RealStdioLspClient>>>,
    diagnostic_budget: Duration,
}

impl Default for LspPool {
    fn default() -> Self {
        Self::new()
    }
}

impl LspPool {
    pub(crate) fn new() -> Self {
        Self {
            clients: RwLock::new(BTreeMap::new()),
            diagnostic_budget: LSP_POOL_DIAGNOSTIC_BUDGET,
        }
    }

    /// Returns a warm (or freshly spawned) real LSP client for `(workspace_root, language)` of
    /// `rel_path`, if a server for that language is installed locally. Crashed entries are dropped
    /// and re-spawned, giving transparent crash recovery.
    pub(crate) async fn get_or_spawn(
        &self,
        workspace_root: &Path,
        rel_path: &str,
    ) -> Option<Arc<RealStdioLspClient>> {
        let language = language_for_path(rel_path)?;
        let key = (
            workspace_root.to_string_lossy().into_owned(),
            language.to_string(),
        );
        if let Some(existing) = self.clients.read().get(&key).cloned()
            && existing.is_healthy()
        {
            return Some(existing);
        }
        // Crashed or absent: re-spawn.
        self.clients.write().remove(&key);
        let client = RealStdioLspClient::spawn_for_path(workspace_root, rel_path)
            .await
            .ok()
            .flatten()?;
        let arc = Arc::new(client);
        self.clients.write().insert(key, arc.clone());
        Some(arc)
    }

    /// Collects real compiler diagnostics for `written_files` (`(rel_path, content)`), spawning
    /// warm clients on first use. Files with no installed server are silently skipped (callers then
    /// label the result `syntax_fallback`).
    pub(crate) async fn collect_diagnostics(
        &self,
        workspace_root: &Path,
        written_files: &[(String, String)],
    ) -> Vec<LspDiagnostic> {
        let mut out = Vec::new();
        for (rel_path, content) in written_files {
            let Some(client) = self.get_or_spawn(workspace_root, rel_path).await else {
                continue;
            };
            if let Ok(diags) = client
                .collect_diagnostics(rel_path, content, self.diagnostic_budget)
                .await
            {
                out.extend(diags);
            }
        }
        out
    }
}

fn language_for_path(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rust"),
        "py" => Some("python"),
        "ts" | "tsx" => Some("typescript"),
        "js" | "jsx" => Some("javascript"),
        "go" => Some("go"),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" => Some("cpp"),
        _ => None,
    }
}

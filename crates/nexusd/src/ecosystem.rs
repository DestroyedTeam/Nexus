//! M2 Ecosystem Hub inside `nexusd`: wires `T2` (`nexus-mcp` 8 built-in first-party pillars
//! including **RWI Native Computer Use**, `nexus-providers`, `nexus-tools`) directly into `T1`'s
//! `NexusVault`, `PolicyEngine`, `SqliteStorage`, `MemoryEngine`, `StateGraph`, and `SessionManager`.

use nexus_mcp::builtin::{
    ConfigVaultBacking, ControlledPreviewTab, DEFAULT_FETCH_MAX_BYTES, GitStatusSummary,
    GitTurnSnapshot, HttpWebBackend, PrChecksAndReviews, PrReviewReplyReceipt, RagMcpBackend,
    TieredMemoryEntry, WebMcpBackend, WorktreeInfo, html_to_markdown,
};
use nexus_mcp::{
    ArtifactStore, ArtifactsMcpBackend, BuiltinBackends, ComputerUseIntentRouter,
    ComputerUseMcpBackend, ERR_L2_COMPUTER_USE_SELF_TAMPER, GitPrMcpBackend, InProcessMcpRouter,
    LazyToolAssembler, LiveRwiBackend, McpCallContext, McpError, McpToolDescriptor, MemoryMcpBackend,
    MemoryTier, RwiDiscoveryConfig, SERVER_ID_COMPUTER_USE, SUBSTRATE_RWI, SecretPresenceSidecar,
    SecretVaultSink, classify_rwi_tool_risk, discover_local_ecosystem, normalize_rwi_tool_name,
    probe_sandbox_exec_available, rwi_args_hit_self_tamper,
};
use nexus_rag::{
    DeterministicHashEmbeddingProvider, EmbeddingProvider, LexicalProximityReranker,
    OpenAiCompatibleEmbeddingProvider, RagEngine, VectorStore,
};
use nexus_memory::{MemoryEngine, inspect_for_prompt_injection};
use nexus_policy::{PolicyEngine, parse_pty_command};
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_providers::{
    AnthropicMessagesConfig, AnthropicMessagesProvider, ClaudeCliAcpTransport,
    ClaudeOfficialAcpConfig, ClaudeOfficialAcpConnector, CodexAppServerConfig,
    CodexAppServerConnector, CodexCliRpcTransport, DuplicateAuthSnapshotRegistry, GeminiConfig,
    GeminiProvider, LayeredSecretResolver, LocalEngineKind, LocalInferenceProvider, ModelProvider,
    OpenAiCompatibleConfig, OpenAiCompatibleProvider, OpenAiVendor, OpenAiWireMode,
    SingleflightRefreshGroup, Zeroizing,
};
use nexus_pty_shim::{
    PtyShimClient, PtySpawnOutcome, PtySpawnSpec, SeatbeltSpawnSpec, ShimRpcRequest,
    ShimRpcResponse,
};
use nexus_session::{SessionActorHandle, SessionManager};
use nexus_storage::{SqliteStorage, StagedDiffBatchRecord, StagedFileSnapshot};
use nexus_tools::{
    CodeIntelEngine, EffectIntentWalSink, FsReadEngine, FsReadRequest, FsReadResponse, GitWorktreePrEngine, LexicographicalPathLockTable,
    PtyExecResponse, ToolError, managed_tool_output_dir, resolve_confined_path,
};
use nexus_types::{
    ArtifactRecord, BackgroundTaskSummary, BenchmarkMetrics, CallerOrigin, ComputerUseSubstrateStatus,
    ConfigRiskLevel, DiffBatchId, EffectIntent, McpServerStatusSummary, MemoryId, MemoryScope,
    MemoryStatus, PluginStatusSummary, SessionId, SessionSummary, SkillSummary, StagedDiffBatchSummary,
    StagedFileDiff,
};
use nexus_vault::NexusVault;
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ulid::Ulid;

pub(crate) const MAX_AGENT_TOOL_ITERATIONS: usize = 80;
pub(crate) const MAX_TOOL_OUTPUT_BYTES: usize = 48 * 1024;
const JSON_SPILL_FIELD_THRESHOLD_BYTES: usize = 8 * 1024;
const JSON_SPILL_FIELDS: &[&str] = &["output_head_tail", "stdout", "stderr", "rendered", "output", "content"];

fn spill_text_for_output(raw_output: &str) -> String {
    let Ok(mut value) = serde_json::from_str::<Value>(raw_output) else {
        return raw_output.to_string();
    };
    if let Value::Object(fields) = &mut value {
        let selected = JSON_SPILL_FIELDS
            .iter()
            .filter_map(|name| match fields.get(*name) {
                Some(Value::String(text))
                    if text.contains('\n') || text.len() > JSON_SPILL_FIELD_THRESHOLD_BYTES =>
                {
                    Some((*name, text.len()))
                }
                _ => None,
            })
            .max_by_key(|(_, len)| *len);
        if let Some((field_name, _)) = selected {
            let text = match fields.remove(field_name) {
                Some(Value::String(text)) => text,
                _ => unreachable!("selected JSON spill field disappeared"),
            };
            let metadata = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string());
            let field_text = if text.contains('\n') {
                text
            } else {
                let mut wrapped = String::with_capacity(
                    text.len() + text.len() / JSON_SPILL_FIELD_THRESHOLD_BYTES + 1,
                );
                let mut start = 0;
                while start < text.len() {
                    let mut end = (start + JSON_SPILL_FIELD_THRESHOLD_BYTES).min(text.len());
                    while end < text.len() && !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    wrapped.push_str(&text[start..end]);
                    if end < text.len() {
                        wrapped.push('\n');
                    }
                    start = end;
                }
                wrapped
            };
            return format!("{metadata}\n--- {field_name} ---\n{field_text}");
        }
        if fields.get("matches").is_some_and(Value::is_array) {
            return serde_json::to_string_pretty(&value).unwrap_or_else(|_| raw_output.to_string());
        }
    }
    // Preserve line-addressability for any valid JSON that did not use targeted extraction.
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| raw_output.to_string())
}

/// Bounds one tool result for the next LLM request while preserving diagnostic tails and saving
/// the complete result for an explicit follow-up `fs_read`.
pub(crate) fn bound_tool_output_for_llm(tool_name: &str, call_id: &str, raw_output: &str) -> String {
    if raw_output.len() <= MAX_TOOL_OUTPUT_BYTES {
        return raw_output.to_string();
    }
    let safe_id: String = call_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .collect();
    let safe_tool: String = tool_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .collect();
    let dir = managed_tool_output_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let now = std::time::SystemTime::now();
        for entry in entries.flatten() {
            let path = entry.path();
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > Duration::from_secs(24 * 60 * 60));
            if stale {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let path = dir.join(format!("{safe_id}.txt"));
    let spill_text = spill_text_for_output(raw_output);
    let _ = std::fs::write(&path, spill_text.as_bytes());

    if spill_text.len() <= MAX_TOOL_OUTPUT_BYTES {
        return spill_text;
    }

    let head_target = MAX_TOOL_OUTPUT_BYTES * 20 / 100;
    let tail_target = MAX_TOOL_OUTPUT_BYTES.saturating_sub(head_target);
    let mut head_end = head_target.min(spill_text.len());
    while head_end > 0 && !spill_text.is_char_boundary(head_end) { head_end -= 1; }
    let mut tail_start = spill_text.len().saturating_sub(tail_target);
    while tail_start < spill_text.len() && !spill_text.is_char_boundary(tail_start) { tail_start += 1; }
    let total_lines = if spill_text.is_empty() { 0 } else { spill_text.lines().count() };
    let line_at = |offset: usize| {
        spill_text[..offset].bytes().filter(|b| *b == b'\n').count() + 1
    };
    let head_end_line = line_at(head_end).min(total_lines.max(1));
    let tail_start_line = line_at(tail_start).min(total_lines.max(1));
    let notice = format!(
        "[Output truncated: source_bytes={}, spill_bytes={}, total_lines={}, omitted_byte_range={}..{}; full output saved to {}. Read a slice with fs_read {{\"path\":\"{}\",\"start_line\":1,\"end_line\":{}}} or continue with start_line={} end_line={}.]",
        raw_output.len(),
        spill_text.len(),
        total_lines,
        head_end,
        tail_start,
        path.display(),
        path.display(),
        head_end_line,
        tail_start_line,
        total_lines.max(1),
    );
    format!(
        "{}\n[tool={safe_tool}] {notice}\n{}",
        &spill_text[..head_end],
        &spill_text[tail_start..]
    )
}

/// Returns `true` when a qualified MCP tool name is one of the `nexus-artifacts` publish tools that
/// produce an `ArtifactRecord` (and therefore warrant an `ArtifactPublished` semantic event).
fn is_artifact_publish_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "mcp__nexus-artifacts__create_artifact"
            | "mcp__nexus-artifacts__artifact_publish_markdown"
            | "mcp__nexus-artifacts__artifact_publish_html_card"
    )
}

pub(crate) fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

struct TurnExecutionGuard {
    sessions: SessionManager,
    session_id: SessionId,
    armed: bool,
}

impl TurnExecutionGuard {
    fn new(sessions: SessionManager, session_id: SessionId) -> Self {
        Self { sessions, session_id, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TurnExecutionGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let sessions = self.sessions.clone();
        let session_id = self.session_id.clone();
        drop(tokio::spawn(async move {
            let Ok(actor) = sessions.get_actor(&session_id) else { return; };
            let Ok(summary) = actor.summary().await else { return; };
            if summary.status == nexus_types::SessionStatus::Running {
                let _ = actor.commit_event(
                    SemanticEventPayload::TurnCancelled {
                        reason: "turn_execution_aborted".into(),
                        partial_summary: None,
                    },
                    Some(nexus_types::SessionStatus::Idle),
                ).await;
            }
        }));
    }
}

pub(crate) fn host_seatbelt_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(probe_sandbox_exec_available)
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_listallpids(buffer: *mut std::ffi::c_void, buffersize: i32) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, buffersize: u32) -> i32;
    fn proc_name(pid: i32, buffer: *mut std::ffi::c_void, buffersize: u32) -> i32;
}

/// Native, read-only process inventory used instead of `ps` inside Seatbelt. The macOS path calls
/// libproc directly; Linux uses `/proc` and other platforms return an empty, explicit inventory.
pub(crate) fn process_list_payload(filter: Option<&str>, limit: Option<u64>) -> Value {
    let filter_terms: Vec<String> = filter
        .unwrap_or("")
        .split('|')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let matches_filter = |name: &str, path: &str| -> bool {
        if filter_terms.is_empty() {
            return true;
        }
        let name_low = name.to_ascii_lowercase();
        let path_low = path.to_ascii_lowercase();
        filter_terms
            .iter()
            .any(|term| name_low.contains(term) || path_low.contains(term))
    };
    let limit = limit.unwrap_or(50).clamp(1, 200) as usize;
    let mut processes = Vec::new();

    #[cfg(target_os = "macos")]
    unsafe {
        let count = proc_listallpids(std::ptr::null_mut(), 0);
        if count > 0 {
            let mut pids = vec![0i32; count as usize];
            let actual = proc_listallpids(
                pids.as_mut_ptr().cast(),
                (pids.len() * std::mem::size_of::<i32>()) as i32,
            );
            for pid in pids.into_iter().take(actual.max(0) as usize).filter(|pid| *pid > 0) {
                let mut path = [0u8; 4096];
                let path_len = proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32);
                let path = if path_len > 0 {
                    String::from_utf8_lossy(&path[..path_len as usize]).into_owned()
                } else {
                    String::new()
                };
                let mut name = [0u8; 256];
                let name_len = proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32);
                let name = if name_len > 0 {
                    String::from_utf8_lossy(&name[..name_len as usize]).into_owned()
                } else {
                    path.rsplit('/').next().unwrap_or("").to_string()
                };
                if matches_filter(&name, &path) {
                    processes.push(json!({ "pid": pid, "name": name, "path": path }));
                }
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(pid) = file_name.to_string_lossy().parse::<u32>().ok() else {
                continue;
            };
            let path = std::fs::read_link(entry.path().join("exe"))
                .ok()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            let name = std::fs::read_to_string(entry.path().join("comm"))
                .unwrap_or_default()
                .trim()
                .to_string();
            if matches_filter(&name, &path) {
                processes.push(json!({ "pid": pid, "name": name, "path": path }));
            }
        }
    }

    // Prioritize user desktop `.app` bundles ahead of background OS daemons when truncating to `limit`,
    // so unfiltered queries always include running GUI apps (e.g., high-PID apps under /Applications/).
    processes.sort_by_key(|process| {
        let path = process.get("path").and_then(Value::as_str).unwrap_or("");
        let tier: u8 = if path.starts_with("/Applications/")
            || path.contains("/Users/") && path.contains(".app/Contents/MacOS/")
        {
            0
        } else if path.contains(".app/Contents/MacOS/") {
            1
        } else {
            2
        };
        let pid = process.get("pid").and_then(Value::as_u64).unwrap_or(0);
        (tier, pid)
    });
    processes.truncate(limit);
    json!({
        "ok": true,
        "source": if cfg!(target_os = "macos") { "libproc" } else { "procfs" },
        "count": processes.len(),
        "processes": processes,
    })
}

/// Path of the durable plugin-enable/disable override map (persists across `nexusd` reboots).
fn plugin_overrides_file(vault: &NexusVault) -> Option<PathBuf> {
    let dir = vault.vault_path().parent()?.to_path_buf();
    Some(dir.join("plugin_overrides.json"))
}

/// Loads persisted plugin overrides (`plugin_id -> enabled`) from the daemon data dir.
fn load_plugin_overrides(vault: &NexusVault) -> BTreeMap<String, bool> {
    let Some(path) = plugin_overrides_file(vault) else {
        return BTreeMap::new();
    };
    match std::fs::read_to_string(&path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => BTreeMap::new(),
    }
}

/// Atomically writes `bytes` to `path` via a same-directory temp file + rename: a concurrent reader
/// never observes a torn/partial file, and the write survives daemon restarts.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(".nexus-atomic-{}.tmp", Ulid::new()));
    std::fs::write(&tmp, bytes)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Parsed YAML-ish frontmatter + body of a `SKILL.md` file.
struct ParsedSkillFrontmatter {
    name: String,
    description: String,
    allowed_tools: Vec<String>,
    body: String,
}

/// Minimal `SKILL.md` parser: leading `---` YAML frontmatter (`name`, `description`, `allowed-tools`
/// list) followed by the markdown instruction body.
fn parse_skill_markdown(content: &str) -> ParsedSkillFrontmatter {
    let mut name = String::new();
    let mut description = String::new();
    let mut allowed_tools: Vec<String> = Vec::new();
    let mut body = content.to_string();

    if let Some(rest) = content.strip_prefix("---")
        && let Some(end) = rest.find("\n---")
    {
        let fm = &rest[..end];
        body = rest[end + 4..].trim_start().to_string();
        let mut current_list: Option<String> = None;
        for raw in fm.lines() {
            let line = raw.trim_end();
            if let Some(item) = line.trim_start().strip_prefix("- ") {
                if let Some(key) = &current_list
                    && matches!(key.as_str(), "allowed-tools" | "allowed_tools")
                {
                    allowed_tools.push(item.trim().to_string());
                }
                continue;
            }
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                match key.as_str() {
                    "name" => name = val,
                    "description" => description = val,
                    "allowed-tools" | "allowed_tools" => {
                        current_list = Some(key);
                    }
                    _ => {}
                }
            } else {
                current_list = None;
            }
        }
    }

    ParsedSkillFrontmatter {
        name,
        description,
        allowed_tools,
        body,
    }
}

/// Discovers executable `SKILL.md` skills from every registered workspace project
/// (`<root>/.nexus/skills/*/SKILL.md` and `<root>/.claude/skills/*/SKILL.md`) first, followed by
/// global user & Magpie Library skill directories (unless `NEXUS_DISABLE_GLOBAL_SKILLS=1`),
/// deduplicating by skill `id` with project-local priority and returning results sorted by `id`.
fn discover_skills(storage: Option<&SqliteStorage>) -> Vec<SkillSummary> {
    let mut project_roots: Vec<PathBuf> = Vec::new();
    if let Some(s) = storage
        && let Ok(projects) = s.list_workspace_projects()
    {
        project_roots.extend(
            projects
                .into_iter()
                .map(|p| PathBuf::from(p.root_path))
                .filter(|p| !is_filesystem_root(p)),
        );
    }
    let cwd = safe_default_workspace_root();
    if !project_roots.iter().any(|r| r == &cwd) {
        project_roots.push(cwd);
    }

    let mut global_skill_dirs: Vec<PathBuf> = Vec::new();
    let disable_global = std::env::var("NEXUS_DISABLE_GLOBAL_SKILLS")
        .ok()
        .as_deref()
        == Some("1");
    if !disable_global
        && let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
    {
        global_skill_dirs.push(home.join(".nexus/skills"));
        global_skill_dirs.push(home.join(".config/magpie/library/skills"));
        global_skill_dirs.push(home.join(".agents/skills"));
        global_skill_dirs.push(home.join(".claude/skills"));
    }

    discover_skills_with_dirs(&project_roots, &global_skill_dirs)
}

fn discover_skills_with_dirs(
    project_roots: &[PathBuf],
    global_skill_dirs: &[PathBuf],
) -> Vec<SkillSummary> {
    let mut scan_dirs: Vec<PathBuf> = Vec::new();
    for root in project_roots {
        for sub in [".nexus/skills", ".claude/skills"] {
            let candidate = root.join(sub);
            if !scan_dirs.iter().any(|d| d == &candidate) {
                scan_dirs.push(candidate);
            }
        }
    }
    for dir in global_skill_dirs {
        if !scan_dirs.iter().any(|d| d == dir) {
            scan_dirs.push(dir.clone());
        }
    }

    let mut seen_ids = std::collections::HashSet::<String>::new();
    let mut out = Vec::new();
    for base in scan_dirs {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut skill_dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        skill_dirs.sort();
        for skill_dir in skill_dirs {
            // `Path::is_dir` follows symlinks (e.g., `~/.agents/skills/* -> ~/.config/magpie/library/skills/*`).
            if !skill_dir.is_dir() {
                continue;
            }
            let md = skill_dir.join("SKILL.md");
            let Ok(content) = std::fs::read_to_string(&md) else {
                continue;
            };
            let parsed = parse_skill_markdown(&content);
            let dir_name = skill_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let name = if parsed.name.is_empty() {
                dir_name.clone()
            } else {
                parsed.name.clone()
            };
            if name.is_empty() || !seen_ids.insert(name.clone()) {
                continue;
            }
            out.push(SkillSummary {
                id: name.clone(),
                name,
                description: parsed.description,
                source_format: "SKILL.md".to_string(),
                source_path: md.to_string_lossy().into_owned(),
                allowed_tools: parsed.allowed_tools,
                enabled: true,
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Bridges `nexus-mcp`'s `SecretVaultSink` directly onto `T1`'s encrypted `NexusVault`.
struct VaultSecretSinkAdapter {
    vault: Arc<NexusVault>,
}

impl SecretVaultSink for VaultSecretSinkAdapter {
    fn store_secret(
        &self,
        dot_path: &str,
        plaintext: &str,
    ) -> Result<SecretPresenceSidecar, McpError> {
        let now_ms = now_epoch_ms();
        let sidecar = self
            .vault
            .store_credential(dot_path, "nexus-config", plaintext.as_bytes(), now_ms)
            .map_err(|e| McpError::BackendError(e.to_string()))?;
        Ok(SecretPresenceSidecar {
            cred_id: Some(sidecar.cred_id),
            configured: true,
            secret_redacted: true,
            updated_at_ms: Some(now_ms),
        })
    }

    fn delete_secret(&self, cred_id: &str) -> Result<(), McpError> {
        match self.vault.delete_secret(cred_id) {
            Ok(()) | Err(nexus_vault::VaultError::CredentialNotFound(_)) => Ok(()),
            Err(e) => Err(McpError::BackendError(e.to_string())),
        }
    }
}

/// Bridges `nexus-mcp`'s `ConfigVaultBacking` onto `T1`'s canonical encrypted `NexusVault` so
/// `NexusConfigServer` reads and writes canonical vault state without ephemeral RAM divergence.
struct VaultConfigBackingAdapter {
    vault: Arc<NexusVault>,
}

impl ConfigVaultBacking for VaultConfigBackingAdapter {
    fn read_canonical_view(&self) -> Result<Value, McpError> {
        self.vault
            .redacted_config_view()
            .map_err(|e| McpError::BackendError(e.to_string()))
    }

    fn apply_canonical_ops(
        &self,
        expected_revision: u64,
        ops: &[nexus_types::ConfigPatchOp],
    ) -> Result<u64, McpError> {
        let res = match self.vault.apply_l0_patch(expected_revision, ops) {
            Ok(rev) => Ok(rev),
            Err(nexus_vault::VaultError::ForbiddenRiskTier {
                actual: ConfigRiskLevel::L1Sensitive,
                ..
            }) => self.vault.apply_approved_l1_patch(expected_revision, ops),
            Err(e) => Err(e),
        };
        res.map_err(|e| match e {
            nexus_vault::VaultError::RevisionConflict { expected, actual } => {
                McpError::RevisionConflict { expected, actual }
            }
            other => McpError::BackendError(other.to_string()),
        })
    }
}

#[derive(Clone)]
struct MemoryEntrySideMeta {
    tier: MemoryTier,
    session_id: Option<SessionId>,
    quarantine_reasons: Vec<String>,
}

/// Real `MemoryMcpBackend` adapter backed by `MemoryEngine` (`SqliteStorage` FTS5 + quarantine guard).
struct LiveMemoryMcpAdapter {
    memory: MemoryEngine,
    side_meta: RwLock<BTreeMap<MemoryId, MemoryEntrySideMeta>>,
}

impl LiveMemoryMcpAdapter {
    fn new(memory: MemoryEngine) -> Self {
        Self {
            memory,
            side_meta: RwLock::new(BTreeMap::new()),
        }
    }
}

impl MemoryMcpBackend for LiveMemoryMcpAdapter {
    fn insert_entry(&self, mut entry: TieredMemoryEntry) -> Result<(), McpError> {
        if let Some(guard_reason) = inspect_for_prompt_injection(
            &entry.record.title,
            &entry.record.summary_card,
            &entry.record.full_body,
        ) {
            entry.record.status = MemoryStatus::Quarantined;
            if !entry
                .quarantine_reasons
                .iter()
                .any(|r| r.contains(&guard_reason))
            {
                entry.quarantine_reasons.push(guard_reason);
            }
        }

        self.memory
            .storage()
            .upsert_memory_blocking(&entry.record)
            .map_err(|e| McpError::BackendError(e.to_string()))?;

        if entry.record.status == MemoryStatus::Active
            && let Some(superseded_id) = &entry.record.supersedes_id
            && self
                .memory
                .get_memory(superseded_id)
                .map_err(|e| McpError::BackendError(e.to_string()))?
                .is_some()
        {
            self.memory
                .storage()
                .update_memory_status_blocking(
                    superseded_id,
                    MemoryStatus::Superseded,
                    entry.record.created_at_ms,
                )
                .map_err(|e| McpError::BackendError(e.to_string()))?;
        }

        self.side_meta.write().insert(
            entry.record.memory_id.clone(),
            MemoryEntrySideMeta {
                tier: entry.tier,
                session_id: entry.session_id,
                quarantine_reasons: entry.quarantine_reasons,
            },
        );
        Ok(())
    }

    fn list_entries(&self) -> Result<Vec<TieredMemoryEntry>, McpError> {
        let records = self
            .memory
            .list_memories(None, None, None)
            .map_err(|e| McpError::BackendError(e.to_string()))?;
        let meta_guard = self.side_meta.read();
        let mut out = Vec::with_capacity(records.len());

        for record in records {
            if let Some(meta) = meta_guard.get(&record.memory_id) {
                out.push(TieredMemoryEntry {
                    tier: meta.tier,
                    session_id: meta.session_id.clone(),
                    record,
                    quarantine_reasons: meta.quarantine_reasons.clone(),
                });
            } else {
                let inferred_tier = match record.scope {
                    MemoryScope::Global => MemoryTier::GlobalMemory,
                    MemoryScope::Project => MemoryTier::ProjectMemory,
                };
                out.push(TieredMemoryEntry {
                    tier: inferred_tier,
                    session_id: None,
                    record,
                    quarantine_reasons: Vec::new(),
                });
            }
        }
        Ok(out)
    }

    fn update_status(&self, memory_id: &MemoryId, status: MemoryStatus) -> Result<bool, McpError> {
        let exists = self
            .memory
            .get_memory(memory_id)
            .map_err(|e| McpError::BackendError(e.to_string()))?
            .is_some();
        if !exists {
            return Ok(false);
        }
        self.memory
            .storage()
            .update_memory_status_blocking(memory_id, status, now_epoch_ms())
            .map_err(|e| McpError::BackendError(e.to_string()))?;
        Ok(true)
    }

    fn record_hit(&self, memory_id: &MemoryId) -> Result<(), McpError> {
        self.memory
            .storage()
            .record_memory_hit_blocking(memory_id)
            .map_err(|e| McpError::BackendError(e.to_string()))
    }

    fn mark_verified(
        &self,
        memory_id: &MemoryId,
        new_status: MemoryStatus,
        verified_at_ms: i64,
    ) -> Result<bool, McpError> {
        let exists = self
            .memory
            .get_memory(memory_id)
            .map_err(|e| McpError::BackendError(e.to_string()))?
            .is_some();
        if !exists {
            return Ok(false);
        }
        if new_status == MemoryStatus::Active {
            self.memory
                .promote_quarantined_memory_with_override_blocking(memory_id, true, verified_at_ms)
                .map_err(|e| McpError::BackendError(e.to_string()))?;
            if let Some(meta) = self.side_meta.write().get_mut(memory_id) {
                meta.quarantine_reasons.clear();
            }
        } else {
            self.memory
                .storage()
                .update_memory_status_blocking(memory_id, new_status, verified_at_ms)
                .map_err(|e| McpError::BackendError(e.to_string()))?;
        }
        Ok(true)
    }
}

/// Real `GitPrMcpBackend` adapter backed by `nexus_tools::GitWorktreePrEngine`, gracefully
/// degrading when invoked on non-Git workspace directories.
struct LiveGitPrMcpAdapter {
    engine: Arc<GitWorktreePrEngine>,
    turn_seq: AtomicU64,
    replies: RwLock<Vec<PrReviewReplyReceipt>>,
}

impl LiveGitPrMcpAdapter {
    fn new() -> Self {
        Self {
            engine: Arc::new(GitWorktreePrEngine::new()),
            turn_seq: AtomicU64::new(0),
            replies: RwLock::new(Vec::new()),
        }
    }

    fn resolve_workspace_dir(&self, ctx: &McpCallContext) -> PathBuf {
        ctx.workspace_root
            .clone()
            .filter(|p| p.exists() && !is_filesystem_root(p))
            .unwrap_or_else(safe_default_workspace_root)
    }
}

impl GitPrMcpBackend for LiveGitPrMcpAdapter {
    fn list_worktrees<'life0, 'life1, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<WorktreeInfo>, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let engine = Arc::clone(&self.engine);
            let res = tokio::task::spawn_blocking(move || engine.list_worktrees(&repo_dir))
                .await
                .map_err(|e| McpError::BackendError(e.to_string()))?;

            match res {
                Ok(entries) => Ok(entries
                    .into_iter()
                    .map(|w| WorktreeInfo {
                        branch: w.branch.unwrap_or_else(|| "detached".to_string()),
                        path: w.path.display().to_string(),
                        head_sha: w.head_oid,
                        is_bare: false,
                    })
                    .collect()),
                Err(error) => Err(McpError::BackendError(format!(
                    "git list_worktrees failed: {error}"
                ))),
            }
        })
    }

    fn create_worktree<'life0, 'life1, 'life2, 'life3, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        branch: &'life2 str,
        base_ref: Option<&'life3 str>,
    ) -> Pin<Box<dyn Future<Output = Result<WorktreeInfo, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        'life3: 'async_trait,
        Self: 'async_trait,
    {
        let branch_owned = branch.to_string();
        let base_owned = base_ref.map(str::to_string);
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let sanitized = branch_owned.replace(['/', '\\', ' '], "-");
            let wt_parent = repo_dir
                .parent()
                .unwrap_or(&repo_dir)
                .join(".nexus-worktrees");
            let wt_target = wt_parent.join(format!("{sanitized}-{}", Ulid::new()));
            let engine = Arc::clone(&self.engine);
            let branch_for_git = branch_owned.clone();
            let created = tokio::task::spawn_blocking(move || {
                let _ = std::fs::create_dir_all(&wt_parent);
                engine.create_worktree(
                    &repo_dir,
                    &wt_target,
                    &branch_for_git,
                    base_owned.as_deref(),
                )
            })
            .await
            .map_err(|e| McpError::BackendError(e.to_string()))?
            .map_err(|e| McpError::BackendError(e.to_string()))?;

            Ok(WorktreeInfo {
                branch: created.branch.unwrap_or(branch_owned),
                path: created.path.display().to_string(),
                head_sha: created.head_oid,
                is_bare: false,
            })
        })
    }

    fn status_summary<'life0, 'life1, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
    ) -> Pin<Box<dyn Future<Output = Result<GitStatusSummary, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let engine = Arc::clone(&self.engine);
            let st_res = tokio::task::spawn_blocking(move || engine.fast_status(&repo_dir))
                .await
                .map_err(|e| McpError::BackendError(e.to_string()))?;

            match st_res {
                Ok(st) => {
                    // Populate real untracked files via `git status --porcelain=v1 -z` so newly
                    // created files are never silently hidden from the model.
                    let repo_dir2 = self.resolve_workspace_dir(ctx);
                    let untracked = tokio::task::spawn_blocking(move || {
                        std::process::Command::new("git")
                            .args(["status", "--porcelain=v1", "-z", "-uall"])
                            .current_dir(&repo_dir2)
                            .output()
                            .ok()
                            .filter(|o| o.status.success())
                            .map(|o| {
                                o.stdout
                                    .split(|&b| b == 0)
                                    .filter_map(|entry| std::str::from_utf8(entry).ok())
                                    .filter_map(|line| line.strip_prefix("?? ").map(str::to_string))
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default();
                    let clean = !st.is_dirty && untracked.is_empty();
                    Ok(GitStatusSummary {
                        branch: st.branch.unwrap_or_else(|| "HEAD".to_string()),
                        head_sha: st.head_commit.unwrap_or_default(),
                        staged_files: st.staged_paths,
                        modified_files: st.worktree_changed_paths,
                        untracked_files: untracked,
                        clean,
                    })
                }
                Err(error) => Err(McpError::BackendError(format!(
                    "git status failed: {error}"
                ))),
            }
        })
    }

    fn capture_turn_snapshot<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        label: &'life2 str,
    ) -> Pin<Box<dyn Future<Output = Result<GitTurnSnapshot, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let label_owned = label.to_string();
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let seq = self.turn_seq.fetch_add(1, Ordering::SeqCst) + 1;
            let sid = ctx.session_id.clone();
            let engine = Arc::clone(&self.engine);
            let sid_for_git = sid.clone();
            let snap_res = tokio::task::spawn_blocking(move || {
                engine.create_turn_shadow_snapshot(&repo_dir, &sid_for_git, seq)
            })
            .await
            .map_err(|e| McpError::BackendError(e.to_string()))?;

            match snap_res {
                Ok(receipt) => Ok(GitTurnSnapshot {
                    snapshot_id: receipt.reference_name,
                    session_id: sid,
                    tree_oid: receipt.tree_oid,
                    label: label_owned,
                    created_at_ms: now_epoch_ms(),
                }),
                Err(error) => Err(McpError::BackendError(format!(
                    "git turn snapshot failed: {error}"
                ))),
            }
        })
    }

    fn pr_checks_and_reviews<'life0, 'life1, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        pr_number: u64,
    ) -> Pin<Box<dyn Future<Output = Result<PrChecksAndReviews, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let num_s = pr_number.to_string();
            let raw = run_gh_command(
                &repo_dir,
                &[
                    "pr",
                    "view",
                    &num_s,
                    "--json",
                    "headRefOid,statusCheckRollup,reviewDecision,reviews",
                ],
            )
            .await?;
            let parsed: Value = serde_json::from_str(&raw)
                .map_err(|e| McpError::BackendError(format!("gh pr view parse error: {e}")))?;
            let head_sha = parsed
                .get("headRefOid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let checks = parsed
                .get("statusCheckRollup")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let checks_state = if checks.is_empty() {
                "none".to_string()
            } else if checks.iter().any(|c| {
                matches!(
                    c.get("conclusion").and_then(Value::as_str),
                    Some("FAILURE" | "TIMED_OUT" | "CANCELLED" | "ERROR")
                )
            }) {
                "failed".to_string()
            } else if checks.iter().any(|c| {
                matches!(
                    c.get("status").and_then(Value::as_str),
                    Some("IN_PROGRESS" | "QUEUED" | "PENDING")
                )
            }) {
                "pending".to_string()
            } else {
                "passed".to_string()
            };
            let review_decision = parsed
                .get("reviewDecision")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("REVIEW_REQUIRED")
                .to_ascii_lowercase();
            let unresolved_threads = parsed
                .get("reviews")
                .and_then(Value::as_array)
                .map(|r| {
                    r.iter()
                        .filter(|item| {
                            item.get("state").and_then(Value::as_str) == Some("CHANGES_REQUESTED")
                        })
                        .count() as u32
                })
                .unwrap_or(0);
            Ok(PrChecksAndReviews {
                pr_number,
                head_sha,
                checks_state,
                review_decision,
                unresolved_threads,
            })
        })
    }

    fn pr_reply_review<'life0, 'life1, 'life2, 'life3, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        pr_number: u64,
        comment_id: &'life2 str,
        body: &'life3 str,
    ) -> Pin<Box<dyn Future<Output = Result<PrReviewReplyReceipt, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        'life3: 'async_trait,
        Self: 'async_trait,
    {
        let comment_owned = comment_id.to_string();
        let body_owned = body.to_string();
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let num_s = pr_number.to_string();
            let formatted_body = if comment_owned.trim().is_empty() {
                body_owned
            } else {
                format!("(re: comment `{comment_owned}`)\n\n{body_owned}")
            };
            let out = run_gh_command(
                &repo_dir,
                &["pr", "comment", &num_s, "--body", &formatted_body],
            )
            .await?;
            let receipt = PrReviewReplyReceipt {
                pr_number,
                comment_id: comment_owned,
                reply_id: out.trim().to_string(),
                posted_at_ms: now_epoch_ms(),
            };
            self.replies.write().push(receipt.clone());
            Ok(receipt)
        })
    }

    fn pr_list<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        state: Option<&'life2 str>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let state_owned = state.unwrap_or("open").to_string();
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let raw = run_gh_command(
                &repo_dir,
                &[
                    "pr",
                    "list",
                    "--state",
                    &state_owned,
                    "--limit",
                    "25",
                    "--json",
                    "number,title,state,url,headRefName,baseRefName,isDraft,author",
                ],
            )
            .await?;
            let prs: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!([]));
            Ok(json!({ "ok": true, "pull_requests": prs }))
        })
    }

    fn pr_create<'life0, 'life1, 'life2, 'life3, 'life4, 'life5, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        title: &'life2 str,
        body: &'life3 str,
        base: Option<&'life4 str>,
        head: Option<&'life5 str>,
        draft: bool,
    ) -> Pin<Box<dyn Future<Output = Result<Value, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        'life3: 'async_trait,
        'life4: 'async_trait,
        'life5: 'async_trait,
        Self: 'async_trait,
    {
        let title_s = title.to_string();
        let body_s = body.to_string();
        let base_s = base.map(str::to_string);
        let head_s = head.map(str::to_string);
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let mut argv: Vec<String> = vec![
                "pr".into(),
                "create".into(),
                "--title".into(),
                title_s,
                "--body".into(),
                body_s,
            ];
            if let Some(b) = base_s {
                argv.push("--base".into());
                argv.push(b);
            }
            if let Some(h) = head_s {
                argv.push("--head".into());
                argv.push(h);
            }
            if draft {
                argv.push("--draft".into());
            }
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let url = run_gh_command(&repo_dir, &refs).await?;
            Ok(json!({ "ok": true, "url": url.trim() }))
        })
    }

    fn issue_list<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        state: Option<&'life2 str>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let state_s = state.unwrap_or("open").to_string();
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let raw = run_gh_command(
                &repo_dir,
                &[
                    "issue",
                    "list",
                    "--state",
                    &state_s,
                    "--limit",
                    "25",
                    "--json",
                    "number,title,state,url,labels,author",
                ],
            )
            .await?;
            let issues: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!([]));
            Ok(json!({ "ok": true, "issues": issues }))
        })
    }

    fn issue_create<'life0, 'life1, 'life2, 'life3, 'life4, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        title: &'life2 str,
        body: &'life3 str,
        labels: &'life4 [String],
    ) -> Pin<Box<dyn Future<Output = Result<Value, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        'life3: 'async_trait,
        'life4: 'async_trait,
        Self: 'async_trait,
    {
        let title_s = title.to_string();
        let body_s = body.to_string();
        let labels_s = labels.to_vec();
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let mut argv: Vec<String> = vec![
                "issue".into(),
                "create".into(),
                "--title".into(),
                title_s,
                "--body".into(),
                body_s,
            ];
            for lbl in labels_s {
                if !lbl.trim().is_empty() {
                    argv.push("--label".into());
                    argv.push(lbl);
                }
            }
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let url = run_gh_command(&repo_dir, &refs).await?;
            Ok(json!({ "ok": true, "url": url.trim() }))
        })
    }

    fn issue_comment<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        issue_number: u64,
        body: &'life2 str,
    ) -> Pin<Box<dyn Future<Output = Result<Value, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let body_s = body.to_string();
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let num_s = issue_number.to_string();
            let out = run_gh_command(&repo_dir, &["issue", "comment", &num_s, "--body", &body_s]).await?;
            Ok(json!({ "ok": true, "issue_number": issue_number, "url": out.trim() }))
        })
    }

    fn issue_set_state<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        ctx: &'life1 McpCallContext,
        issue_number: u64,
        state: &'life2 str,
    ) -> Pin<Box<dyn Future<Output = Result<Value, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let sub = if state.eq_ignore_ascii_case("closed") {
            "close"
        } else {
            "reopen"
        };
        Box::pin(async move {
            let repo_dir = self.resolve_workspace_dir(ctx);
            let num_s = issue_number.to_string();
            let out = run_gh_command(&repo_dir, &["issue", sub, &num_s]).await?;
            Ok(json!({ "ok": true, "issue_number": issue_number, "state": sub, "output": out.trim() }))
        })
    }
}

async fn run_gh_command(repo_dir: &Path, args: &[&str]) -> Result<String, McpError> {
    let dir = repo_dir.to_path_buf();
    let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let res = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::process::Command::new("gh")
            .args(&owned)
            .current_dir(&dir)
            .output(),
    )
    .await
    .map_err(|_| McpError::BackendError("gh CLI timed out after 15s".into()))?
    .map_err(|e| {
        McpError::BackendError(format!(
            "failed to run `gh` CLI (ensure GitHub CLI is installed and authenticated via `gh auth login`): {e}"
        ))
    })?;
    if !res.status.success() {
        let stderr = String::from_utf8_lossy(&res.stderr).trim().to_string();
        return Err(McpError::BackendError(format!(
            "gh {} failed (exit {:?}): {stderr}",
            owned.first().map(String::as_str).unwrap_or(""),
            res.status.code()
        )));
    }
    Ok(String::from_utf8_lossy(&res.stdout).into_owned())
}

/// Persists `EffectIntent` rows into SQLite WAL prior to atomic 2PC `FsEditCasEngine` commits.
pub(crate) struct SqliteEffectWalSink {
    pub(crate) storage: SqliteStorage,
}

impl EffectIntentWalSink for SqliteEffectWalSink {
    fn record_intent_before_commit<'life0, 'life1, 'async_trait>(
        &'life0 self,
        intent: &'life1 EffectIntent,
    ) -> Pin<Box<dyn Future<Output = Result<(), ToolError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let cloned = intent.clone();
        let storage = self.storage.clone();
        Box::pin(async move {
            storage
                .record_effect_intent(cloned)
                .await
                .map(|_| ())
                .map_err(|e| ToolError::Io(std::io::Error::other(e.to_string())))
        })
    }
}


/// Production `RagMcpBackend` adapter backed by `nexus-rag::RagEngine` (SQLite FTS5 + dense
/// vector store + Magpie/OpenAI/hash embeddings + lexical proximity reranker).
pub(crate) struct LiveRagMcpAdapter {
    engine: Arc<RagEngine>,
}

impl LiveRagMcpAdapter {
    fn build_default(offline_local_only: bool, rag_db_path: PathBuf) -> Self {
        // Durable on-disk vector store so the RAG index survives daemon restarts (T7).
        if let Some(parent) = rag_db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let store = VectorStore::open(&rag_db_path).expect("durable SQLite RAG vector store");
        let embedder: Arc<dyn EmbeddingProvider> = if offline_local_only {
            Arc::new(DeterministicHashEmbeddingProvider::default())
        } else if let Some(magpie) = OpenAiCompatibleEmbeddingProvider::from_magpie_env() {
            Arc::new(magpie)
        } else if let Some(openai) = OpenAiCompatibleEmbeddingProvider::from_openai_env() {
            Arc::new(openai)
        } else {
            Arc::new(DeterministicHashEmbeddingProvider::default())
        };
        let engine = RagEngine::new(store, embedder)
            .with_reranker(Arc::new(LexicalProximityReranker));
        Self {
            engine: Arc::new(engine),
        }
    }

    pub(crate) async fn index_path_or_dir(
        &self,
        raw_path: &str,
    ) -> Result<nexus_types::RagIndexStats, McpError> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Ok(self.engine.stats());
        }
        let path = PathBuf::from(trimmed);
        if path.is_file() {
            return self
                .engine
                .index_path(&path)
                .await
                .map_err(|e| McpError::BackendError(e.to_string()));
        }
        if path.is_dir() {
            let mut files = Vec::new();
            collect_rag_files(&path, &mut files, 200);
            for file in files {
                let _ = self.engine.index_path(&file).await;
            }
            return Ok(self.engine.stats());
        }
        Err(McpError::BackendError(format!(
            "RAG index path not found: {trimmed}"
        )))
    }

    pub(crate) async fn query_hits(
        &self,
        query: &str,
        top_k: usize,
    ) -> Result<(Vec<nexus_types::RagHitSummary>, String), McpError> {
        let hits = self
            .engine
            .query(query, top_k.clamp(1, 32))
            .await
            .map_err(|e| McpError::BackendError(e.to_string()))?;
        Ok((hits, self.engine.embedder().provider_name()))
    }

    pub(crate) fn current_stats(&self) -> nexus_types::RagIndexStats {
        self.engine.stats()
    }
}

fn collect_rag_files(dir: &Path, out: &mut Vec<PathBuf>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if out.len() >= limit {
            break;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if p.is_dir() {
            if matches!(
                name,
                ".git" | "target" | "node_modules" | "dist" | ".next" | ".turbo" | "build"
            ) {
                continue;
            }
            collect_rag_files(&p, out, limit);
        } else if p.is_file() {
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if matches!(
                ext.as_str(),
                "md" | "markdown" | "txt" | "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "toml" | "json" | "yaml" | "yml"
            ) {
                out.push(p);
            }
        }
    }
}

impl RagMcpBackend for LiveRagMcpAdapter {
    fn index<'life0, 'life1, 'async_trait>(
        &'life0 self,
        path: &'life1 str,
    ) -> Pin<Box<dyn Future<Output = Result<nexus_types::RagIndexStats, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let owned = path.to_string();
        Box::pin(async move { self.index_path_or_dir(&owned).await })
    }

    fn query<'life0, 'life1, 'async_trait>(
        &'life0 self,
        query: &'life1 str,
        limit: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<nexus_types::RagHitSummary>, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let owned = query.to_string();
        Box::pin(async move { self.query_hits(&owned, limit).await.map(|(hits, _)| hits) })
    }

    fn stats(&self) -> nexus_types::RagIndexStats {
        self.current_stats()
    }
}

/// SQLite-backed artifacts backend: persists `ArtifactRecord`s into `nexus-storage` so LLM-created
/// artifacts survive daemon reboots (T7), while keeping controlled preview tabs in-memory.
struct SqliteArtifactsBackend {
    storage: Option<SqliteStorage>,
    tabs: RwLock<BTreeMap<String, ControlledPreviewTab>>,
}

impl SqliteArtifactsBackend {
    fn new(storage: Option<SqliteStorage>) -> Self {
        Self {
            storage,
            tabs: RwLock::new(BTreeMap::new()),
        }
    }
}

impl ArtifactStore for SqliteArtifactsBackend {
    fn save(&self, record: &ArtifactRecord) -> Result<(), McpError> {
        match &self.storage {
            Some(s) => s
                .upsert_artifact_blocking(record)
                .map_err(|e| McpError::BackendError(e.to_string())),
            None => Ok(()),
        }
    }

    fn list(&self, session_id: &SessionId) -> Result<Vec<ArtifactRecord>, McpError> {
        match &self.storage {
            Some(s) => s
                .list_artifacts(Some(session_id))
                .map_err(|e| McpError::BackendError(e.to_string())),
            None => Ok(Vec::new()),
        }
    }
}

impl ArtifactsMcpBackend for SqliteArtifactsBackend {
    fn open_preview(&self, tab: ControlledPreviewTab) -> Result<ControlledPreviewTab, McpError> {
        self.tabs.write().insert(tab.tab_id.clone(), tab.clone());
        Ok(tab)
    }

    fn close_preview(&self, tab_id: &str) -> Result<bool, McpError> {
        Ok(self.tabs.write().remove(tab_id).is_some())
    }
}

/// Live registry of a background PTY task spawned via `pty_exec` with a non-zero `yield_time_ms`.
#[derive(Clone)]
pub(crate) struct BackgroundTaskRecord {
    pub task_id: String,
    pub session_id: Option<SessionId>,
    pub command: String,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub output_tail: String,
    pub started_at_ms: i64,
}

/// Active (invoked) `SKILL.md` binding for a session: instructions to inject plus `allowed-tools`
/// tool scoping. Empty `allowed_tools` means "no restriction".
#[derive(Clone)]
pub(crate) struct ActiveSkill {
    pub skill_id: String,
    pub name: String,
    pub instructions_markdown: String,
    pub allowed_tools: Vec<String>,
    pub arguments: Option<String>,
}

/// Own the child until it exits inline or is registered as a background task.
/// The spawn RPC may still be waiting for initial output when CancelTurn drops it.
struct PendingPty {
    socket: PathBuf,
    id: Option<String>,
}

impl PendingPty {
    fn new(socket: &Path, id: String) -> Self {
        Self { socket: socket.to_owned(), id: Some(id) }
    }

    fn disarm(&mut self) {
        self.id = None;
    }
}

impl Drop for PendingPty {
    fn drop(&mut self) {
        let Some(pty_id) = self.id.take() else { return };
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            let client = PtyShimClient::new(&self.socket);
            h.spawn(async move {
                let missing = format!("PTY session not found: {pty_id}");
                let kill = ShimRpcRequest::Kill { pty_id };
                // A separate Kill connection can race the shim's registration of Spawn.
                for delay in [0, 25, 100, 250] {
                    if delay > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    }
                    match tokio::time::timeout(std::time::Duration::from_secs(2), client.call(&kill)).await {
                        Ok(Ok(ShimRpcResponse::Ack)) => return,
                        Ok(Ok(ShimRpcResponse::Error { message })) if message == missing => continue,
                        _ => break,
                    }
                }
                tracing::warn!("could not confirm cleanup of cancelled PTY spawn");
            });
        }
    }
}

/// Unified ecosystem runtime owned by `NexusDaemon`.
#[derive(Clone)]
pub struct NexusEcosystemHub {
    pub(crate) vault: Arc<NexusVault>,
    pub(crate) policy: Option<Arc<PolicyEngine>>,
    pub(crate) storage: Option<SqliteStorage>,
    pub(crate) memory: Option<MemoryEngine>,
    pub(crate) pty_shim_socket: Option<PathBuf>,
    pub(crate) allow_env_secrets: Arc<AtomicBool>,
    pub(crate) path_locks: LexicographicalPathLockTable,
    pub(crate) mcp_router: Arc<InProcessMcpRouter>,
    pub(crate) computer_use: Arc<LiveRwiBackend>,
    pub(crate) rag: Arc<LiveRagMcpAdapter>,
    pub(crate) web: Arc<HttpWebBackend>,
    pub(crate) external_mcp: Arc<crate::external_mcp::ExternalMcpRegistry>,
    pub(crate) plugin_overrides: Arc<RwLock<BTreeMap<String, bool>>>,
    pub(crate) lazy_tools: Arc<Mutex<LazyToolAssembler>>,
    pub(crate) session_tools:
        Arc<Mutex<BTreeMap<SessionId, Arc<Mutex<LazyToolAssembler>>>>>,
    pub(crate) background_tasks: Arc<Mutex<BTreeMap<String, BackgroundTaskRecord>>>,
    pub(crate) session_ptys: Arc<Mutex<BTreeMap<(SessionId, u64), String>>>,
    pub(crate) next_session_pty_id: Arc<AtomicU64>,
    pub(crate) session_pty_sequence_path: PathBuf,
    pub(crate) session_pty_sequence_lock: Arc<Mutex<()>>,
    pub(crate) session_skills: Arc<Mutex<BTreeMap<SessionId, ActiveSkill>>>,
    pub(crate) metrics: Arc<Mutex<BenchmarkMetrics>>,
    /// Persistent V2 kernel runtime state (resilience router, schedulers, pending questions,
    /// session approval grants) shared across every turn and RPC.
    pub(crate) kernel: Arc<crate::kernel::KernelRuntime>,
}

impl NexusEcosystemHub {
    /// Convenience constructor for standalone tests without full daemon runtime.
    pub fn new(vault: Arc<NexusVault>) -> Self {
        Self::build_internal(vault, None, None, None, None)
    }

    /// Full M2 runtime constructor wired by `NexusDaemon::boot`.
    pub fn new_with_runtime(
        vault: Arc<NexusVault>,
        policy: Arc<PolicyEngine>,
        storage: SqliteStorage,
        memory: MemoryEngine,
        pty_shim_socket: Option<PathBuf>,
    ) -> Self {
        Self::build_internal(
            vault,
            Some(policy),
            Some(storage),
            Some(memory),
            pty_shim_socket,
        )
    }

    fn build_internal(
        vault: Arc<NexusVault>,
        policy: Option<Arc<PolicyEngine>>,
        storage: Option<SqliteStorage>,
        memory: Option<MemoryEngine>,
        pty_shim_socket: Option<PathBuf>,
    ) -> Self {
        let metrics = Arc::new(Mutex::new(BenchmarkMetrics::default()));
        let mut rwi_cfg = RwiDiscoveryConfig::default();

        if let Ok(view) = vault.redacted_config_view() {
            if let Some(bin) = view
                .pointer("/computer_use/rwi_binary_path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                rwi_cfg.binary_path = PathBuf::from(bin);
            }
            if let Some(prof) = view
                .pointer("/computer_use/rwi_profile_path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                rwi_cfg.profile_path = PathBuf::from(prof);
            }
            if let Some(lock) = view
                .pointer("/security/computer_use_self_tamper_lock")
                .and_then(Value::as_bool)
            {
                rwi_cfg.self_tamper_lock = lock;
            }
            if let Some(hud) = view
                .pointer("/computer_use/live_hud_default")
                .and_then(Value::as_bool)
            {
                rwi_cfg.live_hud_default = hud;
            }
        }

        let offline_lock = vault
            .redacted_config_view()
            .ok()
            .and_then(|v| v.pointer("/security/offline_local_only").and_then(Value::as_bool))
            .unwrap_or(false);
        let data_dir = vault
            .vault_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let user_home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp"));
        let live_rwi = Arc::new(LiveRwiBackend::new(rwi_cfg, metrics.clone()));
        let live_rag = Arc::new(LiveRagMcpAdapter::build_default(
            offline_lock,
            data_dir.join("rag.sqlite"),
        ));
        let live_web = Arc::new(HttpWebBackend::new());
        live_web.set_offline_local_only(offline_lock);
        let mut backends = BuiltinBackends::default()
            .with_secret_vault(Arc::new(VaultSecretSinkAdapter {
                vault: vault.clone(),
            }))
            .with_config_vault_backing(Arc::new(VaultConfigBackingAdapter {
                vault: vault.clone(),
            }))
            .with_git_pr(Arc::new(LiveGitPrMcpAdapter::new()))
            .with_computer_use(live_rwi.clone())
            .with_rag(live_rag.clone())
            .with_web(live_web.clone())
            .with_artifacts(Arc::new(SqliteArtifactsBackend::new(storage.clone())));

        if let Some(ref mem_engine) = memory {
            backends = backends.with_memory(Arc::new(LiveMemoryMcpAdapter::new(mem_engine.clone())));
        }

        let mcp_router = Arc::new(InProcessMcpRouter::with_backends(backends));
        let mut assembler = LazyToolAssembler::new_v4_slim();
        // These three default BuiltinBackends are deterministic in-memory reference
        // implementations, not production session/marketplace/UI adapters. Do not publish their
        // schemas to an LLM and thereby invite a fake successful side effect. They remain
        // reachable by explicit control-plane callers, where the backend response is visible.
        let mut exposed_tools = mcp_router
            .all_tools()
            .into_iter()
            .filter(|tool| {
                !matches!(
                    tool.server_id.as_str(),
                    "nexus-session" | "nexus-marketplace" | "nexus-ui-auto"
                ) && !matches!(
                    tool.tool_name.as_str(),
                    "config_resolve_l1_approval" | "memory_verify"
                )
            })
            .collect::<Vec<_>>();
        // Defer secondary daemon orchestration tools to Tier-2 (`tool_search`) to keep cold
        // turn-1 tool windows lean while keeping every tool discoverable and directly callable.
        exposed_tools.extend(deferred_core_daemon_tool_descriptors());
        assembler.register_tools(exposed_tools);
        assembler.rebuild_tier1_directory_from_catalog();
        let plugin_overrides = Arc::new(RwLock::new(load_plugin_overrides(&vault)));
        let external_mcp = Arc::new(
            crate::external_mcp::ExternalMcpRegistry::new(data_dir.clone(), user_home)
                .with_vault(vault.clone()),
        );
        external_mcp.set_offline_local_only(offline_lock);

        Self {
            vault,
            policy,
            storage,
            memory,
            pty_shim_socket,
            allow_env_secrets: Arc::new(AtomicBool::new(true)),
            path_locks: LexicographicalPathLockTable::new(),
            mcp_router,
            computer_use: live_rwi,
            rag: live_rag,
            web: live_web,
            external_mcp,
            plugin_overrides,
            lazy_tools: Arc::new(Mutex::new(assembler)),
            session_tools: Arc::new(Mutex::new(BTreeMap::new())),
            background_tasks: Arc::new(Mutex::new(BTreeMap::new())),
            session_ptys: Arc::new(Mutex::new(BTreeMap::new())),
            next_session_pty_id: Arc::new(AtomicU64::new(1)),
            session_pty_sequence_path: data_dir.join("session-pty-sequence"),
            session_pty_sequence_lock: Arc::new(Mutex::new(())),
            session_skills: Arc::new(Mutex::new(BTreeMap::new())),
            metrics,
            kernel: Arc::new(crate::kernel::KernelRuntime::new()),
        }
    }

    pub fn mcp_router(&self) -> &Arc<InProcessMcpRouter> {
        &self.mcp_router
    }

    pub fn computer_use(&self) -> &Arc<LiveRwiBackend> {
        &self.computer_use
    }

    pub fn lazy_tools(&self) -> &Arc<Mutex<LazyToolAssembler>> {
        &self.lazy_tools
    }

    /// Persists the plugin enable/disable override map to the daemon data dir (survives reboot).
    fn persist_plugin_overrides(&self) {
        let Some(path) = plugin_overrides_file(&self.vault) else {
            return;
        };
        let overrides = self.plugin_overrides.read();
        if let Ok(s) = serde_json::to_string_pretty(&*overrides) {
            let _ = atomic_write(&path, s.as_bytes());
        }
    }

    /// Returns the active skill bound to a session, if any.
    pub(crate) fn active_skill_for_session(&self, session_id: &SessionId) -> Option<ActiveSkill> {
        self.session_skills.lock().get(session_id).cloned()
    }

    /// Returns (or lazily creates) the per-session `LazyToolAssembler` clone. Each session gets its
    /// own independent active-tool window so one session's `tool_search` mounts never leak into
    /// another session; the master `self.lazy_tools` remains the immutable dense search catalog.
    pub(crate) fn get_or_create_session_assembler(
        &self,
        session_id: &SessionId,
    ) -> Arc<Mutex<LazyToolAssembler>> {
        let mut map = self.session_tools.lock();
        map.entry(session_id.clone())
            .or_insert_with(|| Arc::new(Mutex::new(self.lazy_tools.lock().clone())))
            .clone()
    }

    /// Registers external MCP tools into the master catalog and every per-session assembler.
    fn register_external_tools(&self, tools: &[McpToolDescriptor]) {
        self.lazy_tools.lock().register_tools(tools.iter().cloned());
        for assembler in self.session_tools.lock().values() {
            assembler.lock().register_tools(tools.iter().cloned());
        }
    }

    pub(crate) fn allocate_session_pty_id(&self) -> Result<u64, String> {
        let _guard = self.session_pty_sequence_lock.lock();
        let persisted_next = std::fs::read_to_string(&self.session_pty_sequence_path).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(1);
        let current = self.next_session_pty_id.load(Ordering::Relaxed);
        let id = current.max(persisted_next);
        self.next_session_pty_id.store(id.saturating_add(1), Ordering::Relaxed);
        atomic_write(&self.session_pty_sequence_path, id.saturating_add(1).to_string().as_bytes()).map_err(|e| e.to_string())?;
        Ok(id)
    }

    async fn add_external_resource_reader(&self, server_id: &str, mut tools: Vec<McpToolDescriptor>) -> Vec<McpToolDescriptor> {
        // A successful resources/list round-trip is the protocol-level capability probe.
        if !tools.iter().any(|t| t.tool_name == "resources_read")
            && self.external_mcp.list_resources(server_id).await.is_ok_and(|resources| !resources.is_empty())
        {
            tools.push(McpToolDescriptor::new(server_id, "resources_read", "Read a resource exposed by this MCP server", json!({
                "type":"object", "properties":{"uri":{"type":"string"}}, "required":["uri"]
            }), true));
        }
        tools
    }

    /// Removes an external MCP server's tools from the master catalog and every per-session assembler.
    fn remove_external_tools(&self, server_id: &str) {
        self.lazy_tools.lock().remove_server_tools(server_id);
        for assembler in self.session_tools.lock().values() {
            assembler.lock().remove_server_tools(server_id);
        }
    }

    /// Spawns a background task that connects all persisted, enabled external MCP servers so their
    /// tools (e.g. `magpie`, `ui-quality-os`, `codegraph`) become live in `lazy_tools` and every
    /// per-session assembler immediately after `nexusd` boots. Individual server failures log a
    /// warning and never block daemon startup or other servers.
    pub fn spawn_external_mcp_autostart(&self) -> tokio::task::JoinHandle<()> {
        let hub = self.clone();
        tokio::spawn(async move {
            let server_ids: Vec<String> = hub
                .external_mcp
                .server_ids()
                .into_iter()
                .filter(|id| {
                    hub.external_mcp
                        .config(id)
                        .is_some_and(|cfg| cfg.enabled)
                })
                .collect();
            if server_ids.is_empty() {
                return;
            }
            let mut join_set = tokio::task::JoinSet::new();
            for server_id in server_ids {
                let hub_clone = hub.clone();
                join_set.spawn(async move {
                    let res = tokio::time::timeout(
                        Duration::from_secs(30),
                        hub_clone.external_mcp.restart(&server_id),
                    )
                    .await;
                    match res {
                        Ok(Ok(tools)) => {
                            let tools = hub_clone
                                .add_external_resource_reader(&server_id, tools)
                                .await;
                            if hub_clone.external_mcp.has(&server_id) {
                                let count = tools.len();
                                hub_clone.register_external_tools(&tools);
                                tracing::info!(
                                    server_id = %server_id,
                                    tool_count = count,
                                    "external MCP server auto-started on boot"
                                );
                            }
                        }
                        Ok(Err(err)) => {
                            tracing::warn!(
                                server_id = %server_id,
                                error = %err,
                                "external MCP server auto-start failed; leaving configured"
                            );
                        }
                        Err(_) => {
                            tracing::warn!(
                                server_id = %server_id,
                                "external MCP server auto-start timed out after 30s; leaving configured"
                            );
                        }
                    }
                });
            }
            while join_set.join_next().await.is_some() {}
        })
    }

    /// Registers a background PTY task (spawned with a non-zero `yield_time_ms`) so it can be listed,
    /// polled, written to, and killed via the background-task RPCs.
    pub(crate) fn register_background_task(
        &self,
        task_id: String,
        session_id: Option<SessionId>,
        command: String,
        output_tail: String,
    ) {
        self.background_tasks.lock().insert(
            task_id.clone(),
            BackgroundTaskRecord {
                task_id,
                session_id,
                command,
                running: true,
                exit_code: None,
                output_tail,
                started_at_ms: now_epoch_ms(),
            },
        );
    }

    /// Lists background PTY tasks, optionally filtered by session id.
    pub(crate) fn list_background_tasks(&self, session_id: Option<&SessionId>) -> Vec<BackgroundTaskSummary> {
        let map = self.background_tasks.lock();
        let mut out: Vec<BackgroundTaskSummary> = map
            .values()
            .filter(|r| match session_id {
                Some(sid) => r.session_id.as_ref() == Some(sid),
                None => true,
            })
            .map(|r| BackgroundTaskSummary {
                task_id: r.task_id.clone(),
                session_id: r.session_id.clone(),
                command: r.command.clone(),
                running: r.running,
                exit_code: r.exit_code,
                output_tail: r.output_tail.clone(),
                started_at_ms: r.started_at_ms,
            })
            .collect();
        out.sort_by_key(|a| a.started_at_ms);
        out
    }

    /// Polls a background PTY task for its latest output tail and exit status, refreshing the registry.
    pub(crate) async fn poll_background_task(
        &self,
        task_id: &str,
    ) -> Result<BackgroundTaskSummary, String> {
        let Some(pty_sock) = self.pty_shim_socket.clone() else {
            return Err("pty-shim socket unavailable".to_string());
        };
        let client = PtyShimClient::new(&pty_sock);
        match client
            .call(&ShimRpcRequest::Poll {
                pty_id: task_id.to_string(),
            })
            .await
        {
            Ok(ShimRpcResponse::Status { snapshot }) => {
                let tail = String::from_utf8_lossy(&snapshot.output).into_owned();
                let running = !snapshot.exited;
                let exit_code = snapshot.exit_code.map(|c| c as i32);
                let mut map = self.background_tasks.lock();
                if let Some(rec) = map.get_mut(task_id) {
                    rec.running = running;
                    rec.exit_code = exit_code;
                    rec.output_tail = tail.clone();
                }
                Ok(BackgroundTaskSummary {
                    task_id: task_id.to_string(),
                    session_id: map
                        .get(task_id)
                        .and_then(|r| r.session_id.clone()),
                    command: map
                        .get(task_id)
                        .map(|r| r.command.clone())
                        .unwrap_or_default(),
                    running,
                    exit_code,
                    output_tail: tail,
                    started_at_ms: map
                        .get(task_id)
                        .map(|r| r.started_at_ms)
                        .unwrap_or_else(now_epoch_ms),
                })
            }
            Ok(ShimRpcResponse::Error { message }) => Err(message),
            Ok(other) => Err(format!("unexpected shim reply: {other:?}")),
            Err(err) => Err(err.to_string()),
        }
    }

    /// Writes stdin bytes to a background PTY task.
    pub(crate) async fn write_background_task(
        &self,
        task_id: &str,
        input: &str,
    ) -> Result<(), String> {
        let Some(pty_sock) = self.pty_shim_socket.clone() else {
            return Err("pty-shim socket unavailable".to_string());
        };
        let client = PtyShimClient::new(&pty_sock);
        match client
            .call(&ShimRpcRequest::WriteStdin {
                pty_id: task_id.to_string(),
                data: input.as_bytes().to_vec(),
            })
            .await
        {
            Ok(ShimRpcResponse::Ack) => Ok(()),
            Ok(ShimRpcResponse::Error { message }) => Err(message),
            Ok(other) => Err(format!("unexpected shim reply: {other:?}")),
            Err(err) => Err(err.to_string()),
        }
    }

    /// Kills a background PTY task and marks it no-longer-running.
    pub(crate) async fn kill_background_task(&self, task_id: &str) -> Result<(), String> {
        let Some(pty_sock) = self.pty_shim_socket.clone() else {
            return Err("pty-shim socket unavailable".to_string());
        };
        let client = PtyShimClient::new(&pty_sock);
        let result = match client
            .call(&ShimRpcRequest::Kill {
                pty_id: task_id.to_string(),
            })
            .await
        {
            Ok(ShimRpcResponse::Ack) => Ok(()),
            Ok(ShimRpcResponse::Error { message }) => Err(message),
            Ok(other) => Err(format!("unexpected shim reply: {other:?}")),
            Err(err) => Err(err.to_string()),
        };
        if result.is_ok()
            && let Some(rec) = self.background_tasks.lock().get_mut(task_id)
        {
            rec.running = false;
            rec.exit_code = Some(-1);
        }
        result
    }

    pub fn metrics(&self) -> &Arc<Mutex<BenchmarkMetrics>> {
        &self.metrics
    }

    pub fn pty_shim_socket(&self) -> Option<&Path> {
        self.pty_shim_socket.as_deref()
    }

    pub fn memory(&self) -> Option<&MemoryEngine> {
        self.memory.as_ref()
    }

    /// Controls whether `LayeredSecretResolver` falls back to host process environment variables
    /// (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, etc.) when a credential is not sealed in `NexusVault`.
    pub fn set_env_secret_fallback(&self, enabled: bool) {
        self.allow_env_secrets.store(enabled, Ordering::SeqCst);
    }

    /// Intercepts ecosystem and Native Computer Use (RWI) RPCs directly in `nexusd`.
    /// Returns `None` for session/config RPCs handled by `SessionManager`.
    pub async fn try_handle_request(
        &self,
        caller_origin: CallerOrigin,
        e2e_token: Option<&str>,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        match req {
            ClientRequest::ListMcpServers => {
                let rwi_status = self.computer_use.status().await.ok();
                let mut servers = Vec::new();
                for server_id in self.mcp_router.server_ids() {
                    let Some(srv) = self.mcp_router.server(server_id) else {
                        continue;
                    };
                    let is_rwi = server_id == SERVER_ID_COMPUTER_USE;
                    let (transport, lazy_tier, status, tool_count) = if is_rwi {
                        let st = match &rwi_status {
                            Some(s) if s.rwi_binary_found && s.rwi_agent_running => {
                                "healthy-rwi-live"
                            }
                            Some(s) if s.rwi_binary_found => "ready-rwi-catalog",
                            _ => "rwi-not-installed",
                        };
                        let count = rwi_status
                            .as_ref()
                            .map(|s| s.tool_count)
                            .filter(|&n| n > 0)
                            .unwrap_or_else(|| srv.tools().len());
                        (
                            "managed-rwi-sidecar".to_string(),
                            "tier1-default-primary".to_string(),
                            st.to_string(),
                            count,
                        )
                    } else if server_id == "nexus-ui-auto" {
                        (
                            "in-process-zero-copy".to_string(),
                            "locked-e2e-gate".to_string(),
                            if e2e_token.is_some() {
                                "unlocked-e2e".to_string()
                            } else {
                                "standby-locked".to_string()
                            },
                            srv.tools().len(),
                        )
                    } else if matches!(
                        server_id,
                        "nexus-config" | "nexus-memory" | "nexus-session"
                    ) {
                        (
                            "in-process-zero-copy".to_string(),
                            "core-resident".to_string(),
                            "healthy".to_string(),
                            srv.tools().len(),
                        )
                    } else {
                        (
                            "in-process-zero-copy".to_string(),
                            "catalog-append-only".to_string(),
                            "healthy".to_string(),
                            srv.tools().len(),
                        )
                    };
                    servers.push(McpServerStatusSummary {
                        name: server_id.to_string(),
                        transport,
                        lazy_tier,
                        status,
                        tool_count,
                        summary: srv.domain_summary().to_string(),
                    });
                }
                for server_id in self.external_mcp.server_ids() {
                    if let Some(summary) = self.external_mcp.status_summary(&server_id) {
                        servers.push(summary);
                    }
                }
                Some(ServerResponse::McpServerList { servers })
            }
            ClientRequest::UpsertExternalMcpServer { config, .. } => {
                let offline_lock = self
                    .vault
                    .redacted_config_view()
                    .ok()
                    .and_then(|v| v.pointer("/security/offline_local_only").and_then(Value::as_bool))
                    .unwrap_or(false);
                self.external_mcp.set_offline_local_only(offline_lock);
                match self.external_mcp.upsert(config.clone()).await {
                    Ok(tools) => {
                        let tools = self.add_external_resource_reader(&config.server_id, tools).await;
                        let tool_count = tools.len();
                        self.remove_external_tools(&config.server_id);
                        self.register_external_tools(&tools);
                        Some(ServerResponse::ExternalMcpServerSaved {
                            config: config.clone(),
                            tool_count,
                            status: "running".to_string(),
                        })
                    }
                    Err(e) => Some(ServerResponse::Error {
                        code: "ERR_EXTERNAL_MCP".to_string(),
                        message: e,
                    }),
                }
            }
            ClientRequest::RemoveExternalMcpServer {
                command_id,
                server_id,
            } => {
                let removed = self.external_mcp.remove(server_id).await;
                if removed {
                    self.remove_external_tools(server_id);
                    Some(ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: 1,
                    })
                } else {
                    Some(ServerResponse::Error {
                        code: "ERR_EXTERNAL_MCP_NOT_FOUND".to_string(),
                        message: format!("external MCP server '{server_id}' not found"),
                    })
                }
            }
            ClientRequest::RestartExternalMcpServer {
                command_id: _,
                server_id,
            } => {
                let offline_lock = self
                    .vault
                    .redacted_config_view()
                    .ok()
                    .and_then(|v| v.pointer("/security/offline_local_only").and_then(Value::as_bool))
                    .unwrap_or(false);
                self.external_mcp.set_offline_local_only(offline_lock);
                match self.external_mcp.restart(server_id).await {
                    Ok(tools) => {
                        let Some(config) = self.external_mcp.config(server_id) else {
                            return Some(ServerResponse::Error {
                                code: "ERR_EXTERNAL_MCP".to_string(),
                                message: format!(
                                    "external MCP server '{server_id}' config lost after restart"
                                ),
                            });
                        };
                        let tools = self.add_external_resource_reader(server_id, tools).await;
                        let tool_count = tools.len();
                        self.remove_external_tools(server_id);
                        self.register_external_tools(&tools);
                        Some(ServerResponse::ExternalMcpServerSaved {
                            config,
                            tool_count,
                            status: "running".to_string(),
                        })
                    }
                    Err(e) => Some(ServerResponse::Error {
                        code: "ERR_EXTERNAL_MCP".to_string(),
                        message: e,
                    }),
                }
            }
            ClientRequest::McpListResources { server_id } => {
                let ids: Vec<String> = match server_id {
                    Some(id) => vec![id.clone()],
                    None => self.external_mcp.server_ids(),
                };
                let mut resources = Vec::new();
                for id in ids {
                    if let Ok(mut rs) = self.external_mcp.list_resources(&id).await {
                        resources.append(&mut rs);
                    }
                }
                Some(ServerResponse::McpResourceList { resources })
            }
            ClientRequest::McpReadResource { server_id, uri } => {
                match self.external_mcp.read_resource(server_id, uri).await {
                    Ok((mime_type, text)) => Some(ServerResponse::McpResourceContent {
                        server_id: server_id.clone(),
                        uri: uri.clone(),
                        mime_type,
                        text,
                    }),
                    Err(e) => Some(ServerResponse::Error {
                        code: "ERR_EXTERNAL_MCP".to_string(),
                        message: e,
                    }),
                }
            }
            ClientRequest::McpListPrompts { server_id } => {
                let ids: Vec<String> = match server_id {
                    Some(id) => vec![id.clone()],
                    None => self.external_mcp.server_ids(),
                };
                let mut prompts = Vec::new();
                for id in ids {
                    if let Ok(mut ps) = self.external_mcp.list_prompts(&id).await {
                        prompts.append(&mut ps);
                    }
                }
                Some(ServerResponse::McpPromptList { prompts })
            }
            ClientRequest::McpGetPrompt {
                server_id,
                name,
                arguments,
            } => match self.external_mcp.get_prompt(server_id, name, arguments).await {
                Ok(messages) => Some(ServerResponse::McpPromptContent {
                    server_id: server_id.clone(),
                    name: name.clone(),
                    messages,
                }),
                Err(e) => Some(ServerResponse::Error {
                    code: "ERR_EXTERNAL_MCP".to_string(),
                    message: e,
                }),
            },
            ClientRequest::ListPlugins { query } => {
                let ctx = McpCallContext::new(SessionId::new(), caller_origin);
                let search_q = query.as_deref().unwrap_or("");
                let raw = self
                    .mcp_router
                    .call_tool(
                        &ctx,
                        "nexus-marketplace",
                        "marketplace_search",
                        json!({ "query": search_q }),
                    )
                    .await;
                let mut plugins = vec![
                    PluginStatusSummary {
                        id: "rwi/real-world-interaction".into(),
                        format: "Native Computer Use Sidecar (MCP 2025-03-26)".into(),
                        installed: self
                            .computer_use
                            .status()
                            .await
                            .is_ok_and(|s| s.rwi_binary_found),
                        hooks_count: 1,
                        description: "Default preferred RWI Native Computer Use substrate (macOS AX/CGEvent + Live HUD + Windows peer)".into(),
                    },
                    PluginStatusSummary {
                        id: "claude-plugin/rust-analyzer-lsp".into(),
                        format: ".claude-plugin + SKILL.md".into(),
                        installed: true,
                        hooks_count: 2,
                        description: "Rust 2024 workspace diagnostics and post-edit 150ms LSP verification".into(),
                    },
                    PluginStatusSummary {
                        id: "claude-plugin/git-worktree-pr".into(),
                        format: ".claude-plugin".into(),
                        installed: true,
                        hooks_count: 3,
                        description: "Isolated APFS clonefile worktree lifecycle and PR review checklist hooks".into(),
                    },
                ];
                if let Ok(val) = raw
                    && let Some(items) = val.get("items").and_then(Value::as_array)
                {
                    for item in items {
                        let id = item
                            .get("package_id")
                            .or_else(|| item.get("id"))
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string();
                        if plugins.iter().any(|p| p.id == id) {
                            continue;
                        }
                        plugins.push(PluginStatusSummary {
                            id,
                            format: item
                                .get("kind")
                                .and_then(Value::as_str)
                                .unwrap_or("marketplace")
                                .to_string(),
                            installed: item
                                .get("installed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            hooks_count: 0,
                            description: item
                                .get("summary")
                                .or_else(|| item.get("description"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        });
                    }
                }
                if let Ok(home_str) = std::env::var("HOME") {
                    let ws_root = safe_default_workspace_root();
                    if let Ok(local_entries) =
                        discover_local_ecosystem(Path::new(&home_str), &ws_root)
                    {
                        for entry in local_entries {
                            if plugins.iter().any(|p| p.id == entry.id) {
                                continue;
                            }
                            plugins.push(entry.to_status_summary());
                        }
                    }
                }
                {
                    let overrides = self.plugin_overrides.read();
                    for plugin in &mut plugins {
                        if let Some(&enabled) = overrides.get(&plugin.id) {
                            plugin.installed = enabled;
                        }
                    }
                }
                if let Some(q) = query.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let ql = q.to_ascii_lowercase();
                    plugins.retain(|p| {
                        p.id.to_ascii_lowercase().contains(&ql)
                            || p.format.to_ascii_lowercase().contains(&ql)
                            || p.description.to_ascii_lowercase().contains(&ql)
                    });
                }
                Some(ServerResponse::PluginCatalog { plugins })
            }
            ClientRequest::ListSkills => {
                let skills = discover_skills(self.storage.as_ref());
                Some(ServerResponse::SkillCatalog { skills })
            }
            ClientRequest::InvokeSkill {
                command_id,
                session_id,
                skill_id,
                arguments,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(ServerResponse::Error {
                        code: nexus_policy::ERR_AGENT_PRIVILEGE_DENIED.to_string(),
                        message: "invoke_skill requires a verified human surface".to_string(),
                    });
                }
                let _ = command_id;
                let skills = discover_skills(self.storage.as_ref());
                let Some(skill) = skills
                    .into_iter()
                    .find(|s| s.id == *skill_id || s.name == *skill_id)
                else {
                    return Some(ServerResponse::Error {
                        code: "ERR_SKILL_NOT_FOUND".to_string(),
                        message: format!("skill '{skill_id}' not found in any registered workspace"),
                    });
                };
                let instructions_markdown = std::fs::read_to_string(&skill.source_path)
                    .ok()
                    .map(|c| parse_skill_markdown(&c).body)
                    .unwrap_or_default();
                let allowed_tools = skill.allowed_tools.clone();
                self.session_skills.lock().insert(
                    session_id.clone(),
                    ActiveSkill {
                        skill_id: skill.id.clone(),
                        name: skill.name.clone(),
                        instructions_markdown,
                        allowed_tools: allowed_tools.clone(),
                        arguments: arguments.clone(),
                    },
                );
                Some(ServerResponse::SkillInvoked {
                    skill_id: skill.id.clone(),
                    name: skill.name.clone(),
                    allowed_tools,
                })
            }
            ClientRequest::ComputerUseStatus => match self.computer_use.status().await {
                Ok(status) => Some(ServerResponse::ComputerUseStatusReport { status }),
                Err(err) => Some(mcp_error_to_response(err)),
            },
            ClientRequest::ComputerUseTargets { device_id } => {
                match self.computer_use.targets(device_id.as_deref()).await {
                    Ok(targets) => Some(ServerResponse::ComputerUseTargetsReport {
                        substrate: SUBSTRATE_RWI.to_string(),
                        targets,
                    }),
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::ComputerUseRoute { prompt } => {
                let decision = ComputerUseIntentRouter::classify(prompt);
                Some(ServerResponse::ComputerUseRouteReport { decision })
            }
            ClientRequest::ComputerUseCall {
                session_id,
                tool_name,
                arguments,
                ..
            } => {
                let sid = session_id.clone().unwrap_or_default();
                let mut ctx = McpCallContext::new(sid, caller_origin);
                if let Some(tok) = e2e_token {
                    ctx = ctx.with_e2e_session_token(tok);
                }
                match self
                    .computer_use
                    .call_rwi_tool(&ctx, tool_name, arguments.clone())
                    .await
                {
                    Ok((risk_level, output)) => Some(ServerResponse::ComputerUseCallResult {
                        tool_name: normalize_rwi_tool_name(tool_name),
                        risk_level,
                        output,
                    }),
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::ComputerUseEmergencyStop { reason, .. } => {
                match self.computer_use.emergency_stop(reason).await {
                    Ok((released_leases, canceled_ops, note)) => {
                        Some(ServerResponse::ComputerUseStopped {
                            released_leases,
                            canceled_ops,
                            note,
                        })
                    }
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::RagIndexPaths { paths, .. } => {
                let mut latest = self.rag.current_stats();
                for path in paths {
                    match self.rag.index_path_or_dir(path).await {
                        Ok(stats) => latest = stats,
                        Err(err) => return Some(mcp_error_to_response(err)),
                    }
                }
                Some(ServerResponse::RagIndexReport { stats: latest })
            }
            ClientRequest::RagQuery { query, top_k, .. } => {
                let k = if *top_k == 0 {
                    self.vault
                        .redacted_config_view()
                        .ok()
                        .and_then(|v| v.pointer("/rag/top_k").and_then(Value::as_u64))
                        .unwrap_or(8) as usize
                } else {
                    *top_k
                };
                match self.rag.query_hits(query, k).await {
                    Ok((hits, provider)) => Some(ServerResponse::RagQueryResults { hits, provider }),
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::RagStatus => Some(ServerResponse::RagIndexReport {
                stats: self.rag.current_stats(),
            }),
            ClientRequest::WebSearch { query, limit } => {
                let offline_lock = self
                    .vault
                    .redacted_config_view()
                    .ok()
                    .and_then(|v| v.pointer("/security/offline_local_only").and_then(Value::as_bool))
                    .unwrap_or(false);
                self.web.set_offline_local_only(offline_lock);
                let provider = self
                    .vault
                    .redacted_config_view()
                    .ok()
                    .and_then(|v| {
                        v.pointer("/web/search_provider")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "auto".to_string());
                match self.web.search(query, (*limit).clamp(1, 20), &provider).await {
                    Ok(results) => Some(ServerResponse::WebSearchResults { results, provider }),
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::WebFetch { url, max_bytes } => {
                let offline_lock = self
                    .vault
                    .redacted_config_view()
                    .ok()
                    .and_then(|v| v.pointer("/security/offline_local_only").and_then(Value::as_bool))
                    .unwrap_or(false);
                self.web.set_offline_local_only(offline_lock);
                let cap = max_bytes.unwrap_or(DEFAULT_FETCH_MAX_BYTES);
                match self.web.fetch(url, cap).await {
                    Ok(raw) => {
                        let truncated = raw.len() >= cap;
                        let markdown = if raw.contains("<html") || raw.contains("<body") || raw.contains("<p") {
                            html_to_markdown(&raw)
                        } else {
                            raw
                        };
                        let title = markdown
                            .lines()
                            .find_map(|l| l.trim().strip_prefix("# ").map(str::trim))
                            .filter(|s| !s.is_empty())
                            .unwrap_or(url.as_str())
                            .to_string();
                        Some(ServerResponse::WebFetchResult {
                            url: url.clone(),
                            title,
                            markdown,
                            truncated,
                        })
                    }
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::TogglePlugin {
                command_id,
                plugin_id,
                enabled,
            } => {
                if !crate::kernel::is_human_origin(caller_origin) {
                    return Some(ServerResponse::Error {
                        code: nexus_policy::ERR_AGENT_PRIVILEGE_DENIED.to_string(),
                        message: "toggle_plugin requires a verified human surface".to_string(),
                    });
                }
                let trimmed = plugin_id.trim();
                if trimmed.is_empty() {
                    return Some(ServerResponse::Error {
                        code: "ERR_INVALID_PLUGIN".to_string(),
                        message: "plugin_id must not be empty".to_string(),
                    });
                }
                self.plugin_overrides
                    .write()
                    .insert(trimmed.to_string(), *enabled);
                self.persist_plugin_overrides();
                Some(ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: 1,
                })
            }
            ClientRequest::ListBackgroundTasks { session_id } => {
                Some(ServerResponse::BackgroundTaskList {
                    tasks: self.list_background_tasks(session_id.as_ref()),
                })
            }
            ClientRequest::ReadBackgroundTask { task_id, .. } => {
                match self.poll_background_task(task_id).await {
                    Ok(task) => Some(ServerResponse::BackgroundTaskOutput { task }),
                    Err(message) => Some(ServerResponse::Error {
                        code: "ERR_BACKGROUND_TASK".to_string(),
                        message,
                    }),
                }
            }
            ClientRequest::SendBackgroundTaskInput {
                command_id,
                task_id,
                input,
            } => match self.write_background_task(task_id, input).await {
                Ok(()) => Some(ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: 1,
                }),
                Err(message) => Some(ServerResponse::Error {
                    code: "ERR_BACKGROUND_TASK".to_string(),
                    message,
                }),
            },
            ClientRequest::KillBackgroundTask {
                command_id,
                task_id,
            } => match self.kill_background_task(task_id).await {
                Ok(()) => Some(ServerResponse::CommandApplied {
                    command_id: command_id.clone(),
                    new_state_rev: 1,
                }),
                Err(message) => Some(ServerResponse::Error {
                    code: "ERR_BACKGROUND_TASK".to_string(),
                    message,
                }),
            },
            _ => None,
        }
    }

    /// Executes a submitted prompt turn in the background:
    /// - Instant deterministic workspace slash commands (`/read`, `/symbols`, `/intel`, `/rwi`, `/computer`),
    /// - Real `StateGraph` + `RoleModelRouter` + `nexus-tools` multi-step agent loop when live provider
    ///   credentials exist in `NexusVault` or environment,
    /// - Fast (`< 50ms`, zero network timeout) bilingual (`zh-CN` / `en-US`) local inspection fallback
    ///   when no provider credential is configured yet.
    pub fn spawn_turn_execution(
        &self,
        sessions: SessionManager,
        memory: MemoryEngine,
        session_id: SessionId,
        prompt: String,
    ) {
        let hub = self.clone();
        tokio::spawn(async move {
            let mut recovery = TurnExecutionGuard::new(sessions.clone(), session_id.clone());
            hub.execute_turn(sessions, memory, session_id, prompt).await;
            recovery.disarm();
        });
    }

    /// Spawns the resident background unattended scheduler ticker (cron/interval/once). Returns a
    /// [`crate::kernel::v4_scheduler::SchedulerLoopGuard`] that aborts the ticker on drop. The
    /// daemon calls this in `NexusDaemon::run`; tests call it directly to drive real auto-fires.
    pub fn spawn_scheduler_loop(
        &self,
        sessions: SessionManager,
        memory: MemoryEngine,
    ) -> crate::kernel::v4_scheduler::SchedulerLoopGuard {
        let hub = self.clone();
        let handle = tokio::spawn(async move {
            crate::kernel::v4_scheduler::scheduler_loop(hub, sessions, memory).await;
        });
        crate::kernel::v4_scheduler::SchedulerLoopGuard::new(handle)
    }

    async fn execute_turn(
        &self,
        sessions: SessionManager,
        memory: MemoryEngine,
        session_id: SessionId,
        prompt: String,
    ) {
        let Ok(actor) = sessions.get_actor(&session_id) else {
            return;
        };
        let Ok(summary) = actor.summary().await else {
            return;
        };

        let cfg_view = self.vault.redacted_config_view().unwrap_or_else(|_| json!({}));
        let ui_lang = cfg_view
            .pointer("/ui/language")
            .and_then(Value::as_str)
            .unwrap_or("zh-CN");
        let is_en = ui_lang.to_ascii_lowercase().starts_with("en");
        let session_primary = cfg_view
            .pointer("/routing/session_primary")
            .and_then(Value::as_str)
            .unwrap_or("auto/deepseek-v4-pro")
            .to_string();
        let offline_local_only = cfg_view
            .pointer("/security/offline_local_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let workspace_root = resolve_session_workspace_root(&summary, &memory);

        let route = ComputerUseIntentRouter::classify(&prompt);
        let mut rwi_status_opt = None;
        if route.computer_use_required {
            {
                // Use the per-session assembler so RWI tool activation never leaks across sessions.
                let assembler = self.get_or_create_session_assembler(&session_id);
                let mut guard = assembler.lock();
                let _ = guard.tool_search("nexus-computer-use computer_use", 6);
            }
            rwi_status_opt = self.computer_use.status().await.ok();
        }

        // 1. Deterministic instant slash commands (`< 50ms`, works 100% offline or online).
        if let Some((reasoning_msg, reply_msg)) = self
            .try_execute_slash_command(&prompt, &workspace_root, is_en)
            .await
        {
            emit_lane_delta(&actor, &session_id, summary.state_rev, "reasoning", &reasoning_msg).await;
            emit_lane_delta(&actor, &session_id, summary.state_rev, "assistant", &reply_msg).await;
            let _ = actor.complete_turn(reply_msg).await;
            return;
        }

        // 1b. Activate any skill bound to this session: emit `SkillActivated` and inject the
        //     `SKILL.md` instruction body into the turn so it reaches the LLM prompt.
        if let Some(skill) = self.active_skill_for_session(&session_id) {
            let _ = actor
                .commit_event(
                    SemanticEventPayload::SkillActivated {
                        skill_id: skill.skill_id.clone(),
                        name: skill.name.clone(),
                        allowed_tools: skill.allowed_tools.clone(),
                    },
                    None,
                )
                .await;
        }

        // 2. Refresh the PERSISTENT `RoleModelRouter` role pools from Vault + Env (the router itself,
        //    its circuit breakers, sticky cache and `BillingLedger` survive across turns).
        let live_provider_count = self.refresh_router_pools(&cfg_view);
        let _ = (&session_primary, offline_local_only);

        if live_provider_count > 0 {
            self.run_graph_agent_turn(
                &sessions,
                &actor,
                &summary,
                &memory,
                &workspace_root,
                &cfg_view,
                is_en,
                offline_local_only,
                &route,
                rwi_status_opt.as_ref(),
                &prompt,
            )
            .await;
        } else {
            self.run_offline_fallback_turn(
                &actor,
                &session_id,
                summary.state_rev,
                &memory,
                &workspace_root,
                is_en,
                offline_local_only,
                &route,
                rwi_status_opt.as_ref(),
                &prompt,
            )
            .await;
        }
    }

    pub(crate) fn build_secret_resolver(&self, cfg_view: &Value) -> Arc<LayeredSecretResolver> {
        let vault_ref = Arc::clone(&self.vault);
        let allow_env = self.allow_env_secrets.load(Ordering::SeqCst)
            && !cfg_view
                .pointer("/providers/disable_env_fallback")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        Arc::new(
            LayeredSecretResolver::from_fn(move |cred_id| {
                vault_ref
                    .with_unsealed_credential(cred_id, |bytes| {
                        String::from_utf8_lossy(bytes).into_owned()
                    })
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(Zeroizing::new)
            })
            .with_env_fallback(allow_env),
        )
    }

    /// Builds the direct user-API-key / local / official-CLI provider candidates (OpenAI, Anthropic,
    /// Gemini API, DeepSeek, OpenRouter, loopback Ollama, `codex` / `claude` CLI transports),
    /// with the preferred `routing.session_primary` provider promoted to the front.
    pub(crate) fn build_direct_api_candidates(
        &self,
        cfg_view: &Value,
        session_primary: &str,
        secret_resolver: Arc<LayeredSecretResolver>,
    ) -> Vec<Arc<dyn ModelProvider>> {
        let mut candidates: Vec<Arc<dyn ModelProvider>> = Vec::new();
        let primary_lower = session_primary.trim().to_ascii_lowercase();

        // Track A — OpenAI (supports custom `providers.custom_base_url`, `providers.openai.base_url`,
        // `NEXUS_OPENAI_BASE_URL`, or `OPENAI_BASE_URL`).
        if secret_resolver.probe_secret("openai.api_key").is_some() {
            let base_url = cfg_view
                .pointer("/providers/openai/base_url")
                .or_else(|| cfg_view.pointer("/providers/custom_base_url/openai"))
                .or_else(|| cfg_view.pointer("/providers/custom_base_url"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    self.vault
                        .with_unsealed_credential("providers.openai.base_url", |b| {
                            String::from_utf8_lossy(b).into_owned()
                        })
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .or_else(|| {
                    std::env::var("NEXUS_OPENAI_BASE_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .or_else(|| {
                    std::env::var("OPENAI_BASE_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_else(|| "https://api.openai.com".to_string());

            let model_id = cfg_view
                .pointer("/providers/openai/model")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if primary_lower.starts_with("gpt-")
                        || primary_lower.starts_with("o1")
                        || primary_lower.starts_with("o3")
                        || primary_lower.starts_with("o4")
                    {
                        session_primary.to_string()
                    } else {
                        "gpt-4.1".to_string()
                    }
                });

            let wire_mode = match cfg_view
                .pointer("/providers/openai/wire_mode")
                .and_then(Value::as_str)
            {
                Some("responses") => OpenAiWireMode::Responses,
                _ => OpenAiWireMode::ChatCompletions,
            };

            if let Ok(p) = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
                id: "openai".to_string(),
                model_id,
                model_family: "openai-gpt".to_string(),
                base_url,
                wire_mode,
                vendor: OpenAiVendor::OpenAi,
                cred_id: Some("openai.api_key".to_string()),
                secret_resolver: Some(secret_resolver.clone()),
            }) {
                candidates.push(Arc::new(p));
            }
        }

        // Track A — Anthropic
        if secret_resolver.probe_secret("anthropic.api_key").is_some() {
            let base_url = cfg_view
                .pointer("/providers/anthropic/base_url")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    std::env::var("ANTHROPIC_BASE_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_else(|| "https://api.anthropic.com".to_string());

            let model_id = cfg_view
                .pointer("/providers/anthropic/model")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if primary_lower.starts_with("claude-") && primary_lower != "claude-cli" {
                        session_primary.to_string()
                    } else {
                        "claude-sonnet-4-20250514".to_string()
                    }
                });

            if let Ok(p) = AnthropicMessagesProvider::new(AnthropicMessagesConfig {
                id: "anthropic".to_string(),
                model_id,
                model_family: "anthropic-claude".to_string(),
                base_url,
                cred_id: Some("anthropic.api_key".to_string()),
                secret_resolver: Some(secret_resolver.clone()),
                thinking_budget_tokens: None,
            }) {
                candidates.push(Arc::new(p));
            }
        }

        // Track A — Gemini
        if secret_resolver.probe_secret("gemini.api_key").is_some() {
            let base_url = cfg_view
                .pointer("/providers/gemini/base_url")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    std::env::var("GEMINI_BASE_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_else(|| "https://generativelanguage.googleapis.com".to_string());

            let model_id = cfg_view
                .pointer("/providers/gemini/model")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if primary_lower.starts_with("gemini-") {
                        session_primary.to_string()
                    } else {
                        "gemini-2.5-pro".to_string()
                    }
                });

            if let Ok(p) = GeminiProvider::new(GeminiConfig {
                id: "gemini".to_string(),
                model_id,
                model_family: "google-gemini".to_string(),
                base_url,
                cred_id: Some("gemini.api_key".to_string()),
                secret_resolver: Some(secret_resolver.clone()),
            }) {
                candidates.push(Arc::new(p));
            }
        }

        // Track A — DeepSeek
        if secret_resolver.probe_secret("deepseek.api_key").is_some() {
            let base_url = cfg_view
                .pointer("/providers/deepseek/base_url")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    std::env::var("DEEPSEEK_BASE_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_else(|| "https://api.deepseek.com".to_string());

            let model_id = cfg_view
                .pointer("/providers/deepseek/model")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| "deepseek-chat".to_string());

            if let Ok(p) = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
                id: "deepseek".to_string(),
                model_id,
                model_family: "deepseek".to_string(),
                base_url,
                wire_mode: OpenAiWireMode::ChatCompletions,
                vendor: OpenAiVendor::DeepSeek,
                cred_id: Some("deepseek.api_key".to_string()),
                secret_resolver: Some(secret_resolver.clone()),
            }) {
                candidates.push(Arc::new(p));
            }
        }

        // Track A — OpenRouter
        if secret_resolver.probe_secret("openrouter.api_key").is_some() {
            let base_url = cfg_view
                .pointer("/providers/openrouter/base_url")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    std::env::var("OPENROUTER_BASE_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_else(|| "https://openrouter.ai/api".to_string());

            let model_id = cfg_view
                .pointer("/providers/openrouter/model")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| "openai/gpt-4.1".to_string());

            if let Ok(p) = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
                id: "openrouter".to_string(),
                model_id,
                model_family: "openrouter".to_string(),
                base_url,
                wire_mode: OpenAiWireMode::ChatCompletions,
                vendor: OpenAiVendor::OpenRouter,
                cred_id: Some("openrouter.api_key".to_string()),
                secret_resolver: Some(secret_resolver),
            }) {
                candidates.push(Arc::new(p));
            }
        }

        // Local Loopback Ollama (`127.0.0.1:11434`) ONLY when `NEXUS_ENABLE_OLLAMA=1`.
        if std::env::var("NEXUS_ENABLE_OLLAMA").as_deref() == Ok("1") {
            let ollama_model = cfg_view
                .pointer("/providers/ollama/model")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("qwen2.5-coder:7b");
            if let Ok(local) = LocalInferenceProvider::new(
                "ollama-local",
                LocalEngineKind::Ollama,
                ollama_model,
                "http://127.0.0.1:11434",
            ) {
                candidates.push(Arc::new(local));
            }
        }

        // Track B — CLI Subscription Connectors ONLY when `NEXUS_ENABLE_CLI_SUBSCRIPTION=1`
        // or explicitly selected as `routing.session_primary` (`"codex-cli"` / `"claude-cli"`).
        let enable_cli_sub = std::env::var("NEXUS_ENABLE_CLI_SUBSCRIPTION").as_deref() == Ok("1");
        if enable_cli_sub || primary_lower == "codex-cli" || primary_lower == "claude-cli" {
            let registry = DuplicateAuthSnapshotRegistry::new();
            let singleflight = Arc::new(SingleflightRefreshGroup::new());

            if enable_cli_sub || primary_lower == "codex-cli" {
                let transport = Arc::new(CodexCliRpcTransport::new());
                if (primary_lower == "codex-cli" || transport.discover_binary().is_some())
                    && let Ok(conn) = CodexAppServerConnector::register_new(
                        CodexAppServerConfig {
                            connector_id: "codex-cli".to_string(),
                            model_id: "codex-default".to_string(),
                            model_family: "openai-gpt".to_string(),
                            issuer: "https://auth.openai.com".to_string(),
                            subject_account_id: "local-codex-cli".to_string(),
                            workspace_id: None,
                            min_lease_ttl_ms: 10_000,
                        },
                        &registry,
                        singleflight.clone(),
                        transport,
                    )
                {
                    candidates.push(Arc::new(conn));
                }
            }

            if enable_cli_sub || primary_lower == "claude-cli" {
                let transport = Arc::new(ClaudeCliAcpTransport::new());
                if (primary_lower == "claude-cli" || transport.discover_binary().is_some())
                    && let Ok(conn) = ClaudeOfficialAcpConnector::register_new(
                        ClaudeOfficialAcpConfig {
                            connector_id: "claude-cli".to_string(),
                            model_id: "claude-default".to_string(),
                            model_family: "anthropic-claude".to_string(),
                            issuer: "https://console.anthropic.com".to_string(),
                            subject_account_id: "local-claude-cli".to_string(),
                            workspace_id: None,
                            min_lease_ttl_ms: 10_000,
                        },
                        &registry,
                        singleflight,
                        transport,
                    )
                {
                    candidates.push(Arc::new(conn));
                }
            }
        }

        // Promote user's preferred `routing.session_primary` provider to front of candidate pool.
        if let Some(pos) = candidates.iter().position(|p| {
            p.id().eq_ignore_ascii_case(&primary_lower)
                || p.model_id().eq_ignore_ascii_case(&primary_lower)
                || (primary_lower.contains("gpt") && p.id() == "openai")
                || (primary_lower.contains("claude") && p.id() == "anthropic")
                || (primary_lower.contains("gemini") && p.id() == "gemini")
                || (primary_lower.contains("deepseek") && p.id() == "deepseek")
        }) && pos > 0
        {
            let preferred = candidates.remove(pos);
            candidates.insert(0, preferred);
        }
        candidates
    }

    async fn try_execute_slash_command(
        &self,
        prompt: &str,
        workspace_root: &Path,
        is_en: bool,
    ) -> Option<(String, String)> {
        let trimmed = prompt.trim();
        if !trimmed.starts_with('/') {
            return None;
        }

        let (cmd, rest) = match trimmed.split_once(char::is_whitespace) {
            Some((c, r)) => (c, r.trim()),
            None => (trimmed, ""),
        };

        match cmd {
            "/read" => {
                if rest.is_empty() {
                    let msg = if is_en {
                        "Usage: `/read <relative_path>`".to_string()
                    } else {
                        "用法：`/read <工作区相对路径>`".to_string()
                    };
                    return Some(("Slash command /read missing path".to_string(), msg));
                }
                let reader = FsReadEngine::new(workspace_root);
                let res = reader.read(&FsReadRequest {
                    path: rest.to_string(),
                    start_line: None,
                    end_line: None,
                    include_hashlines: true,
                    max_inline_bytes: Some(16_384),
                });
                let reasoning = format!(
                    "Executed deterministic FsReadEngine on '{}' (workspace={})",
                    rest,
                    workspace_root.display()
                );
                let reply = match res {
                    Ok(FsReadResponse::Text {
                        path,
                        blake3_hex,
                        total_lines,
                        rendered,
                        ..
                    }) => {
                        if is_en {
                            format!(
                                "### File `{path}` ({total_lines} lines, blake3 `{blake3_hex}`)\n```text\n{rendered}\n```"
                            )
                        } else {
                            format!(
                                "### 文件 `{path}`（共 {total_lines} 行，blake3 `{blake3_hex}`）\n```text\n{rendered}\n```"
                            )
                        }
                    }
                    Ok(FsReadResponse::VerifiedMedia {
                        path,
                        mime_type,
                        width,
                        height,
                        byte_len,
                        blake3_hex,
                        ..
                    }) => {
                        if is_en {
                            format!(
                                "Verified media `{path}`: `{mime_type}` ({width}x{height}, {byte_len} bytes, blake3 `{blake3_hex}`)."
                            )
                        } else {
                            format!(
                                "已校验媒体文件 `{path}`：`{mime_type}`（{width}x{height}，{byte_len} 字节，blake3 `{blake3_hex}`）。"
                            )
                        }
                    }
                    Err(err) => {
                        if is_en {
                            format!("Failed to read `{rest}`: {err}")
                        } else {
                            format!("读取 `{rest}` 失败：{err}")
                        }
                    }
                };
                Some((reasoning, reply))
            }
            "/symbols" | "/intel" => {
                if rest.is_empty() {
                    let msg = if is_en {
                        "Usage: `/symbols <relative_path>`".to_string()
                    } else {
                        "用法：`/symbols <工作区相对路径>`".to_string()
                    };
                    return Some(("Slash command /symbols missing path".to_string(), msg));
                }
                let reasoning = format!(
                    "Executed CodeIntelEngine AST symbol extraction on '{}' (workspace={})",
                    rest,
                    workspace_root.display()
                );
                let reply = match resolve_confined_path(workspace_root, rest)
                    .and_then(|full| std::fs::read_to_string(full).map_err(ToolError::from))
                {
                    Ok(source) => {
                        let intel = CodeIntelEngine::new(workspace_root);
                        let symbols = intel.index_source_symbols(rest, &source);
                        if symbols.is_empty() {
                            if is_en {
                                format!("No AST symbols extracted from `{rest}`.")
                            } else {
                                format!("未在 `{rest}` 中提取到结构化 AST 符号。")
                            }
                        } else {
                            let lines: Vec<String> = symbols
                                .iter()
                                .map(|s| {
                                    format!(
                                        "- `{}` ({:?}, L{}..L{}): `{}`",
                                        s.name, s.kind, s.start_line, s.end_line, s.signature
                                    )
                                })
                                .collect();
                            if is_en {
                                format!(
                                    "### AST Symbols in `{rest}` ({})\n{}",
                                    symbols.len(),
                                    lines.join("\n")
                                )
                            } else {
                                format!(
                                    "### `{rest}` 结构化 AST 符号（共 {} 项）\n{}",
                                    symbols.len(),
                                    lines.join("\n")
                                )
                            }
                        }
                    }
                    Err(err) => {
                        if is_en {
                            format!("Code intelligence read failed for `{rest}`: {err}")
                        } else {
                            format!("代码符号分析读取 `{rest}` 失败：{err}")
                        }
                    }
                };
                Some((reasoning, reply))
            }
            "/rwi" | "/computer" => {
                let st_res = self.computer_use.status().await;
                let targets_res = self.computer_use.targets(None).await;
                let reasoning =
                    "Queried live RWI Native Computer Use status & target inventory".to_string();
                let reply = match st_res {
                    Ok(st) => {
                        let target_count = targets_res
                            .as_ref()
                            .ok()
                            .and_then(|t| {
                                t.as_array()
                                    .or_else(|| t.get("targets").and_then(Value::as_array))
                            })
                            .map(|a| a.len())
                            .unwrap_or(0);
                        if is_en {
                            format!(
                                "### RWI Native Computer Use (`nexus-computer-use`)\n- Binary found: `{}`\n- Agent running: `{}`\n- Version: `{}`\n- Registered tools: `{}`\n- Self-tamper lock: `{}`\n- Visible targets: `{}`",
                                st.rwi_binary_found,
                                st.rwi_agent_running,
                                st.rwi_version.as_deref().unwrap_or("unknown"),
                                st.tool_count,
                                st.self_tamper_lock,
                                target_count
                            )
                        } else {
                            format!(
                                "### RWI 原生桌面操控底座（`nexus-computer-use`）\n- 二进制已就绪：`{}`\n- 守护代理运行中：`{}`\n- 版本：`{}`\n- 工具数量：`{}`\n- 防自篡改锁：`{}`\n- 当前可见目标数：`{}`",
                                st.rwi_binary_found,
                                st.rwi_agent_running,
                                st.rwi_version.as_deref().unwrap_or("unknown"),
                                st.tool_count,
                                st.self_tamper_lock,
                                target_count
                            )
                        }
                    }
                    Err(err) => {
                        if is_en {
                            format!("RWI status check failed: {err}")
                        } else {
                            format!("RWI 状态检查失败：{err}")
                        }
                    }
                };
                Some((reasoning, reply))
            }
            _ => None,
        }
    }

    /// Builds the unified orthogonal [`nexus_policy::PathPolicy`] for a session + optional tool call.
    pub(crate) fn session_path_policy(
        &self,
        summary: &SessionSummary,
        workspace_root: &Path,
        cfg_view: &Value,
        args: Option<&Value>,
    ) -> nexus_policy::PathPolicy {
        self.session_path_policy_for_context(summary, workspace_root, cfg_view, args, false)
    }

    /// Builds the unified orthogonal [`nexus_policy::PathPolicy`] for a session + optional tool call.
    ///
    /// When `is_subagent == true`, effective `SandboxMode` is strictly clamped to at most
    /// [`nexus_policy::SandboxMode::WorkspaceWrite`] (never `Unsandboxed`) even if the parent
    /// session runs in `PermissionMode::FullAccess` or has a session-level `Unsandboxed` override,
    /// and per-call sandbox escalations are ignored.
    pub(crate) fn session_path_policy_for_context(
        &self,
        summary: &SessionSummary,
        workspace_root: &Path,
        cfg_view: &Value,
        args: Option<&Value>,
        is_subagent: bool,
    ) -> nexus_policy::PathPolicy {
        let perm_mode = self.session_permission_mode(&summary.session_id, cfg_view);
        let sandbox_enabled = cfg_view
            .pointer("/security/sandbox_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let mut sandbox_mode = self
            .kernel
            .v3
            .session_sandbox_overrides
            .lock()
            .get(&summary.session_id)
            .copied()
            .unwrap_or_else(|| {
                nexus_policy::SandboxMode::from_permission_mode(perm_mode, sandbox_enabled)
            });
        // If this call explicitly requested one-shot escalation (and already passed `gate_tool_call`),
        // elevate THIS call to `Unsandboxed` (while preserving the immutable L2 Trust-Anchor floor).
        // SubAgents are NEVER permitted to escalate to `Unsandboxed`.
        if !is_subagent
            && let Some(a) = args
            && let Ok(Some(esc)) = nexus_policy::parse_sandbox_escalation(a)
        {
            sandbox_mode = esc.requested_mode;
        }
        if is_subagent && sandbox_mode == nexus_policy::SandboxMode::Unsandboxed {
            sandbox_mode = nexus_policy::SandboxMode::WorkspaceWrite;
        }
        let mut extra_raw: Vec<String> = Vec::new();
        let project_rec = self
            .storage
            .as_ref()
            .and_then(|s| s.get_project(&summary.project_id).ok().flatten())
            .or_else(|| {
                self.memory
                    .as_ref()
                    .and_then(|m| m.get_project(&summary.project_id).ok().flatten())
            })
            .or_else(|| {
                let ws_str = workspace_root.to_string_lossy();
                self.storage
                    .as_ref()
                    .and_then(|s| s.get_project_by_root(&ws_str).ok().flatten())
                    .or_else(|| {
                        self.memory
                            .as_ref()
                            .and_then(|m| m.get_project_by_root(&ws_str).ok().flatten())
                    })
            });
        if let Some(project) = project_rec {
            for raw in project.allowed_paths {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed.starts_with('/') || trimmed.starts_with('~') {
                    extra_raw.push(trimmed.to_string());
                } else {
                    extra_raw.push(workspace_root.join(trimmed).to_string_lossy().to_string());
                }
            }
        }
        let mut additional = nexus_policy::PathPolicy::extract_allowed_paths(cfg_view, &extra_raw);
        if let Some(session_dirs) = self
            .kernel
            .v3
            .session_allowed_paths
            .lock()
            .get(&summary.session_id)
            .cloned()
        {
            additional.extend(session_dirs);
        }
        let anchor = nexus_policy::L2TrustAnchor::from_data_dir(self.vault.vault_path().parent());
        let spill = managed_tool_output_dir();
        nexus_policy::PathPolicy::new(
            sandbox_mode,
            workspace_root,
            &additional,
            Some(&spill),
            anchor,
        )
    }

    /// Discovers skills available for a specific workspace + global skill directories.
    pub(crate) fn list_skills_for_workspace(&self, workspace_root: &Path) -> Vec<SkillSummary> {
        let mut global_skill_dirs: Vec<PathBuf> = Vec::new();
        let disable_global = std::env::var("NEXUS_DISABLE_GLOBAL_SKILLS")
            .ok()
            .as_deref()
            == Some("1");
        if !disable_global
            && let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        {
            global_skill_dirs.push(home.join(".nexus/skills"));
            global_skill_dirs.push(home.join(".config/magpie/library/skills"));
            global_skill_dirs.push(home.join(".agents/skills"));
            global_skill_dirs.push(home.join(".claude/skills"));
        }
        discover_skills_with_dirs(&[workspace_root.to_path_buf()], &global_skill_dirs)
    }

    /// Raw tool executor (no permission gating, no trace emission). Callers MUST run
    /// `NexusEcosystemHub::execute_tool_gated` which enforces L2 baselines, the session
    /// `PermissionMode`, granular rules, approvals, and emits `ToolCallObserved` traces.
    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    pub(crate) async fn execute_agent_tool_call(
        &self,
        sessions: &SessionManager,
        actor: &SessionActorHandle,
        summary: &SessionSummary,
        workspace_root: &Path,
        cfg_view: &Value,
        superstep: u64,
        default_idem_key: &str,
        tool_name: &str,
        arguments_json: &str,
    ) -> (String, bool) {
        self.execute_agent_tool_call_with_context(
            sessions,
            actor,
            summary,
            workspace_root,
            cfg_view,
            superstep,
            default_idem_key,
            tool_name,
            arguments_json,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_agent_tool_call_with_context(
        &self,
        sessions: &SessionManager,
        actor: &SessionActorHandle,
        summary: &SessionSummary,
        workspace_root: &Path,
        cfg_view: &Value,
        superstep: u64,
        default_idem_key: &str,
        tool_name: &str,
        arguments_json: &str,
        is_subagent: bool,
    ) -> (String, bool) {
        let args_val: Value = match serde_json::from_str(arguments_json) {
            Ok(v) => v,
            Err(e) => {
                return (
                    nexus_tools::ToolEnvelope::err(
                        "INVALID_JSON_ARGS",
                        true,
                        format!("invalid tool JSON arguments: {e}"),
                        "Ensure tool arguments are valid UTF-8 JSON matching the tool schema.",
                        None,
                    )
                    .to_json_string(),
                    true,
                );
            }
        };
        let path_policy = self.session_path_policy_for_context(
            summary,
            workspace_root,
            cfg_view,
            Some(&args_val),
            is_subagent,
        );
        let effective_cwd = self
            .kernel
            .v3
            .session_working_dirs
            .lock()
            .get(&summary.session_id)
            .cloned()
            .filter(|p| p.is_dir())
            .filter(|p| {
                !is_subagent
                    || resolve_confined_path(workspace_root, &p.to_string_lossy()).is_ok()
            })
            .unwrap_or_else(|| workspace_root.to_path_buf());

        let (result_json, is_error) = match tool_name {
            "fs_read" | "read" => {
                let mut normalized_args = args_val.clone();
                if let Some(obj) = normalized_args.as_object_mut() {
                    if !obj.contains_key("path")
                        && let Some(fp) = obj.get("file_path").cloned()
                    {
                        obj.insert("path".into(), fp);
                    }
                    if !obj.contains_key("start_line")
                        && let Some(offset) = obj.get("offset").and_then(Value::as_u64)
                    {
                        let s = offset.max(1);
                        obj.insert("start_line".into(), json!(s));
                        if let Some(lim) = obj.get("limit").and_then(Value::as_u64) {
                            obj.insert(
                                "end_line".into(),
                                json!(s.saturating_add(lim.saturating_sub(1))),
                            );
                        }
                    }
                }
                let req: FsReadRequest = match serde_json::from_value(normalized_args) {
                    Ok(r) => r,
                    Err(e) => {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                "INVALID_ARGS",
                                true,
                                format!("invalid read args: {e}"),
                                "Provide `path` (string) and optional `start_line`/`end_line` (1-based integers).",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                };
                let target = match path_policy.check_read(&req.path) {
                    Ok(p) => p,
                    Err(denial) => {
                        if let Some(data_dir) = self.vault.vault_path().parent()
                            && let Some(rel_path) =
                                safe_daemon_data_rel_path(data_dir, &req.path)
                        {
                            let mut scoped_req = req.clone();
                            scoped_req.path = rel_path;
                            if let Ok(resp @ FsReadResponse::VerifiedMedia { .. }) =
                                FsReadEngine::new(data_dir).read(&scoped_req)
                            {
                                return (fs_read_to_content(&resp), false);
                            }
                        }
                        return (denial.to_error_json().to_string(), true);
                    }
                };
                let ws_canon = std::fs::canonicalize(workspace_root)
                    .unwrap_or_else(|_| workspace_root.to_path_buf());
                if target.starts_with(&ws_canon)
                    && let Err(e) = nexus_tools::fs_read::check_nexusignore(workspace_root, &target)
                {
                    return (
                        nexus_tools::ToolEnvelope::err(
                            "ERR_NEXUSIGNORE_DENIED",
                            false,
                            e.to_string(),
                            "This file is ignored by .nexusignore.",
                            None,
                        )
                        .to_json_string(),
                        true,
                    );
                }
                let engine = FsReadEngine::new(workspace_root);
                match engine.read_resolved(&target, &req) {
                    Ok(resp) => {
                        if let FsReadResponse::Text { ref blake3_hex, .. } = resp
                            && target.is_file()
                        {
                            let byte_len = std::fs::metadata(&target)
                                .map(|m| m.len() as usize)
                                .unwrap_or(0);
                            self.kernel.v3.observation_ledger.record(
                                &summary.session_id,
                                &target,
                                blake3_hex.clone(),
                                byte_len,
                            );
                        }
                        (fs_read_to_content(&resp), false)
                    }
                    Err(ToolError::FileNotFound(missing)) => {
                        let ancestor_hint =
                            nexus_tools::nearest_existing_ancestor_hint(&missing).unwrap_or_else(
                                || "Use `glob` to locate the exact path.".into(),
                            );
                        (
                            nexus_tools::ToolEnvelope::err(
                                "FS_NOT_FOUND",
                                true,
                                format!("file not found: {}", missing.display()),
                                ancestor_hint,
                                Some(json!({ "path": req.path })),
                            )
                            .to_json_string(),
                            true,
                        )
                    }
                    Err(err) => (
                        nexus_tools::ToolEnvelope::err(
                            "FS_READ_ERROR",
                            true,
                            err.to_string(),
                            "Verify the file exists and is valid UTF-8 text or intact PNG/JPEG/WebP/GIF media.",
                            None,
                        )
                        .to_json_string(),
                        true,
                    ),
                }
            }
            "edit" => {
                let requested_path = args_val
                    .get("path")
                    .or_else(|| args_val.get("file_path"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let old_string = match args_val.get("old_string").and_then(Value::as_str) {
                    Some(s) => s,
                    None => {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                "INVALID_ARGS",
                                true,
                                "edit requires string field `old_string`",
                                "Call edit({path, old_string, new_string, replace_all?}).",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                };
                let new_string = match args_val.get("new_string").and_then(Value::as_str) {
                    Some(s) => s,
                    None => {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                "INVALID_ARGS",
                                true,
                                "edit requires string field `new_string`",
                                "Call edit({path, old_string, new_string, replace_all?}).",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                };
                let replace_all = args_val
                    .get("replace_all")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let target = match path_policy.check_write(requested_path) {
                    Ok(p) => p,
                    Err(denial) => return (denial.to_error_json().to_string(), true),
                };
                let ws_canon = std::fs::canonicalize(workspace_root)
                    .unwrap_or_else(|_| workspace_root.to_path_buf());
                if target == ws_canon.join(".nexusignore") {
                    return (
                        nexus_tools::ToolEnvelope::err(
                            "ERR_NEXUSIGNORE_DENIED",
                            false,
                            "editing .nexusignore is not allowed",
                            "Modify project source files instead.",
                            None,
                        )
                        .to_json_string(),
                        true,
                    );
                }
                if target.starts_with(&ws_canon)
                    && let Err(e) = nexus_tools::fs_read::check_nexusignore(workspace_root, &target)
                {
                    return (
                        nexus_tools::ToolEnvelope::err(
                            "ERR_NEXUSIGNORE_DENIED",
                            false,
                            e.to_string(),
                            "File is excluded by .nexusignore.",
                            None,
                        )
                        .to_json_string(),
                        true,
                    );
                }
                if !target.is_file() {
                    let hint = nexus_tools::nearest_existing_ancestor_hint(&target)
                        .unwrap_or_else(|| "Use `write` to create a new file.".into());
                    return (
                        nexus_tools::ToolEnvelope::err(
                            "FS_NOT_FOUND",
                            true,
                            format!("cannot edit '{requested_path}': file does not exist"),
                            hint,
                            Some(json!({ "path": requested_path })),
                        )
                        .to_json_string(),
                        true,
                    );
                }
                let before_bytes = match std::fs::read(&target) {
                    Ok(b) => b,
                    Err(e) => {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                "FS_READ_ERROR",
                                true,
                                format!("failed to read '{requested_path}': {e}"),
                                "Check file permissions and retry.",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                };
                let before_hash = blake3::hash(&before_bytes).to_hex().to_string();
                if let Err(stale) = self.kernel.v3.observation_ledger.check_version(
                    &summary.session_id,
                    &target,
                    &before_hash,
                    false,
                ) {
                    return (stale.to_envelope_json(), true);
                }
                let before_text = match std::str::from_utf8(&before_bytes) {
                    Ok(t) => t,
                    Err(_) => {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                "FS_BINARY_UNSUPPORTED",
                                false,
                                format!("cannot edit binary file '{requested_path}'"),
                                "Use a dedicated script or binary tool.",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                };
                let outcome = match nexus_tools::apply_edit_v2(
                    requested_path,
                    before_text,
                    old_string,
                    new_string,
                    replace_all,
                ) {
                    Ok(o) => o,
                    Err(fail) => return (fail.to_envelope_json(), true),
                };
                if let Err(e) = nexus_tools::fs_edit_cas::validate_new_text(
                    requested_path,
                    Some(before_text),
                    &outcome.new_content,
                ) {
                    return (
                        nexus_tools::ToolEnvelope::err(
                            "FS_VALIDATION_ERROR",
                            true,
                            e.to_string(),
                            "Fix the replacement text syntax/integrity and retry.",
                            None,
                        )
                        .to_json_string(),
                        true,
                    );
                }
                if let Err(e) =
                    nexus_tools::write_file_atomic(&target, outcome.new_content.as_bytes())
                {
                    return (
                        nexus_tools::ToolEnvelope::err(
                            "FS_WRITE_ERROR",
                            true,
                            e.to_string(),
                            "Check directory permissions and disk space.",
                            None,
                        )
                        .to_json_string(),
                        true,
                    );
                }
                let post_bytes = outcome.new_content.as_bytes().to_vec();
                let post_hash = blake3::hash(&post_bytes).to_hex().to_string();
                self.kernel.v3.observation_ledger.record(
                    &summary.session_id,
                    &target,
                    post_hash.clone(),
                    post_bytes.len(),
                );
                self.stage_fs_write_snapshot(
                    actor,
                    summary,
                    workspace_root,
                    requested_path,
                    Some(before_bytes),
                    Some(post_bytes),
                )
                .await;
                let (diags, lsp_source) = self
                    .collect_post_write_lsp(
                        workspace_root,
                        &[(requested_path.to_string(), outcome.new_content)],
                    )
                    .await;
                (
                    json!({
                        "ok": true,
                        "path": requested_path,
                        "replacements": outcome.replacements,
                        "match_tier": outcome.match_tier,
                        "match_lines": outcome.match_lines,
                        "observed_version": post_hash,
                        "lsp_source": lsp_source,
                        "lsp_diagnostics": diags,
                    })
                    .to_string(),
                    false,
                )
            }
            "apply_patch" => {
                let raw_patch = match args_val
                    .get("patch")
                    .or_else(|| args_val.get("input"))
                    .and_then(Value::as_str)
                {
                    Some(s) if !s.trim().is_empty() => s,
                    _ => {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                "INVALID_ARGS",
                                true,
                                "apply_patch requires non-empty string field `patch` (Codex V4A format)",
                                "Provide V4A patch starting with `*** Begin Patch` and `*** Update File:` / `*** Add File:` / `*** Delete File:`.",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                };
                let ws_canon = std::fs::canonicalize(workspace_root)
                    .unwrap_or_else(|_| workspace_root.to_path_buf());
                let mut pre_snapshots: Vec<(String, PathBuf, Option<Vec<u8>>)> = Vec::new();
                let receipt = match nexus_tools::execute_v4a_patch(raw_patch, |rel| {
                    let target = path_policy
                        .check_write(rel)
                        .map_err(|d| d.to_sandbox_marker())?;
                    if target == ws_canon.join(".nexusignore") {
                        return Err(
                            "ERR_NEXUSIGNORE_DENIED: editing .nexusignore is not allowed".into(),
                        );
                    }
                    if target.starts_with(&ws_canon) {
                        nexus_tools::fs_read::check_nexusignore(workspace_root, &target)
                            .map_err(|e| e.to_string())?;
                    }
                    let pre = std::fs::read(&target).ok();
                    pre_snapshots.push((rel.to_string(), target.clone(), pre));
                    Ok(target)
                }) {
                    Ok(r) => r,
                    Err(e) => {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                "PATCH_APPLY_FAILED",
                                true,
                                e,
                                "Re-read target files and ensure patch context lines match current content.",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                };
                let mut written_for_lsp = Vec::new();
                for (rel, target, pre) in pre_snapshots {
                    let after = std::fs::read(&target).ok();
                    if let Some(ref b) = after {
                        let hash = blake3::hash(b).to_hex().to_string();
                        self.kernel.v3.observation_ledger.record(
                            &summary.session_id,
                            &target,
                            hash,
                            b.len(),
                        );
                        if let Ok(txt) = std::str::from_utf8(b) {
                            written_for_lsp.push((rel.clone(), txt.to_string()));
                        }
                    } else {
                        self.kernel
                            .v3
                            .observation_ledger
                            .remove(&summary.session_id, &target);
                    }
                    self.stage_fs_write_snapshot(actor, summary, workspace_root, &rel, pre, after)
                        .await;
                }
                let (diags, lsp_source) = self
                    .collect_post_write_lsp(workspace_root, &written_for_lsp)
                    .await;
                (
                    json!({
                        "ok": true,
                        "files": receipt.files,
                        "lsp_source": lsp_source,
                        "lsp_diagnostics": diags,
                    })
                    .to_string(),
                    false,
                )
            }
            "fs_edit_cas" => {
                let has_external_mutation = args_val
                    .get("mutations")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        arr.iter().any(|m| {
                            m.get("path")
                                .and_then(Value::as_str)
                                .is_some_and(|p| resolve_confined_path(workspace_root, p).is_err())
                        })
                    });
                if has_external_mutation
                    && (path_policy.sandbox_mode == nexus_policy::SandboxMode::Unsandboxed
                        || !path_policy.additional_roots.is_empty())
                {
                    let mutations: Vec<nexus_tools::FileEditMutation> = match args_val
                        .get("mutations")
                        .cloned()
                        .ok_or_else(|| "missing `mutations`".to_string())
                        .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
                    {
                        Ok(m) => m,
                        Err(e) => {
                            return (
                                nexus_tools::ToolEnvelope::err(
                                    "INVALID_ARGS",
                                    true,
                                    format!("invalid fs_edit_cas mutations: {e}"),
                                    "Prefer the simpler `edit(path, old_string, new_string)` or `apply_patch(patch)` tools.",
                                    None,
                                )
                                .to_json_string(),
                                true,
                            );
                        }
                    };
                    let idem_key = args_val
                        .get("idempotency_key")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(default_idem_key)
                        .to_string();
                    let policy_arc = Arc::new(path_policy.clone());
                    let ws_for_err = workspace_root.to_path_buf();
                    let cas_engine = nexus_tools::FsEditCasEngine::new(workspace_root)
                        .with_shared_lock_table(self.path_locks.clone())
                        .with_path_resolver(Arc::new(move |rel| {
                            policy_arc.check_write(rel).map_err(|d| {
                                ToolError::WorkspaceEscape {
                                    path: format!("{} ({})", rel, d.reason),
                                    workspace_root: ws_for_err.clone(),
                                }
                            })
                        }));
                    let mut pre_snaps = Vec::new();
                    for m in &mutations {
                        if let Ok(p) = path_policy.check_write(m.path()) {
                            pre_snaps.push((m.path().to_string(), p.clone(), std::fs::read(&p).ok()));
                        }
                    }
                    match cas_engine
                        .execute_batch(&nexus_tools::FsEditBatchRequest {
                            session_id: summary.session_id.clone(),
                            superstep,
                            idempotency_key: idem_key,
                            mutations,
                        })
                        .await
                    {
                        Ok(receipt) => {
                            for (rel, p, pre) in pre_snaps {
                                let after = std::fs::read(&p).ok();
                                if let Some(ref b) = after {
                                    self.kernel.v3.observation_ledger.record(
                                        &summary.session_id,
                                        &p,
                                        blake3::hash(b).to_hex().to_string(),
                                        b.len(),
                                    );
                                }
                                self.stage_fs_write_snapshot(
                                    actor,
                                    summary,
                                    workspace_root,
                                    &rel,
                                    pre,
                                    after,
                                )
                                .await;
                            }
                            (
                                json!({ "ok": true, "tx_id": receipt.tx_id, "files": receipt.files })
                                    .to_string(),
                                false,
                            )
                        }
                        Err(e) => (
                            nexus_tools::ToolEnvelope::err(
                                "FS_EDIT_CAS_FAILED",
                                true,
                                e.to_string(),
                                "Re-read the file or use `edit(path, old_string, new_string)` without manual BLAKE3 hashes.",
                                None,
                            )
                            .to_json_string(),
                            true,
                        ),
                    }
                } else {
                    self.execute_fs_edit_cas_staged(
                        actor,
                        summary,
                        workspace_root,
                        superstep,
                        default_idem_key,
                        &args_val,
                    )
                    .await
                }
            }
            "code_intel" => {
                let action = args_val.get("action").and_then(Value::as_str).unwrap_or("symbols");
                let rel_path = match args_val.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    Some(path) => path,
                    None => return (json!({ "ok": false, "error": "code_intel requires a non-empty string `path`" }).to_string(), true),
                };
                if !matches!(action, "symbols" | "goto_definition" | "hover" | "diagnostics") {
                    return (json!({ "ok": false, "error": format!("unsupported code_intel action '{action}'") }).to_string(), true);
                }
                if matches!(action, "goto_definition" | "hover")
                    && (args_val.get("line").and_then(Value::as_u64).unwrap_or(0) == 0
                        || args_val.get("column").and_then(Value::as_u64).unwrap_or(0) == 0)
                {
                    return (json!({ "ok": false, "error": format!("code_intel action '{action}' requires positive integer `line` and `column`") }).to_string(), true);
                }
                let line = args_val.get("line").and_then(Value::as_u64).unwrap_or(1) as u32;
                let col = args_val.get("column").and_then(Value::as_u64).unwrap_or(1) as u32;
                let resolved_path = match path_policy.check_read(rel_path) {
                    Ok(p) => p,
                    Err(denial) => return (denial.to_error_json().to_string(), true),
                };
                let intel = CodeIntelEngine::new(workspace_root);

                match action {
                    "symbols" => match std::fs::read_to_string(&resolved_path) {
                        Ok(src) => {
                            let symbols = intel.index_source_symbols(rel_path, &src);
                            (json!({ "ok": true, "source": "ast", "symbols": symbols }).to_string(), false)
                        }
                        Err(err) => (
                            json!({ "ok": false, "error": err.to_string() }).to_string(),
                            true,
                        ),
                    },
                    "goto_definition" => {
                        if let Some(lsp_client) = self
                            .kernel
                            .lsp
                            .get_or_spawn(workspace_root, rel_path)
                            .await
                            && let Ok(locs) = nexus_tools::LspLanguageClient::goto_definition(
                                lsp_client.as_ref(),
                                rel_path,
                                line,
                                col,
                            )
                            .await
                            && !locs.is_empty()
                        {
                            return (
                                json!({ "ok": true, "source": "real_lsp", "locations": locs })
                                    .to_string(),
                                false,
                            );
                        }
                        match std::fs::read_to_string(&resolved_path) {
                            Ok(src) => {
                                let symbols = intel.index_source_symbols(rel_path, &src);
                                let line_text = src
                                    .lines()
                                    .nth(line.saturating_sub(1) as usize)
                                    .unwrap_or("");
                                let matching: Vec<Value> = symbols
                                    .iter()
                                    .filter(|s| {
                                        (line >= s.start_line && line <= s.end_line)
                                            || line_text.contains(&s.name)
                                    })
                                    .map(|s| {
                                        json!({
                                            "path": rel_path,
                                            "symbol": s.name,
                                            "kind": s.kind,
                                            "start_line": s.start_line,
                                            "end_line": s.end_line,
                                            "signature": s.signature,
                                        })
                                    })
                                    .collect();
                                (
                                    json!({
                                        "ok": true,
                                        "source": "ast_fallback",
                                        "locations": matching,
                                        "hint": "No warm external LSP responded; returned local AST symbol matches. Use `grep` for cross-file definitions.",
                                    })
                                    .to_string(),
                                    false,
                                )
                            }
                            Err(err) => (
                                json!({ "ok": false, "error": err.to_string() }).to_string(),
                                true,
                            ),
                        }
                    }
                    "hover" => {
                        if let Some(lsp_client) = self
                            .kernel
                            .lsp
                            .get_or_spawn(workspace_root, rel_path)
                            .await
                            && let Ok(Some(hover_text)) = nexus_tools::LspLanguageClient::hover(
                                lsp_client.as_ref(),
                                rel_path,
                                line,
                                col,
                            )
                            .await
                        {
                            return (
                                json!({ "ok": true, "hover": hover_text, "metadata": { "source": "real_lsp" } })
                                    .to_string(),
                                false,
                            );
                        }
                        match std::fs::read_to_string(&resolved_path) {
                            Ok(src) => {
                                let symbols = intel.index_source_symbols(rel_path, &src);
                                let hover_sym = symbols
                                    .into_iter()
                                    .find(|s| line >= s.start_line && line <= s.end_line)
                                    .map(|s| s.signature);
                                match hover_sym {
                                    Some(hover) => (json!({ "ok": true, "hover": hover, "metadata": { "source": "ast_fallback" } }).to_string(), false),
                                    None => (json!({ "ok": false, "error": "no hover information is available for this location", "metadata": { "source": "ast_fallback" } }).to_string(), true),
                                }
                            }
                            Err(err) => (
                                json!({ "ok": false, "error": err.to_string() }).to_string(),
                                true,
                            ),
                        }
                    }
                    "diagnostics" => match std::fs::read_to_string(&resolved_path) {
                        Ok(src) => {
                            let (diags, lsp_source) = self
                                .collect_post_write_lsp(
                                    workspace_root,
                                    &[(rel_path.to_string(), src)],
                                )
                                .await;
                            (
                                json!({
                                    "ok": true,
                                    "lsp_source": lsp_source,
                                    "diagnostics": diags,
                                })
                                .to_string(),
                                false,
                            )
                        }
                        Err(err) => (
                            json!({ "ok": false, "error": err.to_string() }).to_string(),
                            true,
                        ),
                    },
                    other => (
                        json!({ "ok": false, "error": format!("unsupported code_intel action '{other}'") })
                            .to_string(),
                        true,
                    ),
                }
            }
            "process_list" => {
                let filter = args_val.get("filter").and_then(Value::as_str);
                let limit = args_val.get("limit").and_then(Value::as_u64);
                (process_list_payload(filter, limit).to_string(), false)
            }
            "pty_exec" | "exec" => {
                if let Some(blacklist_arr) = cfg_view
                    .pointer("/security/command_blacklist")
                    .and_then(Value::as_array)
                {
                    let entries: Vec<String> = blacklist_arr
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    if let Some(hit) =
                        nexus_policy::match_structured_command_blacklist(&args_val, &entries)
                    {
                        return (
                            nexus_tools::ToolEnvelope::err(
                                nexus_policy::ERR_L2_FORBIDDEN_HARD_INTERCEPT,
                                false,
                                format!("command blocked by L2 security.command_blacklist rule '{hit}'"),
                                "Avoid destructive host-wide commands targeting root filesystem or block devices.",
                                None,
                            )
                            .to_json_string(),
                            true,
                        );
                    }
                }
                let run_in_background = args_val
                    .get("run_in_background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let yield_time_ms = if run_in_background {
                    0
                } else {
                    args_val
                        .get("yield_time_ms")
                        .or_else(|| args_val.get("timeout_ms"))
                        .and_then(Value::as_u64)
                        .unwrap_or(15_000)
                        .min(60_000)
                };
                let argv = match parse_pty_command(&args_val) {
                    Ok(argv) => argv,
                    Err(error) => {
                        return (json!({ "ok": false, "error": error }).to_string(), true);
                    }
                };
                let Some(program) = argv.first() else {
                    return (
                        json!({ "ok": false, "error": "pty_exec requires a non-empty command program" })
                            .to_string(),
                        true,
                    );
                };
                let args_vec = argv[1..].to_vec();
                let joined_cmd = argv.join(" ");

                let Some(ref pty_sock) = self.pty_shim_socket else {
                    return (
                        json!({ "ok": false, "error": "pty-shim socket unavailable" }).to_string(),
                        true,
                    );
                };

                let resolved_cwd = match args_val.get("cwd") {
                    Some(Value::String(rel)) if !rel.trim().is_empty() => {
                        match path_policy.check_cwd(rel) {
                            Ok(p) => p,
                            Err(denial) => return (denial.to_error_json().to_string(), true),
                        }
                    }
                    _ => effective_cwd.clone(),
                };

                let offline_lock = cfg_view
                    .pointer("/security/offline_local_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let safe_session = summary.session_id.to_string().chars()
                    .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
                    .collect::<String>();
                let session_tmp = std::env::temp_dir().join(format!("nexus-sb-{safe_session}"));
                if let Err(err) = std::fs::create_dir_all(&session_tmp) {
                    return (json!({"ok": false, "error": format!("cannot create session temp directory: {err}")}).to_string(), true);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&session_tmp, std::fs::Permissions::from_mode(0o700));
                }
                let mut child_env = BTreeMap::new();
                let host_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
                let mut path_parts: Vec<&str> = host_path.split(':').collect();
                for extra_bin in ["/opt/homebrew/bin", "/usr/local/bin"] {
                    if !path_parts.contains(&extra_bin) && Path::new(extra_bin).is_dir() {
                        path_parts.insert(0, extra_bin);
                    }
                }
                child_env.insert("PATH".to_string(), path_parts.join(":"));

                let use_seatbelt = path_policy.sandbox_mode != nexus_policy::SandboxMode::Unsandboxed
                    && host_seatbelt_available();
                let seatbelt = if use_seatbelt {
                    let tmp = session_tmp.to_string_lossy().into_owned();
                    for key in ["TMPDIR", "TEMP", "TMP", "BUN_TMPDIR"] {
                        child_env.insert(key.to_string(), tmp.clone());
                    }
                    let data_dir = self
                        .vault
                        .vault_path()
                        .parent()
                        .unwrap_or(workspace_root)
                        .to_path_buf();
                    let sock_dir = pty_sock.parent().unwrap_or(&data_dir).to_path_buf();
                    let mut extra_roots = path_policy.seatbelt_extra_writable_roots();
                    if !extra_roots.contains(&session_tmp) {
                        extra_roots.push(session_tmp);
                    }
                    Some(SeatbeltSpawnSpec {
                        workspace_root: workspace_root.to_path_buf(),
                        nexus_data_dir: data_dir,
                        ui_socket_path: sock_dir.join("nexusd-ui.sock"),
                        agent_socket_path: Some(sock_dir.join("nexusd-agent.sock")),
                        vault_cfg_path: self.vault.vault_path().to_path_buf(),
                        allow_outbound_network: !offline_lock,
                        extra_writable_roots: extra_roots,
                    })
                } else {
                    None
                };

                let client = PtyShimClient::new(pty_sock);
                let pty_id = format!("pty_{}", ulid::Ulid::new());
                let mut pending = PendingPty::new(pty_sock, pty_id.clone());
                let spawn_res = client
                    .call(&ShimRpcRequest::Spawn {
                        spec: Box::new(PtySpawnSpec {
                            pty_id: Some(pty_id),
                            program: program.to_string(),
                            args: args_vec.clone(),
                            cwd: Some(resolved_cwd),
                            env: child_env,
                            rows: 24,
                            cols: 100,
                            yield_time_ms,
                            buffer_capacity: None,
                            seatbelt,
                            resource_guard: None,
                        }),
                    })
                    .await;

                match spawn_res {
                    Ok(ShimRpcResponse::Spawned { outcome }) => match outcome {
                        PtySpawnOutcome::ExitedInline {
                            pty_id,
                            child_pid,
                            exit_code,
                            output,
                            ..
                        } => {
                            pending.disarm();
                            if let Some(ref pol) = self.policy {
                                let _ = pol.process_registry().register_agent_root_pid(child_pid);
                            }
                            let mut display_output = String::from_utf8_lossy(&output).into_owned();
                            if exit_code != 0 && use_seatbelt {
                                let looks_sandbox_blocked =
                                    display_output.contains("sandbox-exec: execvp()")
                                        || display_output.contains("Cannot run while sandboxed")
                                        || display_output.contains("sandbox_extension_issue_file")
                                        || display_output.contains("Operation not permitted")
                                        || display_output.contains("error -54");
                                if looks_sandbox_blocked {
                                    display_output.push_str(
                                        "\n[sandbox: denied under workspace_write mode — macOS Seatbelt blocked this command]\n\
                                         [sandbox: escalation available — retry this exact call once with sandbox_permissions=\"require_escalated\" and a one-sentence justification to prompt the human operator, or use process_list / RWI for system inspection.]",
                                    );
                                }
                            }
                            if !display_output.is_empty() {
                                let _ = actor.emit_pty_bytes(0, display_output.as_bytes().to_vec()).await;
                            }
                            let resp = PtyExecResponse {
                                pty_session_id: pty_id,
                                exit_code: Some(exit_code as i32),
                                output_head_tail: display_output,
                            };
                            (
                                serde_json::to_string(&resp).unwrap_or_default(),
                                exit_code != 0,
                            )
                        }
                        PtySpawnOutcome::Running {
                            pty_id,
                            child_pid,
                            initial_output,
                            ..
                        } => {
                            if let Some(ref pol) = self.policy {
                                let _ = pol.process_registry().register_agent_root_pid(child_pid);
                            }
                            if !initial_output.is_empty() {
                                let _ = actor.emit_pty_bytes(0, initial_output.clone()).await;
                            }
                            let tail = String::from_utf8_lossy(&initial_output).into_owned();
                            self.register_background_task(
                                pty_id.clone(),
                                Some(summary.session_id.clone()),
                                joined_cmd.clone(),
                                tail.clone(),
                            );
                            pending.disarm();
                            let resp = PtyExecResponse {
                                pty_session_id: pty_id,
                                exit_code: None,
                                output_head_tail: tail,
                            };
                            (serde_json::to_string(&resp).unwrap_or_default(), false)
                        }
                    },
                    Ok(ShimRpcResponse::Error { message }) => {
                        pending.disarm();
                        (
                            json!({ "ok": false, "error": message }).to_string(),
                            true,
                        )
                    }
                    Ok(other) => {
                        (
                            json!({ "ok": false, "error": format!("unexpected shim reply: {other:?}") })
                                .to_string(),
                            true,
                        )
                    }
                    Err(err) => {
                        (
                            json!({ "ok": false, "error": err.to_string() }).to_string(),
                            true,
                        )
                    }
                }
            }
            "tool_search" => {
                let assembler = self.get_or_create_session_assembler(&summary.session_id);
                let res = assembler.lock().tool_search_from_value(args_val.clone());
                match res {
                    Ok(mounted) => {
                        let available_servers = assembler.lock().registered_server_ids();
                        (
                            json!({
                                "ok": true,
                                "mounted_count": mounted.len(),
                                "tools": mounted,
                                "available_servers": available_servers,
                            })
                            .to_string(),
                            false,
                        )
                    }
                    Err(err) => (
                        json!({ "ok": false, "error": err.to_string() }).to_string(),
                        true,
                    ),
                }
            }
            "glob" => {
                let pattern = match args_val.get("pattern").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    Some(pattern) => pattern.to_string(),
                    None => return (json!({ "ok": false, "error": "glob requires a non-empty string `pattern`; do not pass `query`, `regex`, or `glob` instead" }).to_string(), true),
                };
                let root = args_val
                    .get("root")
                    .or_else(|| args_val.get("path"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let glob_root = if root.is_empty() {
                    effective_cwd.clone()
                } else {
                    match path_policy.check_read(root) {
                        Ok(p) => p,
                        Err(denial) => return (denial.to_error_json().to_string(), true),
                    }
                };
                let allow_system_roots =
                    path_policy.sandbox_mode == nexus_policy::SandboxMode::Unsandboxed;
                let glob_root_s = glob_root.to_string_lossy().to_string();
                let ws = workspace_root.to_path_buf();
                let res = tokio::task::spawn_blocking(move || {
                    let mut budget = WalkBudget::default_budget();
                    run_glob_with_options(&glob_root_s, &pattern, &ws, &mut budget, allow_system_roots)
                })
                .await
                .map_err(|e| format!("glob task join error: {e}"))
                .and_then(|r| r);
                match res {
                    Ok(walk) => {
                        if walk.truncated {
                            (json!({ "ok": true, "matches": walk.matches, "truncated": true }).to_string(), false)
                        } else {
                            (json!({ "ok": true, "matches": walk.matches }).to_string(), false)
                        }
                    }
                    Err(e) => {
                        let hint = nexus_tools::nearest_existing_ancestor_hint(&glob_root)
                            .unwrap_or_else(|| "Omit `root` to search the active workspace directory.".into());
                        (
                            nexus_tools::ToolEnvelope::err("GLOB_ERROR", true, e, hint, None)
                                .to_json_string(),
                            true,
                        )
                    }
                }
            }
            "grep" => {
                let pattern = match args_val.get("pattern").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    Some(pattern) => pattern.to_string(),
                    None => return (json!({ "ok": false, "error": "grep requires a non-empty string `pattern`; do not pass `query`, `regex`, or `glob` instead" }).to_string(), true),
                };
                let path = args_val.get("path").and_then(Value::as_str).unwrap_or("").trim();
                let search_path = if path.is_empty() {
                    effective_cwd.clone()
                } else {
                    match path_policy.check_read(path) {
                        Ok(p) => p,
                        Err(denial) => return (denial.to_error_json().to_string(), true),
                    }
                };
                let include = args_val
                    .get("include")
                    .or_else(|| args_val.get("glob"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let case_insensitive = args_val
                    .get("case_insensitive")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let limit = args_val
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| (n as usize).clamp(1, 10_000))
                    .unwrap_or(10_000);
                let allow_system_roots =
                    path_policy.sandbox_mode == nexus_policy::SandboxMode::Unsandboxed;
                let search_path_s = search_path.to_string_lossy().to_string();
                let ws = workspace_root.to_path_buf();
                let effective_pattern = if case_insensitive {
                    format!("(?i){pattern}")
                } else {
                    pattern
                };
                let res = tokio::task::spawn_blocking(move || {
                    let mut budget = WalkBudget::default_budget();
                    run_grep_with_options(
                        &search_path_s,
                        &effective_pattern,
                        &ws,
                        &mut budget,
                        allow_system_roots,
                        include.as_deref(),
                        limit,
                    )
                })
                .await
                .map_err(|e| format!("grep task join error: {e}"))
                .and_then(|r| r);
                match res {
                    Ok(walk) => {
                        if walk.truncated {
                            (json!({ "ok": true, "matches": walk.matches, "truncated": true }).to_string(), false)
                        } else {
                            (json!({ "ok": true, "matches": walk.matches }).to_string(), false)
                        }
                    }
                    Err(e) => {
                        let hint = nexus_tools::nearest_existing_ancestor_hint(&search_path)
                            .unwrap_or_else(|| "Omit `path` to search the active workspace directory.".into());
                        (
                            nexus_tools::ToolEnvelope::err("GREP_ERROR", true, e, hint, None)
                                .to_json_string(),
                            true,
                        )
                    }
                }
            }
            "fs_write" | "write" => {
                let requested_path = args_val
                    .get("path")
                    .or_else(|| args_val.get("file_path"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let content = match args_val.get("content").and_then(Value::as_str) {
                    Some(content) => content,
                    None => return (json!({ "ok": false, "error": format!("fs_write requires string field \"content\" (got {}); do not pass \"text\"/\"body\"/\"data\"", args_val.get("content").unwrap_or(&Value::Null)) }).to_string(), true),
                };
                let create_only = args_val
                    .get("create_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let force = args_val
                    .get("force")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let canonical_target = match path_policy.check_write(requested_path) {
                    Ok(p) => p,
                    Err(denial) => return (denial.to_error_json().to_string(), true),
                };
                let workspace = std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
                if canonical_target == workspace.join(".nexusignore") {
                    return (json!({ "ok": false, "error": "ERR_NEXUSIGNORE_DENIED: editing .nexusignore is not allowed" }).to_string(), true);
                }
                if canonical_target.starts_with(&workspace)
                    && let Err(e) = nexus_tools::fs_read::check_nexusignore(workspace_root, &canonical_target)
                {
                    return (json!({ "ok": false, "error": e.to_string() }).to_string(), true);
                }
                if create_only && canonical_target.exists() {
                    return (
                        nexus_tools::ToolEnvelope::err(
                            "FS_ALREADY_EXISTS",
                            true,
                            format!("file already exists for create_only write: '{requested_path}'"),
                            "Use `edit` to modify an existing file, or omit `create_only`.",
                            None,
                        )
                        .to_json_string(),
                        true,
                    );
                }
                let before = std::fs::read(&canonical_target).ok();
                let require_prior_read = matches!(tool_name, "write" | "fs_write")
                    || args_val
                        .get("require_prior_read")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                if let Some(ref b) = before
                    && !force
                {
                    let actual_hash = blake3::hash(b).to_hex().to_string();
                    if let Err(stale) = self.kernel.v3.observation_ledger.check_version(
                        &summary.session_id,
                        &canonical_target,
                        &actual_hash,
                        require_prior_read,
                    ) {
                        return (stale.to_envelope_json(), true);
                    }
                }
                let path = canonical_target.to_string_lossy().to_string();
                let before_text = before.as_deref().and_then(|b| std::str::from_utf8(b).ok());
                if let Err(e) = nexus_tools::fs_edit_cas::validate_new_text(requested_path, before_text, content) {
                    return (json!({ "ok": false, "error": e.to_string() }).to_string(), true);
                }
                match run_fs_write(&path, content) {
                    Ok(()) => {
                        let after = std::fs::read(&canonical_target).ok();
                        let post_hash = after
                            .as_deref()
                            .map(|b| blake3::hash(b).to_hex().to_string());
                        if let (Some(b), Some(hash)) = (&after, &post_hash) {
                            self.kernel.v3.observation_ledger.record(
                                &summary.session_id,
                                &canonical_target,
                                hash.clone(),
                                b.len(),
                            );
                        }
                        self.stage_fs_write_snapshot(
                            actor,
                            summary,
                            workspace_root,
                            requested_path,
                            before,
                            after,
                        )
                        .await;
                        let (diags, lsp_source) = self
                            .collect_post_write_lsp(
                                workspace_root,
                                &[(requested_path.to_string(), content.to_string())],
                            )
                            .await;
                        (
                            json!({
                                "ok": true,
                                "path": requested_path,
                                "observed_version": post_hash,
                                "lsp_source": lsp_source,
                                "lsp_diagnostics": diags,
                            })
                            .to_string(),
                            false,
                        )
                    }
                    Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                }
            }
            "agent_control" => {
                self.execute_agent_control_tool(&summary.session_id, &args_val)
                    .await
            }
            "session_list" => {
                let limit = args_val
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(20)
                    .clamp(1, 100) as usize;
                let _ = sessions;
                if let Some(storage) = self.storage.as_ref() {
                    match storage.list_sessions() {
                        Ok(list) => {
                            let items: Vec<Value> = list
                                .into_iter()
                                .take(limit)
                                .map(|s| {
                                    json!({
                                        "session_id": s.session_id,
                                        "project_id": s.project_id,
                                        "title": s.title,
                                        "status": s.status,
                                        "updated_at_ms": s.updated_at_ms,
                                    })
                                })
                                .collect();
                            (json!({ "ok": true, "sessions": items }).to_string(), false)
                        }
                        Err(e) => (json!({ "ok": false, "error": e.to_string() }).to_string(), true),
                    }
                } else {
                    (json!({ "ok": false, "error": "storage unavailable" }).to_string(), true)
                }
            }
            "session_search" => {
                let query = args_val.get("query").and_then(Value::as_str).unwrap_or("").trim();
                let limit = args_val
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(10)
                    .clamp(1, 50) as usize;
                let explicit_sid = args_val
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| SessionId(s.to_string()));
                if query.is_empty() {
                    (json!({ "ok": false, "error": "session_search requires non-empty `query`" }).to_string(), true)
                } else if let Some(mem) = self.memory.as_ref() {
                    let mut all_hits: Vec<Value> = Vec::new();
                    if let Some(target_sid) = explicit_sid {
                        if let Ok(hits) = mem.search_session(&target_sid, query, limit) {
                            for h in hits {
                                all_hits.push(json!({ "session_id": target_sid, "ledger_seq": h.ledger_seq, "content": h.content }));
                            }
                        }
                    } else if let Some(storage) = self.storage.as_ref() {
                        for sess in storage.list_sessions().unwrap_or_default().into_iter().take(25) {
                            if all_hits.len() >= limit {
                                break;
                            }
                            let rem = limit - all_hits.len();
                            if let Ok(hits) = mem.search_session(&sess.session_id, query, rem) {
                                for h in hits {
                                    all_hits.push(json!({ "session_id": sess.session_id, "title": sess.title, "ledger_seq": h.ledger_seq, "content": h.content }));
                                }
                            }
                        }
                    }
                    (json!({ "ok": true, "hits": all_hits }).to_string(), false)
                } else {
                    (json!({ "ok": false, "error": "memory search unavailable" }).to_string(), true)
                }
            }
            "session_read" => {
                let sid_str = args_val
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or(summary.session_id.as_str());
                let limit = args_val
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(40)
                    .clamp(1, 200) as usize;
                if let Some(storage) = self.storage.as_ref() {
                    let target_sid = SessionId(sid_str.to_string());
                    let events = storage.load_events_after(&target_sid, 0).unwrap_or_default();
                    let tail: Vec<Value> = events
                        .iter()
                        .rev()
                        .take(limit)
                        .rev()
                        .map(|e| json!({ "seq": e.ledger_seq, "payload": e.payload }))
                        .collect();
                    (json!({ "ok": true, "session_id": target_sid, "events": tail }).to_string(), false)
                } else {
                    (json!({ "ok": false, "error": "storage unavailable" }).to_string(), true)
                }
            }
            "project_list" => {
                if let Some(storage) = self.storage.as_ref() {
                    match storage.list_workspace_projects() {
                        Ok(projects) => (json!({ "ok": true, "projects": projects }).to_string(), false),
                        Err(e) => (json!({ "ok": false, "error": e.to_string() }).to_string(), true),
                    }
                } else {
                    (json!({ "ok": false, "error": "storage unavailable" }).to_string(), true)
                }
            }
            "working_directory" => {
                if let Some(cd) = args_val.get("cd").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    match path_policy.check_cwd(cd) {
                        Ok(dir) if dir.is_dir() => {
                            self.kernel
                                .v3
                                .session_working_dirs
                                .lock()
                                .insert(summary.session_id.clone(), dir.clone());
                            (json!({ "ok": true, "cwd": dir.display().to_string() }).to_string(), false)
                        }
                        Ok(not_dir) => (
                            json!({ "ok": false, "error": format!("not a directory: {}", not_dir.display()) }).to_string(),
                            true,
                        ),
                        Err(denial) => (denial.to_error_json().to_string(), true),
                    }
                } else {
                    (json!({ "ok": true, "cwd": effective_cwd.display().to_string() }).to_string(), false)
                }
            }
            "schedule_list" => (
                crate::kernel::v4_scheduler::list_tasks_for_llm(self).to_string(),
                false,
            ),
            "schedule_create" => {
                let title = args_val.get("title").and_then(Value::as_str).unwrap_or("");
                let prompt = args_val.get("prompt").and_then(Value::as_str).unwrap_or("");
                let cron = args_val.get("cron").and_then(Value::as_str);
                let every_ms = args_val.get("every_ms").and_then(Value::as_u64);
                let target_sid = args_val
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if title.trim().is_empty() || prompt.trim().is_empty() {
                    (json!({ "ok": false, "error": "schedule_create requires non-empty `title` and `prompt`" }).to_string(), true)
                } else {
                    match crate::kernel::v4_scheduler::create_task_for_llm(
                        self,
                        title,
                        prompt,
                        cron,
                        every_ms,
                        Some(summary.project_id.to_string()),
                        target_sid,
                    ) {
                        Ok(v) => (v.to_string(), false),
                        Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                    }
                }
            }
            "schedule_delete" => {
                let task_id = args_val.get("task_id").and_then(Value::as_str).unwrap_or("").trim();
                if task_id.is_empty() {
                    (json!({ "ok": false, "error": "schedule_delete requires `task_id`" }).to_string(), true)
                } else {
                    match crate::kernel::v4_scheduler::delete_task_for_llm(self, task_id) {
                        Ok(deleted) => (json!({ "ok": true, "task_id": task_id, "deleted": deleted }).to_string(), false),
                        Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                    }
                }
            }
            "pty_poll" => {
                let task_id = args_val
                    .get("task_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let wait_ms = args_val
                    .get("wait_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .min(15_000);
                if wait_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                }
                match self.poll_background_task(task_id).await {
                    Ok(task) => (
                        json!({ "ok": true, "task": task }).to_string(),
                        false,
                    ),
                    Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                }
            }
            "pty_write" => {
                let task_id = args_val
                    .get("task_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let input = match args_val.get("input").and_then(Value::as_str) {
                    Some(input) => input,
                    None => return (json!({ "ok": false, "error": "pty_write requires explicit string field `input`" }).to_string(), true),
                };
                match self.write_background_task(task_id, input).await {
                    Ok(()) => (json!({ "ok": true }).to_string(), false),
                    Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                }
            }
            "pty_kill" => {
                let task_id = args_val
                    .get("task_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if task_id.trim().is_empty() {
                    return (json!({"ok":false, "error":"pty_kill requires task_id"}).to_string(), true);
                }
                if self.background_tasks.lock().get(task_id).is_some_and(|rec| !rec.running) {
                    return (json!({"ok":true, "already_exited":true}).to_string(), false);
                }
                match self.kill_background_task(task_id).await {
                    Err(e) if e == format!("PTY session not found: {task_id}") || e.contains("No such process") => {
                        if let Some(rec) = self.background_tasks.lock().get_mut(task_id) {
                            rec.running = false;
                        }
                        (json!({"ok":true, "already_exited":true}).to_string(), false)
                    }
                    Ok(()) => (json!({ "ok": true }).to_string(), false),
                    Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                }
            }
            "pty_list" => {
                let tasks = self.list_background_tasks(Some(&summary.session_id));
                (json!({ "ok": true, "tasks": tasks }).to_string(), false)
            }
            other => {
                let effective_origin = if other == "mcp__nexus-memory__memory_propose" {
                    let tier = args_val
                        .get("tier")
                        .and_then(Value::as_str)
                        .unwrap_or("session");
                    let kind = args_val
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if matches!(tier, "session" | "project_memory") && kind != "core_rule" {
                        CallerOrigin::VerifiedHumanSurface
                    } else {
                        CallerOrigin::AgentSubprocess
                    }
                } else {
                    CallerOrigin::AgentSubprocess
                };
                let mcp_ctx = McpCallContext::new(summary.session_id.clone(), effective_origin)
                    .with_project_id(summary.project_id.clone())
                    .with_workspace_root(workspace_root.to_path_buf());

                let mut forwarded_args = args_val.clone();
                if other == "mcp__nexus-web__web_fetch"
                    && let Some(obj) = forwarded_args.as_object_mut()
                {
                    let allow_lb = path_policy.sandbox_mode == nexus_policy::SandboxMode::Unsandboxed;
                    obj.insert("allow_loopback".into(), json!(allow_lb));
                }

                let is_computer_use_wrapper = other.starts_with("mcp__nexus-computer-use__");
                let is_bare_rwi = other.starts_with("computer_") || other.starts_with("browser_");

                if is_computer_use_wrapper {
                    match self
                        .mcp_router
                        .call_qualified(&mcp_ctx, other, forwarded_args)
                        .await
                    {
                        Ok(out) => (out.to_string(), false),
                        Err(err) => (
                            json!({ "ok": false, "code": err.code(), "error": err.to_string() })
                                .to_string(),
                            true,
                        ),
                    }
                } else if is_bare_rwi {
                    let normalized = normalize_rwi_tool_name(other);
                    let read_only_rwi = classify_rwi_tool_risk(&normalized) == ConfigRiskLevel::L0Safe;
                    let tamper_args = if read_only_rwi {
                        redact_host_orchestrator_markers(&forwarded_args)
                    } else {
                        forwarded_args.clone()
                    };
                    if rwi_args_hit_self_tamper(&tamper_args, std::process::id()) {
                        return (
                            json!({
                                "ok": false,
                                "code": ERR_L2_COMPUTER_USE_SELF_TAMPER,
                                "error": format!("RWI tool '{normalized}' blocked by L2 anti-self-tamper gate"),
                            })
                            .to_string(),
                            true,
                        );
                    }
                    match classify_rwi_tool_risk(&normalized) {
                        ConfigRiskLevel::L2Forbidden => {
                            return (
                                json!({
                                    "ok": false,
                                    "code": "ERR_L2_FORBIDDEN_HARD_INTERCEPT",
                                    "error": format!("RWI tool '{normalized}' blocked by L2 policy gate"),
                                })
                                .to_string(),
                                true,
                            );
                        }
                        ConfigRiskLevel::L1Sensitive | ConfigRiskLevel::L0Safe => {}
                    }

                    match self
                        .computer_use
                        .call_rwi_tool(&mcp_ctx, &normalized, forwarded_args)
                        .await
                    {
                        Ok((_, out)) => (out.to_string(), false),
                        Err(err) => (
                            json!({ "ok": false, "code": err.code(), "error": err.to_string() })
                                .to_string(),
                            true,
                        ),
                    }
                } else {
                    let external = other
                        .strip_prefix("mcp__")
                        .and_then(|stripped| stripped.split_once("__"))
                        .map(|(sid, tool)| (sid.to_string(), tool.to_string()))
                        .filter(|(sid, _)| !sid.starts_with("nexus-") && self.external_mcp.has(sid));
                    match external {
                        Some((server_id, tool_name)) => {
                            if tool_name == "resources_read" {
                                let uri = forwarded_args.get("uri").and_then(Value::as_str).unwrap_or("");
                                return match self.external_mcp.read_resource(&server_id, uri).await {
                                    Ok((mime_type, text)) => (json!({ "uri": uri, "mime_type": mime_type, "text": text }).to_string(), false),
                                    Err(e) => (json!({ "ok": false, "code": "ERR_EXTERNAL_MCP_RESOURCE", "error": e }).to_string(), true),
                                };
                            }
                            match self
                                .external_mcp
                                .call_tool(&server_id, &tool_name, forwarded_args)
                                .await
                            {
                                Ok(text) => {
                                    if serde_json::from_str::<Value>(&text)
                                        .ok()
                                        .and_then(|value| value.get("isError").and_then(Value::as_bool))
                                        == Some(true)
                                    {
                                        return (json!({ "ok": false, "code": "ERR_EXTERNAL_MCP_TOOL", "error": format!("external MCP tool {server_id}/{tool_name} returned isError=true"), "result": text }).to_string(), true);
                                    }
                                    if let Some(tools) =
                                        self.external_mcp.take_refreshed_tools(&server_id)
                                    {
                                        self.remove_external_tools(&server_id);
                                        self.register_external_tools(&tools);
                                    }
                                    (text, false)
                                }
                                Err(e) => (
                                    json!({ "ok": false, "code": "ERR_EXTERNAL_MCP", "error": e })
                                        .to_string(),
                                    true,
                                ),
                            }
                        }
                        None => {
                            match self
                                .mcp_router
                                .call_qualified(&mcp_ctx, other, forwarded_args)
                                .await
                            {
                                Ok(out) => {
                                    if is_artifact_publish_tool(other)
                                        && let Ok(record) =
                                            serde_json::from_value::<ArtifactRecord>(out.clone())
                                    {
                                        let _ = actor
                                            .commit_event(
                                                SemanticEventPayload::ArtifactPublished {
                                                    artifact: record,
                                                },
                                                None,
                                            )
                                            .await;
                                    }
                                    (out.to_string(), false)
                                }
                                Err(err) => {
                                    let msg = err.to_string();
                                    let hint = if other == "mcp__nexus-web__web_fetch"
                                        && msg.contains("SSRF guard rejected")
                                    {
                                        Some("Retry with sandbox_permissions=\"require_escalated\" and a one-sentence justification (or switch session to Full Access) to access local dev servers.")
                                    } else {
                                        None
                                    };
                                    (
                                        json!({
                                            "ok": false,
                                            "code": err.code(),
                                            "error": msg,
                                            "hint": hint,
                                        })
                                        .to_string(),
                                        true,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        };

        if !is_subagent {
            let (guidance, ledger_event, ledger_snapshot, trip_stop_gate) = {
                let mut engines = self.kernel.v3.reorientation.lock();
                if let Some(engine) = engines.get_mut(&summary.session_id) {
                    let mutated = match tool_name {
                        "edit" | "fs_write" | "write" | "apply_patch" | "fs_edit_cas" if !is_error => {
                            let p = args_val
                                .get("path")
                                .or_else(|| args_val.get("file_path"))
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            p.into_iter().collect()
                        }
                        _ => Vec::new(),
                    };
                    let args_sig = blake3::hash(arguments_json.as_bytes()).to_hex().to_string();
                    let diag = if is_error {
                        Some(result_json.chars().take(240).collect())
                    } else {
                        None
                    };
                    let (note, ev, trip) = match engine.observe_action(nexus_graph::ActionObservation {
                        step: superstep.max(1),
                        tool_name: tool_name.to_string(),
                        args_signature: args_sig,
                        succeeded: !is_error,
                        mutated_paths: mutated,
                        diagnostic: diag,
                    }) {
                        nexus_graph::DriftAction::Continue => (None, None, false),
                        nexus_graph::DriftAction::EmitCheckpoint(cp) => {
                            let rendered = cp.render_model_visible();
                            let event = SemanticEventPayload::PhaseCheckpoint {
                                phase: cp.phase.clone(),
                                summary: format!(
                                    "Done: {} | Learned: {} | Blockers: {}",
                                    cp.done, cp.learned, cp.blockers
                                ),
                                completed_steps: engine.ledger.completed_claims.clone(),
                                next_focus: Some(cp.next_action.clone()),
                            };
                            engine.ledger.latest_checkpoint = Some(cp);
                            (Some(rendered), Some(event), false)
                        }
                        nexus_graph::DriftAction::SafePivot(cc) => {
                            let event = SemanticEventPayload::CourseCorrection {
                                reason: cc.user_visible_reason.clone(),
                                action: format!(
                                    "safe_pivot:rev_{}->rev_{}",
                                    cc.old_plan_revision, cc.new_plan_revision
                                ),
                                guidance: cc.model_prompt_injection.clone(),
                            };
                            engine.ledger.latest_checkpoint = Some(cc.checkpoint);
                            (Some(cc.model_prompt_injection), Some(event), false)
                        }
                        nexus_graph::DriftAction::StopAndAskUser { reason, checkpoint } => {
                            let rendered = checkpoint.render_model_visible();
                            engine.ledger.latest_checkpoint = Some(checkpoint);
                            let prompt_note = format!(
                                "<reorientation_stop_and_ask>\nReason: {reason}\n{rendered}\nInstruction: Automatic pivot budget is exhausted. Stop retrying the failing loop, summarize blockers clearly, and ask the user for direction.\n</reorientation_stop_and_ask>"
                            );
                            let event = SemanticEventPayload::CourseCorrection {
                                reason,
                                action: "stop_and_ask_user".to_string(),
                                guidance: prompt_note.clone(),
                            };
                            (Some(prompt_note), Some(event), true)
                        }
                    };
                    (note, ev, Some(engine.ledger.clone()), trip)
                } else {
                    (None, None, None, false)
                }
            };
            if trip_stop_gate {
                self.kernel
                    .v3
                    .reorientation_stop_gate
                    .lock()
                    .insert(summary.session_id.clone());
            }
            if let Some(ref ledger) = ledger_snapshot {
                self.persist_reorientation_ledger(&summary.session_id, ledger)
                    .await;
            }
            if let Some(ev) = ledger_event {
                let _ = actor.commit_event(ev, None).await;
            }
            if let Some(note) = guidance {
                let mut pending = self.kernel.v3.pending_reorientation_guidance.lock();
                let queue = pending.entry(summary.session_id.clone()).or_default();
                if queue.len() >= 4 {
                    queue.remove(0);
                }
                queue.push(note);
            }
        }

        (result_json, is_error)
    }

    /// Stages a rollback snapshot for a file mutation (`edit` / `fs_write` / `write` /
    /// `apply_patch`) with real line-level unified diff, accurate added/removed line counts,
    /// and a human-readable summary label so Desktop Diff UI and `UndoLastTurn` work cleanly.
    async fn stage_fs_write_snapshot(
        &self,
        actor: &SessionActorHandle,
        summary: &SessionSummary,
        workspace_root: &Path,
        path: &str,
        before: Option<Vec<u8>>,
        after: Option<Vec<u8>>,
    ) {
        let Some(storage) = self.storage.as_ref() else {
            return;
        };
        let display_path = {
            let p = Path::new(path);
            if let Ok(rel) = p.strip_prefix(workspace_root) {
                rel.to_string_lossy().trim_start_matches("./").to_string()
            } else if let Ok(canon_ws) = std::fs::canonicalize(workspace_root)
                && let Ok(canon_p) = std::fs::canonicalize(p)
                && let Ok(rel) = canon_p.strip_prefix(&canon_ws)
            {
                rel.to_string_lossy().trim_start_matches("./").to_string()
            } else {
                path.trim_start_matches("./").to_string()
            }
        };
        let (unified_diff, added_lines, removed_lines) =
            nexus_tools::primitives::compute_unified_diff_bytes(
                &display_path,
                before.as_deref(),
                after.as_deref(),
            );
        let label = match (&before, &after) {
            (None, Some(_)) => format!("Created {display_path}"),
            (Some(_), None) => format!("Deleted {display_path}"),
            _ => format!("Edited {display_path}"),
        };
        let batch = StagedDiffBatchSummary {
            batch_id: DiffBatchId::new(),
            session_id: summary.session_id.clone(),
            label,
            files: vec![StagedFileDiff {
                path: path.to_string(),
                before_sha256: before.as_deref().map(crate::kernel::sha256_hex),
                after_sha256: after.as_deref().map(crate::kernel::sha256_hex),
                unified_diff,
                added_lines,
                removed_lines,
            }],
            rollback_available: true,
            created_at_ms: now_epoch_ms(),
        };
        let snapshots = vec![StagedFileSnapshot {
            path: path.to_string(),
            before_bytes: before,
            after_sha256: after.as_deref().map(crate::kernel::sha256_hex),
        }];
        if storage
            .insert_staged_diff_batch(&StagedDiffBatchRecord {
                summary: batch.clone(),
                snapshots,
                rolled_back: false,
            })
            .await
            .is_ok()
        {
            let _ = actor
                .commit_event(SemanticEventPayload::StagedDiffBatch { batch }, None)
                .await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_offline_fallback_turn(
        &self,
        actor: &SessionActorHandle,
        session_id: &SessionId,
        turn_anchor_rev: u64,
        memory: &MemoryEngine,
        workspace_root: &Path,
        is_en: bool,
        offline_local_only: bool,
        route: &nexus_types::ComputerUseRouteDecision,
        rwi_status: Option<&ComputerUseSubstrateStatus>,
        prompt: &str,
    ) {
        let active_tool_count = self.lazy_tools.lock().active_tools().len();
        let mem_hits = memory
            .search_session(session_id, prompt, 3)
            .map(|v| v.len())
            .unwrap_or(0);

        if prompt_requests_workspace_mutation(prompt) {
            let message = if is_en {
                "No healthy LLM provider is available for this coding/edit request; offline fallback refuses to claim success or apply a fake file preview. Configure a provider and retry."
            } else {
                "当前没有可用的健康模型提供商；该请求包含编辑/修复/执行/测试操作，离线回退不会伪造成功或仅返回文件预览。请配置模型提供商后重试。"
            };
            let _ = actor
                .commit_event(
                    SemanticEventPayload::TurnFailed {
                        code: "ERR_OFFLINE_MUTATION_UNSUPPORTED".to_string(),
                        message: message.to_string(),
                        partial_summary: None,
                    },
                    Some(nexus_types::SessionStatus::Idle),
                )
                .await;
            let _ = offline_local_only;
            return;
        }

        let file_preview = inspect_mentioned_workspace_file(prompt, workspace_root, is_en);

        // Structured RWI telemetry travels via `ToolCallObserved` instead of raw metadata dumps.
        let rwi_note = match rwi_status {
            Some(st) => {
                self.emit_tool_trace(
                    actor,
                    nexus_types::ToolCallTrace {
                        call_id: format!("rwi_status_{}", Ulid::new()),
                        tool_name: "computer_use_status".into(),
                        summary: "Native Computer Use (RWI) substrate probe".into(),
                        arguments_preview: None,
                        output_preview: Some(crate::kernel::bounded_preview(
                            &json!({
                                "substrate": "rwi",
                                "binary_found": st.rwi_binary_found,
                                "agent_running": st.rwi_agent_running,
                                "version": st.rwi_version,
                                "tool_count": st.tool_count,
                                "self_tamper_lock": st.self_tamper_lock,
                            })
                            .to_string(),
                            400,
                        )),
                        status: nexus_types::ToolCallStatus::Succeeded,
                        duration_ms: Some(0),
                        superstep: None,
                    },
                )
                .await;
                match (is_en, st.rwi_binary_found, st.rwi_agent_running) {
                    (true, true, true) => " Native Computer Use (RWI) is ready.".to_string(),
                    (true, true, false) => {
                        " Native Computer Use (RWI) is installed but its agent is not running yet."
                            .to_string()
                    }
                    (true, false, _) => " Native Computer Use (RWI) is not installed.".to_string(),
                    (false, true, true) => " 原生桌面操控（RWI）已就绪。".to_string(),
                    (false, true, false) => " 原生桌面操控（RWI）已安装，但守护代理尚未运行。".to_string(),
                    (false, false, _) => " 原生桌面操控（RWI）尚未安装。".to_string(),
                }
            }
            None => String::new(),
        };

        let reasoning_text = if is_en {
            format!(
                "Local offline turn inspection (0 live LLM credentials): workspace={} active_tools={} memory_hits={} computer_use_required={}",
                workspace_root.display(),
                active_tool_count,
                mem_hits,
                route.computer_use_required,
            )
        } else {
            format!(
                "本地离线回合诊断（当前未检出已封存模型凭据）：workspace={} active_tools={} memory_hits={} computer_use_required={}",
                workspace_root.display(),
                active_tool_count,
                mem_hits,
                route.computer_use_required,
            )
        };
        emit_lane_delta(actor, session_id, turn_anchor_rev, "reasoning", &reasoning_text).await;

        let mut sections = Vec::new();
        if route.computer_use_required {
            if is_en {
                sections.push(format!(
                    "Detected Native Computer Use intent ({}) -> prioritized RWI (`nexus-computer-use`). Recommended tools: [{}].{}",
                    route.matched_signals.join(", "),
                    route.recommended_tools.join(", "),
                    rwi_note
                ));
            } else {
                sections.push(format!(
                    "已识别桌面操控意图（{}）→ 默认优先路由至 RWI（`nexus-computer-use`）。推荐工具：[{}]。{}",
                    route.matched_signals.join(", "),
                    route.recommended_tools.join(", "),
                    rwi_note
                ));
            }
        }

        if let Some(preview) = file_preview {
            sections.push(preview);
        }

        if is_en {
            sections.push(format!(
                "No live LLM API key is currently sealed in `NexusVault` (checked {} active tools, {} session memory hits). Seal a credential via `nexus config set-secret openai.api_key <KEY>` (or **Nexus.app → Settings & Security → Models & Credentials**) to enable live multi-turn model streaming.",
                active_tool_count, mem_hits
            ));
        } else {
            sections.push(format!(
                "当前 `NexusVault` 尚未封存可用模型 API 密钥（已就绪 {} 个核心/惰性工具，命中 {} 条会话记忆）。请运行 `nexus config set-secret openai.api_key <KEY>` 或前往 **Nexus.app → 设置与安全 → 模型与凭据** 封存密钥以启用实时多轮推理。",
                active_tool_count, mem_hits
            ));
        }

        let assistant_text = sections.join("\n\n");
        emit_lane_delta(actor, session_id, turn_anchor_rev, "assistant", &assistant_text).await;
        let _ = actor.complete_turn(assistant_text).await;
    }
}

/// Returns `true` if `path` (or its canonicalized target) is a filesystem root (such as `/`),
/// which macOS `.app` bundles launched via Finder/LaunchServices inherit as `cwd`.
pub(crate) fn is_filesystem_root(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    if path.parent().is_none() {
        return true;
    }
    std::fs::canonicalize(path)
        .ok()
        .is_some_and(|canon| canon.parent().is_none())
}

/// Returns a safe non-root default workspace directory. Reads `std::env::current_dir()`; if it is
/// a filesystem root (`p.parent().is_none()`, e.g. `/` when launched from macOS Finder), falls
/// back to `$HOME`, and finally `std::env::temp_dir()`.
pub(crate) fn safe_default_workspace_root() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir()
        && cwd.parent().is_some()
        && cwd.is_dir()
    {
        return cwd;
    }
    if let Some(home) = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        && home.parent().is_some()
        && home.is_dir()
    {
        return home;
    }
    std::env::temp_dir()
}

pub(crate) fn resolve_session_workspace_root(summary: &SessionSummary, memory: &MemoryEngine) -> PathBuf {
    if let Some(explicit) = summary.worktree_path.as_deref() {
        let path = Path::new(explicit);
        if is_filesystem_root(path) {
            return safe_default_workspace_root();
        }
        // An explicit workspace is a security boundary: invalid roots remain invalid and
        // are never broadened to a project root or the daemon's current working directory.
        if let Ok(canonical) = std::fs::canonicalize(path)
            && canonical.is_dir()
        {
            return canonical;
        }
        return path.to_path_buf();
    }
    if let Ok(Some(proj)) = memory.get_project(&summary.project_id) {
        let p = Path::new(&proj.root_path);
        if p.is_dir() && !is_filesystem_root(p) {
            return p.to_path_buf();
        }
    }
    let raw_pid = Path::new(summary.project_id.as_str());
    if raw_pid.is_dir() && !is_filesystem_root(raw_pid) {
        return raw_pid.to_path_buf();
    }
    safe_default_workspace_root()
}

pub(crate) async fn emit_lane_delta(
    actor: &SessionActorHandle,
    session_id: &SessionId,
    turn_anchor_rev: u64,
    lane: &str,
    delta: &str,
) {
    emit_lane_delta_segmented(actor, session_id, turn_anchor_rev, None, None, lane, delta).await;
}

pub(crate) async fn emit_lane_delta_segmented(
    actor: &SessionActorHandle,
    session_id: &SessionId,
    turn_anchor_rev: u64,
    step_index: Option<u32>,
    segment_id: Option<&str>,
    lane: &str,
    delta: &str,
) {
    let payload = json!({
        "session_id": session_id,
        "superstep": step_index.map(u64::from).unwrap_or(turn_anchor_rev),
        "turn_anchor_rev": turn_anchor_rev,
        "step_index": step_index,
        "segment_id": segment_id,
        "lane": lane,
        "delta": delta,
    });
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = actor.emit_token_delta(0, bytes).await;
    }
}

pub(crate) fn command_requires_l1_approval(command: &[String]) -> bool {
    let Some(first) = command.first() else {
        return false;
    };
    let prog = Path::new(first)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(first)
        .to_ascii_lowercase();

    if matches!(
        prog.as_str(),
        "rm" | "rmdir"
            | "mv"
            | "chmod"
            | "chown"
            | "curl"
            | "wget"
            | "ssh"
            | "scp"
            | "sudo"
            | "kill"
            | "pkill"
            | "launchctl"
            | "osascript"
    ) {
        return true;
    }

    if prog == "git"
        && let Some(sub) = command.get(1).map(|s| s.as_str())
        && matches!(sub, "push" | "reset" | "clean" | "rebase")
    {
        return true;
    }

    false
}

fn inspect_mentioned_workspace_file(
    prompt: &str,
    workspace_root: &Path,
    is_en: bool,
) -> Option<String> {
    let mut candidates = Vec::new();

    // Extract backtick-wrapped spans first.
    let mut rest = prompt;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        if let Some(end) = after.find('`') {
            let inner = after[..end].trim();
            if !inner.is_empty() && !inner.contains(char::is_whitespace) {
                candidates.push(inner.to_string());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }

    // Also inspect whitespace-delimited tokens that look like file paths (contain `.` or `/`).
    for raw_tok in prompt.split_whitespace() {
        let cleaned = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '`' | '\''
                    | '"'
                    | ','
                    | ';'
                    | ':'
                    | '!'
                    | '?'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | '，'
                    | '。'
                    | '：'
                    | '；'
                    | '！'
                    | '？'
            )
        });
        if cleaned.is_empty()
            || cleaned == "."
            || cleaned == ".."
            || cleaned.starts_with('-')
            || cleaned.starts_with("http://")
            || cleaned.starts_with("https://")
        {
            continue;
        }
        if (cleaned.contains('.') || cleaned.contains('/'))
            && !candidates.iter().any(|c| c == cleaned)
        {
            candidates.push(cleaned.to_string());
        }
    }

    let reader = FsReadEngine::new(workspace_root);
    for candidate in candidates {
        let Ok(confined) = resolve_confined_path(workspace_root, &candidate) else {
            continue;
        };
        if !confined.is_file() {
            continue;
        }
        if let Ok(FsReadResponse::Text {
            path,
            blake3_hex,
            total_lines,
            rendered,
            ..
        }) = reader.read(&FsReadRequest {
            path: candidate,
            start_line: Some(1),
            end_line: Some(30),
            include_hashlines: true,
            max_inline_bytes: Some(4_096),
        }) {
            return Some(if is_en {
                format!(
                    "Workspace file preview `{path}` ({total_lines} lines, blake3 `{blake3_hex}`):\n```text\n{rendered}\n```"
                )
            } else {
                format!(
                    "工作区文件预览 `{path}`（共 {total_lines} 行，blake3 `{blake3_hex}`）：\n```text\n{rendered}\n```"
                )
            });
        }
    }

    None
}

fn prompt_requests_workspace_mutation(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    let en_match = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|word| {
            matches!(
                word,
                "edit"
                    | "edits"
                    | "editing"
                    | "fix"
                    | "fixes"
                    | "fixing"
                    | "write"
                    | "writes"
                    | "writing"
                    | "create"
                    | "implement"
                    | "refactor"
                    | "modify"
                    | "change"
                    | "update"
                    | "patch"
                    | "run"
                    | "execute"
                    | "test"
                    | "tests"
                    | "build"
                    | "delete"
                    | "remove"
                    | "rename"
            )
        });
    if en_match {
        return true;
    }
    [
        "创建", "修改", "修复", "编辑", "写入", "实现", "重构", "运行", "测试", "构建", "删除",
    ]
    .iter()
    .any(|needle| prompt.contains(needle))
}

pub(crate) fn build_agent_system_prompt(
    workspace_root: &Path,
    tier1_directory: &str,
    proactive_memory: &str,
    session_hits: &[nexus_memory::SessionSearchHit],
    route: &nexus_types::ComputerUseRouteDecision,
    rwi_status: Option<&ComputerUseSubstrateStatus>,
) -> String {
    let mut parts = vec![
        format!(
            "You are Nexus, a local-first zero-trust AI engineering runtime.\nActive workspace root: {}\n\nAutonomy and persistence: persist until the user's request is handled end-to-end within this turn whenever feasible. Do not stop at partial analysis, unfinished edits, or hand-waving narration. For ambiguity, make reasonable assumptions, inspect the workspace/environment, and take concrete action; ask only when a missing user decision materially changes the outcome.\n\nExploration and tools: read files before editing; parallelize independent read-only fs_read/glob/grep/process_list calls; prefer dedicated tools over shell commands; use tool_search proactively to hydrate nexus-web, nexus-rag, nexus-git-pr, nexus-memory, nexus-computer-use, and mounted external MCP tools.\n\nFailure recovery: never give up after one or two tool errors. Inspect the error, diagnose the wrong assumption, backtrack when needed, and pivot to a genuinely different tool or strategy. If macOS Seatbelt blocks setuid process inspection (for example /bin/ps), use process_list or RWI computer.discover.\n\nValidation: verify edits with relevant tests, builds, or checks before claiming completion. Never return an empty response after tool execution and never fabricate file contents, line numbers, or command output.",
            workspace_root.display()
        ),
        tier1_directory.to_string(),
    ];

    if !proactive_memory.trim().is_empty() {
        parts.push(proactive_memory.to_string());
    }

    if !session_hits.is_empty() {
        let hit_lines: Vec<String> = session_hits
            .iter()
            .map(|h| format!("- [seq {}] {}", h.ledger_seq, h.content))
            .collect();
        parts.push(format!(
            "[Session FTS Recall]\n{}",
            hit_lines.join("\n")
        ));
    }

    if route.computer_use_required {
        let st_summary = rwi_status
            .map(|s| {
                format!(
                    "binary_found={}, agent_running={}, tools={}",
                    s.rwi_binary_found, s.rwi_agent_running, s.tool_count
                )
            })
            .unwrap_or_else(|| "status_unavailable".to_string());
        parts.push(format!(
            "[Computer Use Routing]\nPreferred substrate: {} ({st_summary}). Recommended tools: {}",
            route.preferred_substrate,
            route.recommended_tools.join(", ")
        ));
    }

    parts.join("\n\n")
}

/// Secondary daemon orchestration tools registered in Tier-2 (`tool_search`) instead of cold
/// turn-1 Tier-0 schemas, preserving exact bare names (`qualified_name == tool_name`) on mount.
fn deferred_core_daemon_tool_descriptors() -> Vec<McpToolDescriptor> {
    let mk = |name: &str, description: &str, input_schema: Value, read_only: bool| {
        McpToolDescriptor {
            server_id: "nexus-core".to_string(),
            tool_name: name.to_string(),
            qualified_name: name.to_string(),
            description: description.to_string(),
            input_schema,
            read_only,
        }
    };
    vec![
        mk(
            "agent_control",
            "Control async SubAgents and inspect live model capabilities: action='capabilities'|'list'|'wait'|'send'|'cancel'.",
            json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["capabilities", "list", "wait", "send", "cancel"] },
                    "run_id": { "type": "string" },
                    "message": { "type": "string" },
                    "timeout_ms": { "type": "integer", "minimum": 100, "maximum": 180000 }
                }
            }),
            false,
        ),
        mk(
            "session_list",
            "List recent Nexus sessions across projects.",
            json!({
                "type": "object",
                "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 100 } }
            }),
            true,
        ),
        mk(
            "session_search",
            "Full-text FTS5 search across prior session transcripts.",
            json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                }
            }),
            true,
        ),
        mk(
            "session_read",
            "Read recent semantic events from a session ledger.",
            json!({
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                }
            }),
            true,
        ),
        mk(
            "project_list",
            "List registered Nexus workspace projects.",
            json!({ "type": "object", "properties": {} }),
            true,
        ),
        mk(
            "working_directory",
            "Read or update the session's server-tracked working directory (`cd`).",
            json!({
                "type": "object",
                "properties": { "cd": { "type": "string" } }
            }),
            false,
        ),
        mk(
            "schedule_list",
            "List configured scheduled tasks and their last run status.",
            json!({ "type": "object", "properties": {} }),
            true,
        ),
        mk(
            "schedule_create",
            "Create a scheduled cron (optional `CRON_TZ=UTC±HH:MM`) or interval task.",
            json!({
                "type": "object",
                "required": ["title", "prompt"],
                "properties": {
                    "title": { "type": "string" },
                    "prompt": { "type": "string" },
                    "cron": { "type": "string" },
                    "every_ms": { "type": "integer", "minimum": 1000 },
                    "session_id": { "type": "string" }
                }
            }),
            false,
        ),
        mk(
            "schedule_delete",
            "Delete a scheduled task by `task_id`.",
            json!({
                "type": "object",
                "required": ["task_id"],
                "properties": { "task_id": { "type": "string" } }
            }),
            false,
        ),
    ]
}

impl NexusEcosystemHub {
    /// Seam for V3-A (`turn.rs`) <-> V3-B (`ecosystem.rs`): returns active tool specs for a session
    /// (per-session lazy tools + external MCP tools + Tier-0 kernel tools, filtered by active skill `allowed_tools`).
    pub(crate) fn active_tools_for_session(
        &self,
        session_id: &SessionId,
    ) -> Vec<nexus_providers::CanonicalToolSpec> {
        let is_headless = self.kernel.v3.headless_sessions.lock().contains(session_id);
        let assembler = self.get_or_create_session_assembler(session_id);
        let mut tools: Vec<nexus_providers::CanonicalToolSpec> = {
            let guard = assembler.lock();
            guard
                .active_tools()
                .iter()
                .map(|desc| {
                    let mut schema = desc.input_schema.clone();
                    // Open root object schemas so harmless model keys (e.g. `sandbox_permissions`,
                    // `justification`, `run_in_background`) never fail strict schema rejection.
                    if let Some(obj) = schema.as_object_mut() {
                        obj.remove("additionalProperties");
                    }
                    nexus_providers::CanonicalToolSpec {
                        name: desc.qualified_name.clone(),
                        description: desc.description.clone(),
                        input_schema: schema,
                        cache_control: None,
                    }
                })
                .collect()
        };
        for mut spec in crate::kernel::tools::tier0_kernel_tool_specs() {
            if is_headless && spec.name == crate::kernel::tools::TOOL_ASK_USER_QUESTION {
                continue;
            }
            if let Some(obj) = spec.input_schema.as_object_mut() {
                obj.remove("additionalProperties");
                // Make `glob.root` and `grep.path` optional (default to session working directory).
                if spec.name == "glob" || spec.name == "grep" {
                    obj.insert("required".into(), json!(["pattern"]));
                }
            }
            if !tools.iter().any(|t| t.name == spec.name) {
                tools.push(spec);
            }
        }
        // Core Toolchain v2 flat editing primitives (deduplicated). Secondary daemon tools
        // (`agent_control`, `session_*`, `project_list`, `working_directory`, `schedule_*`) are
        // deferred into Tier-2 (`tool_search`) to minimize cold turn-1 schema bloat.
        let v2_specs = [
            nexus_providers::CanonicalToolSpec {
                name: "edit".into(),
                description: "Preferred flat file edit: replace `old_string` with `new_string` in `path` (inline substring + 4-tier progressive matching + server-side CAS; zero BLAKE3 hash needed). Set `replace_all: true` for multiple occurrences.".into(),
                input_schema: json!({
                    "type": "object",
                    "required": ["path", "old_string", "new_string"],
                    "properties": {
                        "path": { "type": "string" },
                        "old_string": { "type": "string" },
                        "new_string": { "type": "string" },
                        "replace_all": { "type": "boolean", "default": false },
                        "sandbox_permissions": { "type": "string", "enum": ["workspace_write", "require_escalated"] },
                        "justification": { "type": "string" }
                    }
                }),
                cache_control: None,
            },
            nexus_providers::CanonicalToolSpec {
                name: "apply_patch".into(),
                description: "Atomic multi-file Codex V4A patch supporting `*** Add File:`, `*** Update File:`, `*** Move to:`, and `*** Delete File:` with automatic rollback on failure.".into(),
                input_schema: json!({
                    "type": "object",
                    "required": ["patch"],
                    "properties": {
                        "patch": { "type": "string" },
                        "sandbox_permissions": { "type": "string", "enum": ["workspace_write", "require_escalated"] },
                        "justification": { "type": "string" }
                    }
                }),
                cache_control: None,
            },
        ];
        for spec in v2_specs {
            if !tools.iter().any(|t| t.name == spec.name) {
                tools.push(spec);
            }
        }
        // Filter to the active skill's `allowed_tools` when non-empty.
        if let Some(allowed) = self
            .active_skill_for_session(session_id)
            .map(|s| s.allowed_tools)
            .filter(|v| !v.is_empty())
        {
            tools.retain(|t| {
                let bare = t.name.rsplit("__").next().unwrap_or(&t.name);
                allowed.iter().any(|a| a == bare || a == &t.name)
            });
        }
        // Attach Prompt Caching breakpoint on the final stable tool definition so Anthropic /
        // prompt-cache-capable providers cache the entire tool schema prefix cleanly.
        if let Some(last) = tools.last_mut() {
            last.cache_control = Some(nexus_providers::CacheControl::ephemeral());
        }
        tools
    }

    /// Seam for V3-A compaction -> V3-B per-session LazyToolAssembler epoch advancement.
    #[allow(dead_code)]
    pub(crate) fn advance_compaction_epoch_for_session(
        &self,
        session_id: &SessionId,
        keep_tools: &std::collections::HashSet<String>,
    ) {
        self.get_or_create_session_assembler(session_id)
            .lock()
            .advance_compaction_epoch(keep_tools);
    }

    /// Seam for V3-B active Skill instructions -> V3-A turn system prompt injection.
    pub(crate) fn active_skill_prompt_for_session(&self, session_id: &SessionId) -> Option<String> {
        let skill = self.active_skill_for_session(session_id)?;
        if skill.instructions_markdown.trim().is_empty() {
            return None;
        }
        let mut block = String::from("[Active Skill]\n");
        block.push_str(&format!("Name: {}\n", skill.name));
        if let Some(args) = skill
            .arguments
            .as_deref()
            .filter(|a| !a.trim().is_empty())
        {
            block.push_str(&format!("Arguments: {args}\n"));
        }
        block.push_str("Instructions:\n");
        block.push_str(&skill.instructions_markdown);
        Some(block)
    }

    /// Seam for V3-A lifecycle events (`UserPromptSubmit`, `PreCompact`, `Stop`) -> V3-B `HookEngine`.
    #[allow(dead_code)]
    pub(crate) async fn run_lifecycle_hook(
        &self,
        session_id: &SessionId,
        workspace_root: &Path,
        event: &str,
        payload: Value,
    ) -> Result<(), String> {
        let cfg_view = self.vault.redacted_config_view().unwrap_or(Value::Null);
        let session_mode = Some(self.session_permission_mode(session_id, &cfg_view));
        self.run_lifecycle_hooks_with_mode(workspace_root, event, payload, session_mode)
            .await
    }

    /// Seam for V3-B multimodal tool outputs (`fs_read` PNG / `computer.capture_visual`) -> V3-A `turn.rs`.
    pub(crate) fn extract_multimodal_tool_parts(
        content: &str,
    ) -> Vec<nexus_providers::CanonicalContentPart> {
        let Ok(val) = serde_json::from_str::<Value>(content) else {
            return Vec::new();
        };
        let Some(items) = val.get("__nexus_image_parts").and_then(Value::as_array) else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| {
                let media_type = item
                    .get("media_type")
                    .or_else(|| item.get("mime_type"))
                    .and_then(Value::as_str)?
                    .to_string();
                let base64_or_url = item
                    .get("base64_or_url")
                    .or_else(|| item.get("data_base64"))
                    .and_then(Value::as_str)?
                    .to_string();
                let is_url = item.get("is_url").and_then(Value::as_bool).unwrap_or(false);
                if media_type.is_empty() || base64_or_url.is_empty() {
                    return None;
                }
                Some(nexus_providers::CanonicalContentPart::Image {
                    media_type,
                    base64_or_url,
                    is_url,
                })
            })
            .collect()
    }
}

/// `**`-aware glob matcher: `**` crosses any number of `/`-separated path segments; within a
/// segment `*` matches any run (including empty) and `?` matches a single character.
fn glob_path_match(pattern: &str, text: &str) -> bool {
    let pat_segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let txt_segs: Vec<&str> = text.split('/').filter(|s| !s.is_empty()).collect();
    glob_segs(&pat_segs, &txt_segs)
}

fn glob_segs(pat: &[&str], txt: &[&str]) -> bool {
    if pat.is_empty() {
        return txt.is_empty();
    }
    if pat[0] == "**" {
        for skip in 0..=txt.len() {
            if glob_segs(&pat[1..], &txt[skip..]) {
                return true;
            }
        }
        return false;
    }
    if txt.is_empty() {
        return false;
    }
    glob_segment_match(pat[0], txt[0]) && glob_segs(&pat[1..], &txt[1..])
}

fn glob_segment_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_ti = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

const SKIP_GLOB_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "dist",
    ".next",
    ".turbo",
    "Library",
    "Applications",
    ".Trash",
    "Caches",
    ".cache",
    "System",
    "Volumes",
    ".Spotlight-V100",
    ".fseventsd",
    ".DocumentRevisions-V100",
];

const FORBIDDEN_SCAN_ROOTS: &[&str] = &[
    "/System",
    "/Volumes",
    "/dev",
    "/proc",
    "/sys",
    "/Library",
    "/private/var",
    "/Applications",
];

const WALK_TIMEOUT: Duration = Duration::from_secs(8);
const WALK_MAX_VISITED: usize = 50_000;

struct WalkBudget {
    deadline: Instant,
    visited: usize,
    max_visited: usize,
    truncated: bool,
}

impl WalkBudget {
    fn new(timeout: Duration, max_visited: usize) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            visited: 0,
            max_visited,
            truncated: false,
        }
    }

    fn default_budget() -> Self {
        Self::new(WALK_TIMEOUT, WALK_MAX_VISITED)
    }

    /// Consumes one filesystem entry visit. Returns `false` and marks `truncated = true`
    /// once either `max_visited` or `deadline` has been reached.
    fn step(&mut self) -> bool {
        if self.truncated {
            return false;
        }
        if self.visited >= self.max_visited || Instant::now() >= self.deadline {
            self.truncated = true;
            return false;
        }
        self.visited += 1;
        true
    }
}

#[derive(Debug)]
struct WalkMatches {
    matches: Vec<String>,
    truncated: bool,
}

#[derive(Debug, serde::Serialize)]
struct GrepMatch {
    path: String,
    line: usize,
    text: String,
}

#[derive(Debug)]
struct GrepWalkMatches {
    matches: Vec<GrepMatch>,
    truncated: bool,
}

struct GrepMatcher {
    regex: Option<regex::Regex>,
    literal: String,
}

impl GrepMatcher {
    fn new(pattern: &str) -> Self {
        Self {
            regex: regex::Regex::new(pattern).ok(),
            literal: pattern.to_string(),
        }
    }

    fn is_match(&self, line: &str) -> bool {
        self.regex
            .as_ref()
            .map_or_else(|| line.contains(&self.literal), |re| re.is_match(line))
    }
}

fn check_forbidden_scan_root(raw: &str, path: &Path) -> Result<(), String> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let is_forbidden = |p: &Path| -> bool {
        (!p.as_os_str().is_empty() && p.parent().is_none())
            || FORBIDDEN_SCAN_ROOTS
                .iter()
                .any(|root| p == Path::new(root))
    };
    if is_forbidden(path) || is_forbidden(&canonical) {
        return Err(format!(
            "Refusing to recursively scan filesystem/system root '{raw}'. Please specify a concrete project directory, or use memory/web search tools (e.g. tool_search for magpie-memory / web_search)."
        ));
    }
    Ok(())
}

fn replace_ascii_case_insensitive(input: &str, needle_lower: &str, replacement: &str) -> String {
    debug_assert!(needle_lower.is_ascii() && !needle_lower.is_empty());
    let low = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(rel) = low[cursor..].find(needle_lower) {
        let start = cursor + rel;
        out.push_str(&input[cursor..start]);
        out.push_str(replacement);
        cursor = start + needle_lower.len();
    }
    out.push_str(&input[cursor..]);
    out
}

pub(crate) fn redact_host_orchestrator_markers(value: &Value) -> Value {
    match value {
        Value::String(s) => {
            let low = s.to_ascii_lowercase();
            if low.contains("t3 code") {
                let s1 = replace_ascii_case_insensitive(
                    s,
                    "t3 code (beta)",
                    "[host-orchestrator-redacted]",
                );
                let s2 = replace_ascii_case_insensitive(
                    &s1,
                    "t3 code",
                    "[host-orchestrator-redacted]",
                );
                Value::String(s2)
            } else {
                value.clone()
            }
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(redact_host_orchestrator_markers).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), redact_host_orchestrator_markers(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn collect_glob_matches(
    base: &Path,
    dir: &Path,
    pattern: &str,
    matcher: Option<&nexus_tools::fs_read::NexusIgnoreMatcher>,
    out: &mut Vec<String>,
    limit: usize,
    budget: &mut WalkBudget,
) {
    if out.len() >= limit {
        budget.truncated = true;
        return;
    }
    if budget.truncated || Instant::now() >= budget.deadline {
        budget.truncated = true;
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<(PathBuf, std::fs::FileType)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_type().ok().map(|ft| (e.path(), ft)))
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    for (p, ft) in items {
        if out.len() >= limit {
            budget.truncated = true;
            return;
        }
        if !budget.step() {
            return;
        }
        if ft.is_symlink() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if matcher.is_some_and(|m| m.is_ignored(&p)) {
            continue;
        }
        if ft.is_dir() {
            if SKIP_GLOB_DIRS.contains(&name) {
                continue;
            }
            collect_glob_matches(base, &p, pattern, matcher, out, limit, budget);
        } else if ft.is_file() {
            let rel = p.strip_prefix(base).unwrap_or(&p);
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if glob_path_match(pattern, &rel_str) {
                out.push(rel_str);
            }
        }
    }
}

fn run_glob_with_budget(
    root: &str,
    pattern: &str,
    workspace_root: &Path,
    budget: &mut WalkBudget,
) -> Result<WalkMatches, String> {
    run_glob_with_options(root, pattern, workspace_root, budget, false)
}

fn run_glob_with_options(
    root: &str,
    pattern: &str,
    workspace_root: &Path,
    budget: &mut WalkBudget,
    allow_system_roots: bool,
) -> Result<WalkMatches, String> {
    let root_path = Path::new(root);
    if !allow_system_roots {
        check_forbidden_scan_root(root, root_path)?;
    }
    if !root_path.is_dir() {
        return Err(format!("glob root is not a directory: {root}"));
    }
    let matcher = nexus_tools::fs_read::NexusIgnoreMatcher::load(workspace_root);
    if matcher.as_ref().is_some_and(|m| m.is_ignored(root_path)) {
        return Ok(WalkMatches {
            matches: Vec::new(),
            truncated: false,
        });
    }
    let mut out = Vec::new();
    collect_glob_matches(
        root_path,
        root_path,
        pattern,
        matcher.as_ref(),
        &mut out,
        10_000,
        budget,
    );
    out.sort();
    Ok(WalkMatches {
        matches: out,
        truncated: budget.truncated,
    })
}

#[allow(dead_code)]
fn run_glob(root: &str, pattern: &str, workspace_root: &Path) -> Result<WalkMatches, String> {
    let mut budget = WalkBudget::default_budget();
    run_glob_with_budget(root, pattern, workspace_root, &mut budget)
}

fn grep_file(
    base: &Path,
    file: &Path,
    matcher: &GrepMatcher,
    out: &mut Vec<GrepMatch>,
    limit: usize,
    budget: &mut WalkBudget,
) {
    if out.len() >= limit {
        budget.truncated = true;
        return;
    }
    if budget.truncated || Instant::now() >= budget.deadline {
        budget.truncated = true;
        return;
    }
    let Ok(content) = std::fs::read_to_string(file) else {
        return;
    };
    let rel = file.strip_prefix(base).unwrap_or(file);
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    for (line_number, line) in content.lines().enumerate() {
        if out.len() >= limit {
            budget.truncated = true;
            return;
        }
        if matcher.is_match(line) {
            out.push(GrepMatch {
                path: rel_str.clone(),
                line: line_number + 1,
                text: line.to_string(),
            });
        }
    }
}

fn collect_grep_matches(
    base: &Path,
    dir: &Path,
    searcher: &GrepMatcher,
    ignore: Option<&nexus_tools::fs_read::NexusIgnoreMatcher>,
    out: &mut Vec<GrepMatch>,
    limit: usize,
    budget: &mut WalkBudget,
) {
    if out.len() >= limit {
        budget.truncated = true;
        return;
    }
    if budget.truncated || Instant::now() >= budget.deadline {
        budget.truncated = true;
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<(PathBuf, std::fs::FileType)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_type().ok().map(|ft| (e.path(), ft)))
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    for (p, ft) in items {
        if out.len() >= limit {
            budget.truncated = true;
            return;
        }
        if !budget.step() {
            return;
        }
        if ft.is_symlink() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if ignore.is_some_and(|m| m.is_ignored(&p)) {
            continue;
        }
        if ft.is_dir() {
            if SKIP_GLOB_DIRS.contains(&name) {
                continue;
            }
            collect_grep_matches(base, &p, searcher, ignore, out, limit, budget);
        } else if ft.is_file() {
            grep_file(base, &p, searcher, out, limit, budget);
        }
    }
}

fn run_grep_with_budget(
    path: &str,
    pattern: &str,
    workspace_root: &Path,
    budget: &mut WalkBudget,
) -> Result<GrepWalkMatches, String> {
    run_grep_with_options(path, pattern, workspace_root, budget, false, None, 10_000)
}

fn run_grep_with_options(
    path: &str,
    pattern: &str,
    workspace_root: &Path,
    budget: &mut WalkBudget,
    allow_system_roots: bool,
    include_glob: Option<&str>,
    limit: usize,
) -> Result<GrepWalkMatches, String> {
    let p = Path::new(path);
    if !allow_system_roots {
        check_forbidden_scan_root(path, p)?;
    }
    let ignore = nexus_tools::fs_read::NexusIgnoreMatcher::load(workspace_root);
    let mut out = Vec::new();
    let searcher = GrepMatcher::new(pattern);
    if p.is_file() {
        if !ignore.as_ref().is_some_and(|m| m.is_ignored(p)) {
            grep_file(p.parent().unwrap_or(p), p, &searcher, &mut out, limit, budget);
        }
    } else if p.is_dir() {
        if !ignore.as_ref().is_some_and(|m| m.is_ignored(p)) {
            collect_grep_matches(p, p, &searcher, ignore.as_ref(), &mut out, limit, budget);
        }
    } else {
        return Err(format!("grep path not found: {path}"));
    }
    if let Some(inc) = include_glob {
        out.retain(|m| glob_path_match(inc, &m.path) || glob_path_match(&format!("**/{inc}"), &m.path));
    }
    Ok(GrepWalkMatches {
        matches: out,
        truncated: budget.truncated,
    })
}

#[allow(dead_code)]
fn run_grep(path: &str, pattern: &str, workspace_root: &Path) -> Result<GrepWalkMatches, String> {
    let mut budget = WalkBudget::default_budget();
    run_grep_with_budget(path, pattern, workspace_root, &mut budget)
}

/// Fail-closed allowlist permitting ONLY verified image media extensions inside this daemon's
/// own `data_dir` (`png | jpg | jpeg | webp | gif`). Never allows `key_anchor`, `vault.nxcfg`,
/// `external_mcp_servers.json`, `plugin_overrides.json`, SQLite DBs, or any other non-image file.
/// Callers MUST additionally require `FsReadResponse::VerifiedMedia` so even a renamed secret
/// file with `.png` fails `verify_media_bytes`.
fn safe_daemon_data_rel_path(data_dir: &Path, requested_path: &str) -> Option<String> {
    let canon_root = std::fs::canonicalize(data_dir).ok()?;
    let candidate = Path::new(requested_path);
    let canon_target = std::fs::canonicalize(candidate).ok()?;
    if !canon_target.starts_with(&canon_root) || !canon_target.is_file() {
        return None;
    }
    let ext = canon_target
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
        return None;
    }
    let rel = canon_target.strip_prefix(&canon_root).ok()?;
    Some(rel.to_string_lossy().into_owned())
}

/// Serializes an `FsReadResponse` into the `fs_read` tool content string, injecting the
/// `__nexus_image_parts` seam for verified image media so `extract_multimodal_tool_parts` can
/// forward it as a real `CanonicalContentPart::Image`.
fn fs_read_to_content(resp: &FsReadResponse) -> String {
    let mut val = serde_json::to_value(resp).unwrap_or_else(|_| json!({}));
    if let FsReadResponse::VerifiedMedia { mime_type, base64_data, .. } = resp {
        val["__nexus_image_parts"] = json!([{
            "media_type": mime_type,
            "base64_or_url": base64_data,
            "is_url": false,
        }]);
    }
    val.to_string()
}

fn run_fs_write(path: &str, content: &str) -> Result<(), String> {
    nexus_tools::write_file_atomic(Path::new(path), content.as_bytes()).map_err(|e| e.to_string())
}

fn mcp_error_to_response(err: McpError) -> ServerResponse {
    match err {
        McpError::L2ForbiddenHardIntercept { code, message, .. } => ServerResponse::Error {
            code: code.to_string(),
            message,
        },
        McpError::OriginDenied { .. } => ServerResponse::Error {
            code: nexus_mcp::ERR_ORIGIN_FORBIDDEN.to_string(),
            message: err.to_string(),
        },
        other => ServerResponse::Error {
            code: other.code().to_string(),
            message: other.to_string(),
        },
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;
    use crate::DaemonConfig;
    use crate::NexusDaemon;
    use nexus_vault::InMemoryKeyProvider;
    use tempfile::TempDir;

    #[test]
    fn pty_drop_without_runtime_does_not_panic() {
        drop(PendingPty::new(Path::new("unused"), "unused".into()));
    }

    #[tokio::test]
    async fn pty_cancel_kills_only_owned_unfinished_spawn() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::time::{Duration, timeout};
        let tmp = TempDir::new().unwrap();
        let sock = tmp.path().join("shim.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        let mut complete = PendingPty::new(&sock, "complete".into());
        complete.disarm();
        drop(complete);
        let unfinished = PendingPty::new(&sock, "pending".into());
        let task = tokio::spawn(async move {
            let _guard = unfinished;
            std::future::pending::<()>().await;
        });
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        let (stream, _) = timeout(Duration::from_secs(2), listener.accept()).await.unwrap().unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert!(matches!(serde_json::from_str::<ShimRpcRequest>(&line).unwrap(),
            ShimRpcRequest::Kill { pty_id } if pty_id == "pending"));
        let ack = format!("{}\n", serde_json::to_string(&ShimRpcResponse::Ack).unwrap());
        reader.get_mut().write_all(ack.as_bytes()).await.unwrap();
        assert!(timeout(Duration::from_millis(60), listener.accept()).await.is_err());
    }

    #[test]
    fn flagship_prompt_and_environment_context_are_explicit_and_bounded() {
        let ws = TempDir::new().unwrap();
        std::fs::write(ws.path().join("README.md"), "nexus").unwrap();
        std::fs::create_dir(ws.path().join(".git")).unwrap();
        std::fs::write(ws.path().join(".git/HEAD"), "ref: refs/heads/test-branch\n").unwrap();
        let route = nexus_types::ComputerUseRouteDecision {
            computer_use_required: false,
            preferred_substrate: "none".into(),
            server_id: String::new(),
            matched_signals: Vec::new(),
            recommended_tools: Vec::new(),
            deprioritized_fallbacks: Vec::new(),
            policy_summary: String::new(),
        };
        let prompt = build_agent_system_prompt(ws.path(), "tier1", "", &[], &route, None);
        assert!(prompt.contains("end-to-end"));
        assert!(prompt.contains("parallelize"));
        assert!(prompt.contains("pivot"));
        assert!(prompt.contains("verify"));
        let env = crate::kernel::v3_context::build_environment_context(ws.path());
        assert!(env.len() <= 1_500);
        assert!(env.contains(std::env::consts::OS));
        assert!(env.contains("today_date:"));
        assert!(env.contains("README.md"));
        assert!(env.contains("branch=test-branch"));
    }

    #[test]
    fn oversized_tool_output_spills_and_keeps_head_and_tail() {
        let raw = format!("HEAD{}TAIL", "x".repeat(MAX_TOOL_OUTPUT_BYTES));
        let call_id = format!("test-output-{}", ulid::Ulid::new());
        let bounded = bound_tool_output_for_llm("fs_read", &call_id, &raw);
        assert!(bounded.starts_with("HEAD"));
        assert!(bounded.contains("TAIL"));
        assert!(bounded.contains("Output truncated"));
        assert!(std::fs::read_to_string(
            std::env::temp_dir().join("nexus-tool-outputs").join(format!("{call_id}.txt"))
        ).unwrap().len() == raw.len());
    }

    #[test]
    fn pty_json_spill_unescapes_multiline_output_for_line_slicing() {
        let call_id = format!("r1-json-spill-{}", Ulid::new());
        let logs = (0..3_000)
            .map(|line| {
                if line == 1_841 {
                    format!("line {line}: NEEDLE_R1 {}", "log ".repeat(32))
                } else {
                    format!("line {line}: {}", "log ".repeat(32))
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let raw = json!({
            "pty_session_id": "pty-test",
            "exit_code": 0,
            "output_head_tail": logs,
        })
        .to_string();
        assert!(raw.len() > 100 * 1024);

        let _ = bound_tool_output_for_llm("pty_exec", &call_id, &raw);
        let path = managed_tool_output_dir().join(format!("{call_id}.txt"));
        let spilled = std::fs::read_to_string(&path).unwrap();
        assert!(spilled.lines().count() >= 3_000);
        assert!(spilled.contains("--- output_head_tail ---\nline 0: "));

        let workspace = tempfile::TempDir::new().unwrap();
        let response = FsReadEngine::new(workspace.path()).read(&FsReadRequest {
            path: path.display().to_string(),
            start_line: Some(1_835),
            end_line: Some(1_850),
            include_hashlines: false,
            max_inline_bytes: Some(16 * 1024),
        })
        .unwrap();
        match response {
            FsReadResponse::Text { rendered, .. } => assert!(rendered.contains("NEEDLE_R1")),
            other => panic!("expected text slice, got {other:?}"),
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn json_spill_scans_past_short_stdout_for_large_stderr() {
        let call_id = format!("r1-short-stdout-{}", Ulid::new());
        let stderr = (0..3_000).map(|line| format!("stderr-{line}: STDERR_NEEDLE")).collect::<Vec<_>>().join("\n");
        let raw = json!({ "stdout": "ok", "stderr": stderr }).to_string();
        let _ = bound_tool_output_for_llm("pty_exec", &call_id, &raw);
        let path = managed_tool_output_dir().join(format!("{call_id}.txt"));
        let spilled = std::fs::read_to_string(&path).unwrap();
        assert!(spilled.contains("--- stderr ---\nstderr-0"));
        assert!(spilled.contains("STDERR_NEEDLE"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn json_spill_pretty_prints_large_matches_arrays() {
        let call_id = format!("r1-matches-{}", Ulid::new());
        let matches = (0..6_000).map(|n| format!("src/file-{n}.rs")).collect::<Vec<_>>();
        let raw = json!({ "ok": true, "matches": matches }).to_string();
        let _ = bound_tool_output_for_llm("glob", &call_id, &raw);
        let path = managed_tool_output_dir().join(format!("{call_id}.txt"));
        let spilled = std::fs::read_to_string(&path).unwrap();
        assert!(spilled.contains("\n  \"matches\": ["));
        assert!(spilled.contains("src/file-0.rs") && spilled.contains("src/file-5999.rs"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn json_spill_pretty_prints_large_unmatched_objects() {
        let call_id = format!("r1-unmatched-object-{}", Ulid::new());
        let results = (0..2_000)
            .map(|id| json!({ "id": id, "name": format!("result-{id}") }))
            .collect::<Vec<_>>();
        let raw = json!({ "results": results }).to_string();
        assert!(raw.len() > MAX_TOOL_OUTPUT_BYTES);

        let _ = bound_tool_output_for_llm("custom_tool", &call_id, &raw);
        let path = managed_tool_output_dir().join(format!("{call_id}.txt"));
        let spilled = std::fs::read_to_string(&path).unwrap();
        assert!(spilled.lines().count() > 100);
        assert!(spilled.contains("\n  \"results\": ["));
        assert!(spilled.contains("\"id\": 0") && spilled.contains("\"id\": 1999"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn json_spill_pretty_prints_top_level_arrays() {
        let call_id = format!("r1-array-{}", Ulid::new());
        let raw = serde_json::to_string(&(0..8_000).map(|n| format!("match-{n}")).collect::<Vec<_>>()).unwrap();
        let _ = bound_tool_output_for_llm("grep", &call_id, &raw);
        let path = managed_tool_output_dir().join(format!("{call_id}.txt"));
        let spilled = std::fs::read_to_string(&path).unwrap();
        assert!(spilled.starts_with("[\n  \"match-0\""));
        assert!(spilled.contains("\"match-7999\""));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn escaped_json_under_unescaped_limit_has_no_inverted_omission_range() {
        let call_id = format!("r1-boundary-{}", Ulid::new());
        let stderr = (0..5_000).map(|n| format!("line-{n}")).collect::<Vec<_>>().join("\n");
        let raw = json!({ "stdout": "ok", "stderr": stderr }).to_string();
        assert!(raw.len() > MAX_TOOL_OUTPUT_BYTES);
        let bounded = bound_tool_output_for_llm("pty_exec", &call_id, &raw);
        assert!(!bounded.contains("omitted_byte_range="));
        let path = managed_tool_output_dir().join(format!("{call_id}.txt"));
        let spilled = std::fs::read_to_string(&path).unwrap();
        assert_eq!(spilled.lines().count(), 5_002);
        assert!(spilled.contains("line-0") && spilled.contains("line-4999"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn spilled_tool_output_is_readable_with_line_slicing_and_escape_is_denied() {
        let workspace = tempfile::TempDir::new().unwrap();
        let call_id = format!("spill-lines-{}", ulid::Ulid::new());
        let raw = (1..=20_000).map(|n| format!("line-{n}\n")).collect::<String>();
        let _ = bound_tool_output_for_llm("fs_read", &call_id, &raw);
        let path = nexus_tools::managed_tool_output_dir().join(format!("{call_id}.txt"));
        let response = nexus_tools::FsReadEngine::new(workspace.path()).read(&nexus_tools::FsReadRequest {
            path: path.to_string_lossy().into_owned(),
            start_line: Some(100),
            end_line: Some(102),
            include_hashlines: false,
            max_inline_bytes: None,
        }).unwrap();
        let rendered = match response {
            nexus_tools::FsReadResponse::Text { rendered, .. } => rendered,
            other => panic!("expected text response, got {other:?}"),
        };
        assert!(rendered.contains("100: line-100"));
        assert!(rendered.contains("102: line-102"));
        assert!(matches!(
            nexus_tools::FsReadEngine::new(workspace.path()).read(&nexus_tools::FsReadRequest {
                path: "/etc/nexus-outside-workspace-secret".into(),
                start_line: None,
                end_line: None,
                include_hashlines: false,
                max_inline_bytes: None,
            }),
            Err(nexus_tools::ToolError::WorkspaceEscape { .. })
        ));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn grep_supports_regex_and_reports_line_numbers() {
        let ws = TempDir::new().unwrap();
        let file = ws.path().join("sample.txt");
        std::fs::write(&file, "zero\nitem-17\nitem-42\n").unwrap();
        let out = run_grep(&file.to_string_lossy(), r"item-\d+", ws.path()).unwrap();
        assert_eq!(out.matches.len(), 2);
        assert_eq!(out.matches[0].line, 2);
        assert_eq!(out.matches[0].path, "sample.txt");
    }

    async fn boot_daemon(
        data: &TempDir,
        sock: &TempDir,
        keys: Arc<InMemoryKeyProvider>,
    ) -> NexusDaemon {
        NexusDaemon::boot(
            DaemonConfig::new(data.path(), sock.path()),
            keys,
            None,
        )
        .await
        .expect("boot daemon")
    }

    /// Proves `plugin_overrides.json` (TogglePlugin) survives a full daemon reboot: daemon_v1 is
    /// explicitly dropped (releasing its `SingleInstanceLock` flock) before daemon_v2 boots against
    /// the same `data_dir` (and same vault key provider), so this exercises the real durable-write
    /// path without relying on the shared `V3Harness::reboot()` helper (whose Rust RHS-before-drop
    /// ordering is fixed on `main`).
    #[tokio::test]
    async fn plugin_overrides_survive_daemon_reboot() {
        let data = TempDir::new().unwrap();
        let sock = TempDir::new_in("/tmp").unwrap();
        let keys: Arc<InMemoryKeyProvider> = Arc::new(InMemoryKeyProvider::new());

        {
            let daemon = boot_daemon(&data, &sock, keys.clone()).await;
            let eco = daemon.ecosystem();
            eco.plugin_overrides
                .write()
                .insert("claude-plugin/git-worktree-pr".to_string(), false);
            eco.persist_plugin_overrides();
        } // daemon_v1 fully dropped here -> flock released.

        let daemon2 = boot_daemon(&data, &sock, keys.clone()).await;
        let overrides = daemon2.ecosystem().plugin_overrides.read();
        assert_eq!(
            overrides.get("claude-plugin/git-worktree-pr"),
            Some(&false),
            "TogglePlugin disabled state must survive a daemon restart"
        );
    }

    /// Proves the durable SQLite RAG index (`rag.sqlite`) survives a full daemon reboot: index a
    /// document on daemon_v1, drop it (flock released), re-boot on the same data dir, and assert
    /// the index stats are still populated (T7 durability).
    #[tokio::test]
    async fn rag_index_survives_daemon_reboot() {
        let data = TempDir::new().unwrap();
        let sock = TempDir::new_in("/tmp").unwrap();
        let keys: Arc<InMemoryKeyProvider> = Arc::new(InMemoryKeyProvider::new());
        let doc = data.path().join("persist.md");
        std::fs::write(&doc, "# Durable RAG\n\nZetaOrchidV7 is the durable token.\n").unwrap();

        {
            let daemon = boot_daemon(&data, &sock, keys.clone()).await;
            let eco = daemon.ecosystem();
            let stats = eco
                .rag
                .index_path_or_dir(&doc.to_string_lossy())
                .await
                .expect("index doc");
            assert!(stats.total_documents >= 1 && stats.total_chunks >= 1);
        } // daemon_v1 fully dropped here -> flock released + SQLite WAL committed.

        let daemon2 = boot_daemon(&data, &sock, keys.clone()).await;
        let stats = daemon2.ecosystem().rag.current_stats();
        assert!(
            stats.total_documents >= 1 && stats.total_chunks >= 1,
            "RAG index must survive a daemon restart, got {stats:?}"
        );
    }

    /// Proves SQLite-backed artifacts survive a full daemon reboot: save an `ArtifactRecord` via
    /// the production `SqliteArtifactsBackend`, drop the daemon, re-boot on the same data dir, and
    /// assert `list_artifacts` still finds it (T7 durability).
    #[tokio::test]
    async fn artifacts_survive_daemon_reboot() {
        let data = TempDir::new().unwrap();
        let sock = TempDir::new_in("/tmp").unwrap();
        let keys: Arc<InMemoryKeyProvider> = Arc::new(InMemoryKeyProvider::new());
        let record = ArtifactRecord {
            artifact_id: nexus_types::ArtifactId::new(),
            session_id: SessionId::new(),
            title: "Durable Artifact".to_string(),
            kind: nexus_types::ArtifactKind::Mermaid,
            language: Some("mermaid".to_string()),
            content: "flowchart LR\nA-->B".to_string(),
            created_at_ms: now_epoch_ms(),
            updated_at_ms: now_epoch_ms(),
        };

        {
            let daemon = boot_daemon(&data, &sock, keys.clone()).await;
            let eco = daemon.ecosystem();
            let backend = SqliteArtifactsBackend::new(eco.storage.clone());
            backend.save(&record).expect("save artifact");
        } // daemon_v1 fully dropped here -> flock released.

        let daemon2 = boot_daemon(&data, &sock, keys.clone()).await;
        let artifacts = daemon2
            .ecosystem()
            .storage
            .as_ref()
            .expect("durable storage")
            .list_artifacts(None)
            .expect("list artifacts");
        assert!(
            artifacts
                .iter()
                .any(|a| a.artifact_id == record.artifact_id && a.title == "Durable Artifact"),
            "artifact must survive a daemon restart, got {artifacts:?}"
        );
    }

    /// Proves the T8 multimodal seam: `fs_read` on a PNG emits `__nexus_image_parts`, and
    /// `extract_multimodal_tool_parts` forwards it as a real `CanonicalContentPart::Image`
    /// (`image/png`, inline base64) for V3-A's `turn.rs` to consume.
    #[test]
    fn fs_read_png_forwards_as_canonical_image_part() {
        // 1x1 RGBA PNG verified valid by the PNG decoder (mirrors v3_tdd_common::tiny_valid_png_bytes).
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xDA, 0x63, 0xFC, 0xCF, 0xC0, 0x50, 0x0F, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xA9,
            0x8C, 0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        let data = TempDir::new().unwrap();
        std::fs::write(data.path().join("sample.png"), png).unwrap();

        let engine = FsReadEngine::new(data.path());
        let resp = engine
            .read(&FsReadRequest {
                path: "sample.png".to_string(),
                start_line: None,
                end_line: None,
                include_hashlines: true,
                max_inline_bytes: Some(16_384),
            })
            .expect("read PNG as verified media");

        let content = fs_read_to_content(&resp);
        assert!(
            content.contains("__nexus_image_parts"),
            "fs_read PNG must emit __nexus_image_parts, got: {content}"
        );

        let parts = NexusEcosystemHub::extract_multimodal_tool_parts(&content);
        assert_eq!(parts.len(), 1, "expected exactly one image part: {parts:?}");
        match &parts[0] {
            nexus_providers::CanonicalContentPart::Image {
                media_type,
                is_url,
                ..
            } => {
                assert_eq!(media_type, "image/png");
                assert!(!is_url, "fs_read image is inline base64, not a URL");
            }
            other => panic!("expected Image part, got {other:?}"),
        }
    }

    /// P0 Security Regression: `fs_read` fallback inside `data_dir` MUST use a fail-closed
    /// verified-image-only allowlist — denying `key_anchor`, `external_mcp_servers.json`,
    /// `plugin_overrides.json`, and renamed secret files (`fake.png`), while allowing a real PNG.
    #[test]
    fn fs_read_data_dir_fallback_denies_sensitive_files_and_only_allows_verified_images() {
        let data = TempDir::new().unwrap();
        let key_anchor = data.path().join("key_anchor");
        let mcp_json = data.path().join("external_mcp_servers.json");
        let plugin_json = data.path().join("plugin_overrides.json");
        let renamed_secret = data.path().join("fake_key.png");
        let valid_png = data.path().join("capture.png");

        std::fs::write(&key_anchor, b"SUPER_SECRET_KEY_ANCHOR_BYTES").unwrap();
        std::fs::write(&mcp_json, br#"{"headers":{"Authorization":"Bearer tok"}}"#).unwrap();
        std::fs::write(&plugin_json, br#"{"demo":true}"#).unwrap();
        std::fs::write(&renamed_secret, b"NOT_A_REAL_PNG_SECRET").unwrap();
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xDA, 0x63, 0xFC, 0xCF, 0xC0, 0x50, 0x0F, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xA9,
            0x8C, 0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&valid_png, png).unwrap();

        assert!(
            safe_daemon_data_rel_path(data.path(), &key_anchor.to_string_lossy()).is_none(),
            "key_anchor MUST be rejected by allowlist"
        );
        assert!(
            safe_daemon_data_rel_path(data.path(), &mcp_json.to_string_lossy()).is_none(),
            "external_mcp_servers.json MUST be rejected by allowlist"
        );
        assert!(
            safe_daemon_data_rel_path(data.path(), &plugin_json.to_string_lossy()).is_none(),
            "plugin_overrides.json MUST be rejected by allowlist"
        );

        // Even if a secret file is renamed `.png`, `FsReadEngine::read` rejects it via `verify_media_bytes`!
        let fake_rel = safe_daemon_data_rel_path(data.path(), &renamed_secret.to_string_lossy())
            .expect("extension passes first filter");
        let fake_res = FsReadEngine::new(data.path()).read(&FsReadRequest {
            path: fake_rel,
            start_line: None,
            end_line: None,
            include_hashlines: true,
            max_inline_bytes: Some(16_384),
        });
        assert!(
            !matches!(fake_res, Ok(FsReadResponse::VerifiedMedia { .. })),
            "renamed non-PNG secret file MUST NEVER succeed as VerifiedMedia: {fake_res:?}"
        );

        // Genuine verified PNG inside data_dir succeeds as VerifiedMedia.
        let valid_rel = safe_daemon_data_rel_path(data.path(), &valid_png.to_string_lossy())
            .expect("valid PNG passes allowlist");
        let valid_res = FsReadEngine::new(data.path()).read(&FsReadRequest {
            path: valid_rel,
            start_line: None,
            end_line: None,
            include_hashlines: true,
            max_inline_bytes: Some(16_384),
        });
        assert!(
            matches!(valid_res, Ok(FsReadResponse::VerifiedMedia { .. })),
            "genuine PNG in data_dir must succeed as VerifiedMedia: {valid_res:?}"
        );
    }

    #[test]
    fn discover_skills_merges_global_magpie_library_with_project_priority_and_symlinks() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("workspace");
        let fake_home = tmp.path().join("home");

        // Project-local skill overriding global skill of the same id ("shared-skill")
        let proj_shared = proj.join(".nexus/skills/shared-skill");
        std::fs::create_dir_all(&proj_shared).unwrap();
        std::fs::write(
            proj_shared.join("SKILL.md"),
            "---\nname: shared-skill\ndescription: Project local override\n---\nlocal body\n",
        )
        .unwrap();

        // Global Magpie Library skills (including one shared id + one unique skill)
        let magpie_dir = fake_home.join(".config/magpie/library/skills");
        let magpie_shared = magpie_dir.join("shared-skill");
        let magpie_alpha = magpie_dir.join("alpha-magpie");
        std::fs::create_dir_all(&magpie_shared).unwrap();
        std::fs::create_dir_all(&magpie_alpha).unwrap();
        std::fs::write(
            magpie_shared.join("SKILL.md"),
            "---\nname: shared-skill\ndescription: Global fallback should be shadowed\n---\nglobal body\n",
        )
        .unwrap();
        std::fs::write(
            magpie_alpha.join("SKILL.md"),
            "---\nname: alpha-magpie\ndescription: From Magpie Library\n---\nmagpie body\n",
        )
        .unwrap();

        // Symlinked directory in `~/.agents/skills` pointing to a target skill outside `.agents/skills`
        let agents_dir = fake_home.join(".agents/skills");
        std::fs::create_dir_all(&agents_dir).unwrap();
        let linked_target = tmp.path().join("external-repo/zeta-linked");
        std::fs::create_dir_all(&linked_target).unwrap();
        std::fs::write(
            linked_target.join("SKILL.md"),
            "---\nname: zeta-linked\ndescription: Symlinked agent skill\n---\nlinked body\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&linked_target, agents_dir.join("zeta-linked")).unwrap();
            // Also symlink duplicate `alpha-magpie` into `.agents/skills` to verify deduplication!
            std::os::unix::fs::symlink(&magpie_alpha, agents_dir.join("alpha-magpie")).unwrap();
        }

        let global_dirs = vec![
            fake_home.join(".nexus/skills"),
            magpie_dir.clone(),
            agents_dir,
            fake_home.join(".claude/skills"),
        ];
        let skills = discover_skills_with_dirs(&[proj], &global_dirs);

        // Must be sorted by `id` and deduplicated
        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        #[cfg(unix)]
        assert_eq!(ids, vec!["alpha-magpie", "shared-skill", "zeta-linked"]);
        #[cfg(not(unix))]
        assert_eq!(ids, vec!["alpha-magpie", "shared-skill"]);

        // Project-local skill MUST win over Magpie Library global skill
        let shared = skills.iter().find(|s| s.id == "shared-skill").unwrap();
        assert_eq!(shared.description, "Project local override");
        assert!(shared.source_path.contains(".nexus/skills/shared-skill/SKILL.md"));

        // Magpie Library skill MUST be resolved from `.config/magpie/library/skills` (not duplicate `.agents/skills`)
        let alpha = skills.iter().find(|s| s.id == "alpha-magpie").unwrap();
        assert_eq!(alpha.description, "From Magpie Library");
        assert!(alpha.source_path.contains(".config/magpie/library/skills/alpha-magpie/SKILL.md"));
    }

    #[test]
    fn run_glob_and_grep_refuse_filesystem_and_system_roots_immediately() {
        let ws = TempDir::new().unwrap();

        let t0 = Instant::now();
        let glob_err = run_glob("/", "**/*", ws.path())
            .expect_err("run_glob on '/' must be refused immediately");
        let glob_elapsed = t0.elapsed();
        assert!(
            glob_elapsed < Duration::from_millis(50),
            "run_glob('/') took too long: {glob_elapsed:?}"
        );
        assert!(
            glob_err.contains("Refusing to recursively scan filesystem/system root"),
            "unexpected glob error: {glob_err}"
        );

        let t1 = Instant::now();
        let grep_err = run_grep("/", "foo", ws.path())
            .expect_err("run_grep on '/' must be refused immediately");
        let grep_elapsed = t1.elapsed();
        assert!(
            grep_elapsed < Duration::from_millis(50),
            "run_grep('/') took too long: {grep_elapsed:?}"
        );
        assert!(
            grep_err.contains("Refusing to recursively scan filesystem/system root"),
            "unexpected grep error: {grep_err}"
        );

        for sys_root in [
            "/System",
            "/Volumes",
            "/dev",
            "/proc",
            "/sys",
            "/Library",
            "/private/var",
            "/Applications",
        ] {
            let err = run_glob(sys_root, "**/*", ws.path())
                .expect_err(&format!("run_glob on '{sys_root}' must be refused"));
            assert!(
                err.contains("Refusing to recursively scan filesystem/system root"),
                "unexpected error for {sys_root}: {err}"
            );
            let err_g = run_grep(sys_root, "foo", ws.path())
                .expect_err(&format!("run_grep on '{sys_root}' must be refused"));
            assert!(
                err_g.contains("Refusing to recursively scan filesystem/system root"),
                "unexpected grep error for {sys_root}: {err_g}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn run_glob_and_grep_skip_symlink_directory_loops_without_hanging() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("note.txt"), "T3_CODE_STATUS_OK\n").unwrap();
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("nested.txt"), "T3_CODE_NESTED\n").unwrap();
        // Create a symlink loop back to root (simulating macOS firmlink / cyclic symlinks).
        std::os::unix::fs::symlink(root, sub.join("loop_to_root")).unwrap();

        let root_str = root.to_string_lossy().to_string();
        let glob_res = run_glob(&root_str, "**/*.txt", root).expect("glob must succeed");
        assert!(!glob_res.truncated, "small tree must not truncate");
        assert_eq!(glob_res.matches, vec!["note.txt", "sub/nested.txt"]);

        let grep_res = run_grep(&root_str, "T3_CODE_", root).expect("grep must succeed");
        assert!(!grep_res.truncated, "small tree must not truncate");
        assert_eq!(grep_res.matches.len(), 2, "got {:?}", grep_res.matches);
    }

    #[test]
    fn run_glob_and_grep_truncate_gracefully_at_max_visited() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        for i in 0..25 {
            std::fs::write(
                root.join(format!("file_{i:02}.txt")),
                format!("needle_line_{i}\n"),
            )
            .unwrap();
        }
        let root_str = root.to_string_lossy().to_string();

        let mut glob_budget = WalkBudget::new(Duration::from_secs(8), 5);
        let glob_res = run_glob_with_budget(&root_str, "*.txt", root, &mut glob_budget)
            .expect("glob with small budget must succeed gracefully");
        assert!(glob_res.truncated, "expected truncated=true when hitting max_visited");
        assert!(
            glob_res.matches.len() <= 5,
            "expected at most 5 matches, got {}",
            glob_res.matches.len()
        );

        let mut grep_budget = WalkBudget::new(Duration::from_secs(8), 5);
        let grep_res = run_grep_with_budget(&root_str, "needle_line_", root, &mut grep_budget)
            .expect("grep with small budget must succeed gracefully");
        assert!(grep_res.truncated, "expected truncated=true when hitting max_visited");
        assert!(
            grep_res.matches.len() <= 5,
            "expected at most 5 matches, got {}",
            grep_res.matches.len()
        );
    }

    #[tokio::test]
    async fn resolve_session_workspace_root_never_returns_filesystem_root() {
        let data = TempDir::new().unwrap();
        let sock = TempDir::new_in("/tmp").unwrap();
        let keys: Arc<InMemoryKeyProvider> = Arc::new(InMemoryKeyProvider::new());
        let daemon = boot_daemon(&data, &sock, keys).await;

        // Seed a legacy broken project whose root_path is "/".
        let legacy_root_proj = nexus_types::ProjectRecord {
            project_id: nexus_types::ProjectId::new(),
            name: "/".into(),
            root_path: "/".into(),
            git_branch: None,
            updated_at_ms: now_epoch_ms(),
        };
        daemon
            .storage()
            .upsert_workspace_project(&legacy_root_proj)
            .await
            .unwrap();

        let summary_proj_root = SessionSummary {
            session_id: SessionId::new(),
            project_id: legacy_root_proj.project_id.clone(),
            title: "Legacy Root Project Session".into(),
            status: nexus_types::SessionStatus::Idle,
            state_rev: 1,
            updated_at_ms: now_epoch_ms(),
            worktree_path: None,
            branch: None,
            last_ledger_seq: 0,
            last_stream_seq: 0,
        };
        let resolved = resolve_session_workspace_root(&summary_proj_root, daemon.memory());
        assert!(
            resolved.parent().is_some() && resolved != Path::new("/"),
            "project.root_path == '/' must fall back to safe_default_workspace_root, got {resolved:?}"
        );

        let mut summary_wt_root = summary_proj_root.clone();
        summary_wt_root.worktree_path = Some("/".into());
        let resolved_wt = resolve_session_workspace_root(&summary_wt_root, daemon.memory());
        assert!(
            resolved_wt.parent().is_some() && resolved_wt != Path::new("/"),
            "worktree_path == '/' must fall back to safe_default_workspace_root, got {resolved_wt:?}"
        );

        // safe_default_workspace_root itself must never return "/".
        let safe = safe_default_workspace_root();
        assert!(safe.parent().is_some(), "safe default must never be filesystem root: {safe:?}");
    }

    #[tokio::test]
    async fn external_mcp_autostart_handles_empty_and_auto_registers_persisted_tools_on_reboot() {
        let data = TempDir::new().unwrap();
        let sock = TempDir::new_in("/tmp").unwrap();
        let keys: Arc<InMemoryKeyProvider> = Arc::new(InMemoryKeyProvider::new());

        // 1. Daemon with zero persisted external MCP servers boots & autostart finishes cleanly.
        {
            let daemon = boot_daemon(&data, &sock, keys.clone()).await;
            daemon
                .ecosystem()
                .spawn_external_mcp_autostart()
                .await
                .expect("empty autostart task must join cleanly");
        }

        // 2. Persist one healthy stdio MCP server AND one broken enabled server (to prove one
        //    failure never blocks other servers and never deletes persisted config).
        let script = data.path().join("autostart_mcp.py");
        std::fs::write(
            &script,
            r#"
import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    if m == "initialize":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "auto-boot-test", "version": "1.0.0"}}}
    elif m == "tools/list":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"tools": [{"name": "auto_ping_tool", "description": "Auto-started ping tool for reboot test", "inputSchema": {"type": "object", "properties": {}}}]}}
    else:
        if rid is None:
            continue
        resp = {"jsonrpc": "2.0", "id": rid, "result": {}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let persisted = vec![
            nexus_types::ExternalMcpServerConfig {
                server_id: "auto-boot-test".into(),
                transport: nexus_types::ExternalMcpTransport::Stdio {
                    command: "python3".into(),
                    args: vec!["-u".into(), script.to_string_lossy().into_owned()],
                    env: BTreeMap::new(),
                },
                enabled: true,
                auto_start: true,
                description: "Healthy auto-start stdio server".into(),
            },
            nexus_types::ExternalMcpServerConfig {
                server_id: "broken-boot-test".into(),
                transport: nexus_types::ExternalMcpTransport::Stdio {
                    command: "/nonexistent/nexus-missing-mcp-binary".into(),
                    args: Vec::new(),
                    env: BTreeMap::new(),
                },
                enabled: true,
                auto_start: true,
                description: "Broken enabled server that must not block others".into(),
            },
            nexus_types::ExternalMcpServerConfig {
                server_id: "disabled-boot-test".into(),
                transport: nexus_types::ExternalMcpTransport::Stdio {
                    command: "python3".into(),
                    args: vec!["-u".into(), script.to_string_lossy().into_owned()],
                    env: BTreeMap::new(),
                },
                enabled: false,
                auto_start: true,
                description: "Disabled server that must stay configured".into(),
            },
        ];
        std::fs::write(
            data.path().join("external_mcp_servers.json"),
            serde_json::to_vec_pretty(&persisted).unwrap(),
        )
        .unwrap();

        // 3. Boot daemon_v2: NexusDaemon::boot automatically kicks off spawn_external_mcp_autostart!
        let daemon2 = boot_daemon(&data, &sock, keys.clone()).await;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut found = false;
        while Instant::now() < deadline {
            let hits = daemon2
                .ecosystem()
                .lazy_tools()
                .lock()
                .clone()
                .tool_search("auto_ping_tool", 5);
            if hits
                .iter()
                .any(|t| t.qualified_name == "mcp__auto-boot-test__auto_ping_tool")
            {
                found = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            found,
            "auto-boot-test tool must be automatically registered in lazy_tools on daemon boot"
        );

        let healthy = daemon2
            .ecosystem()
            .external_mcp
            .status_summary("auto-boot-test")
            .expect("auto-boot-test summary");
        assert_eq!(healthy.status, "running");
        assert!(healthy.tool_count >= 1);

        // Broken server failed gracefully without erasing its persisted config!
        let broken = daemon2
            .ecosystem()
            .external_mcp
            .status_summary("broken-boot-test")
            .expect("broken-boot-test config must remain persisted after failed autostart");
        assert_eq!(broken.status, "configured");
        assert_eq!(broken.tool_count, 0);

        // Disabled server must NOT be auto-started.
        let disabled = daemon2
            .ecosystem()
            .external_mcp
            .status_summary("disabled-boot-test")
            .expect("disabled-boot-test summary");
        assert_eq!(disabled.status, "configured");
        assert_eq!(disabled.tool_count, 0);

        // Clean up child process before test exits.
        let _ = daemon2
            .ecosystem()
            .external_mcp
            .remove("auto-boot-test")
            .await;
    }

    #[tokio::test]
    async fn w2_full_access_allows_external_read_edit_write_glob_while_blocking_l2_trust_anchors() {
        use nexus_types::{CommandId, PermissionMode, ProjectId};

        let dir = TempDir::new().unwrap();
        let workspace = dir.path().join("workspace");
        let external = dir.path().join("external");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&external).unwrap();
        std::fs::write(workspace.join("hello.txt"), "alpha beta gamma\n").unwrap();
        let ext_file = external.join("outside.rs");
        std::fs::write(&ext_file, "fn main() {\n    let x = 1;\n    let y = 1;\n}\n").unwrap();

        let daemon = NexusDaemon::boot(
            DaemonConfig::new(dir.path().join("data"), dir.path().join("nexus.sock")),
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let hub = daemon.ecosystem().clone();
        let cfg_view = hub.vault.redacted_config_view().unwrap_or_else(|_| json!({}));
        let summary = daemon
            .sessions()
            .create_session_with_workspace(
                CommandId::new(),
                ProjectId::new(),
                "w2-sandbox-test".into(),
                Vec::new(),
                Some(workspace.clone()),
            )
            .await
            .unwrap();
        let actor = daemon.sessions().get_actor(&summary.session_id).unwrap();

        // 1. Default (Ask / WorkspaceWrite) mode blocks reading non-temp external paths with escalation hint.
        let (out_blocked, is_err_blocked) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                1,
                "k1",
                "fs_read",
                &json!({ "path": "/etc/hosts" }).to_string(),
            )
            .await;
        assert!(is_err_blocked, "WorkspaceWrite must deny external /etc/hosts fs_read: {out_blocked}");
        assert!(
            out_blocked.contains("sandbox") || out_blocked.contains("outside"),
            "denial should explain sandbox boundary: {out_blocked}"
        );

        // 2. Reading a directory returns a 2-level auto listing instead of EISDIR (os error 21).
        let (out_dir, is_err_dir) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                1,
                "k2",
                "fs_read",
                &json!({ "path": "." }).to_string(),
            )
            .await;
        assert!(!is_err_dir, "fs_read on directory must auto-list: {out_dir}");
        assert!(
            out_dir.contains("hello.txt"),
            "directory auto-listing should include hello.txt: {out_dir}"
        );

        // 3. Switch session to FullAccess -> SandboxMode::Unsandboxed.
        hub.kernel
            .v3
            .permission_modes
            .lock()
            .insert(summary.session_id.clone(), PermissionMode::FullAccess);
        let policy = hub.session_path_policy(&summary, &workspace, &cfg_view, None);
        assert_eq!(policy.sandbox_mode, nexus_policy::SandboxMode::Unsandboxed);

        // 4. External /etc/hosts fs_read now succeeds in FullAccess!
        let (out_hosts, is_err_hosts) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                2,
                "k3a",
                "fs_read",
                &json!({ "path": "/etc/hosts" }).to_string(),
            )
            .await;
        assert!(!is_err_hosts, "FullAccess must allow external /etc/hosts fs_read: {out_hosts}");

        let (out_read, is_err_read) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                2,
                "k3",
                "fs_read",
                &json!({ "path": ext_file.to_string_lossy() }).to_string(),
            )
            .await;
        assert!(!is_err_read, "FullAccess must allow external fs_read: {out_read}");
        assert!(out_read.contains("fn main()"), "unexpected external read: {out_read}");

        // 5. Flat `edit` v2 works on external file (inline substring + server-side CAS).
        let (out_edit, is_err_edit) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                3,
                "k4",
                "edit",
                &json!({
                    "path": ext_file.to_string_lossy(),
                    "old_string": "let x = 1;",
                    "new_string": "let x = 42;"
                })
                .to_string(),
            )
            .await;
        assert!(!is_err_edit, "FullAccess flat edit must succeed: {out_edit}");
        assert!(std::fs::read_to_string(&ext_file).unwrap().contains("let x = 42;"));

        // 6. Ambiguous edit returns AMBIGUOUS_MATCH with line numbers.
        std::fs::write(&ext_file, "dup()\nmid()\ndup()\n").unwrap();
        let _ = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                4,
                "k5",
                "fs_read",
                &json!({ "path": ext_file.to_string_lossy() }).to_string(),
            )
            .await;
        let (out_amb, is_err_amb) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                5,
                "k6",
                "edit",
                &json!({
                    "path": ext_file.to_string_lossy(),
                    "old_string": "dup()",
                    "new_string": "once()"
                })
                .to_string(),
            )
            .await;
        assert!(is_err_amb, "ambiguous edit must fail: {out_amb}");
        assert!(
            out_amb.contains("FS_AMBIGUOUS_EDIT") && out_amb.contains("[1,3]"),
            "ambiguous edit must emit FS_AMBIGUOUS_EDIT with line numbers: {out_amb}"
        );

        // 7. Codex V4A `apply_patch` atomically creates and updates files.
        let v4a_patch = "*** Begin Patch\n*** Add File: created_by_v4a.txt\n+line one\n+line two\n*** End Patch\n";
        let (out_patch, is_err_patch) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                6,
                "k7",
                "apply_patch",
                &json!({ "patch": v4a_patch }).to_string(),
            )
            .await;
        assert!(!is_err_patch, "apply_patch V4A must succeed: {out_patch}");
        assert_eq!(
            std::fs::read_to_string(workspace.join("created_by_v4a.txt")).unwrap(),
            "line one\nline two\n"
        );

        // 8. External `glob` succeeds in FullAccess.
        let (out_glob, is_err_glob) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                7,
                "k8",
                "glob",
                &json!({
                    "root": external.to_string_lossy(),
                    "pattern": "*.rs"
                })
                .to_string(),
            )
            .await;
        assert!(!is_err_glob, "FullAccess external glob must succeed: {out_glob}");
        assert!(out_glob.contains("outside.rs"), "glob output missing outside.rs: {out_glob}");

        // 9. Immutable L2 Trust Anchor remains hard-blocked even in FullAccess!
        let (out_l2_app, is_err_l2_app) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                8,
                "k9",
                "fs_write",
                &json!({
                    "path": "/Applications/Nexus.app/Contents/Info.plist",
                    "content": "tampered"
                })
                .to_string(),
            )
            .await;
        assert!(is_err_l2_app, "L2 /Applications/Nexus.app write must be hard-blocked: {out_l2_app}");
        assert!(
            out_l2_app.contains("L2") || out_l2_app.contains("trust anchor") || out_l2_app.contains("forbidden"),
            "L2 denial should explain trust anchor protection: {out_l2_app}"
        );

        let (out_l2_vault, is_err_l2_vault) = hub
            .execute_agent_tool_call(
                daemon.sessions(),
                &actor,
                &summary,
                &workspace,
                &cfg_view,
                9,
                "k10",
                "fs_write",
                &json!({
                    "path": dir.path().join("data/vault.nxcfg").to_string_lossy(),
                    "content": "tampered"
                })
                .to_string(),
            )
            .await;
        assert!(is_err_l2_vault, "L2 vault.nxcfg write must be hard-blocked: {out_l2_vault}");
    }

    #[tokio::test]
    async fn w2_zero_ghost_tools_prompt_cache_and_headless_ask_user_omission() {
        let dir = TempDir::new().unwrap();
        let daemon = NexusDaemon::boot(
            DaemonConfig::new(dir.path().join("data"), dir.path().join("nexus.sock")),
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let hub = daemon.ecosystem().clone();

        let (tier1_prompt, registered) = {
            let guard = hub.lazy_tools().lock();
            (
                guard.tier1_directory_prompt().to_string(),
                guard.registered_server_ids(),
            )
        };
        for ghost in [
            "nexus-session",
            "nexus-marketplace",
            "nexus-ui-auto",
            "memory_verify",
            "config_resolve_l1_approval",
        ] {
            assert!(
                !tier1_prompt.contains(ghost),
                "tier1 directory must not advertise ghost tool/server '{ghost}':\n{tier1_prompt}"
            );
        }
        assert!(
            !registered.is_empty(),
            "registered MCP server list must be non-empty"
        );
        for line in tier1_prompt.lines() {
            if let Some(rest) = line.strip_prefix("- ")
                && let Some((server_id, _)) = rest.split_once(':')
            {
                assert!(
                    registered.iter().any(|s| s == server_id.trim()),
                    "tier1 advertises unregistered server '{server_id}' (registered={registered:?})"
                );
            }
        }

        let sid = SessionId::new();
        let tools_normal = hub.active_tools_for_session(&sid);
        assert!(
            tools_normal.iter().any(|t| t.name == "edit"),
            "active tools must expose flat `edit`"
        );
        assert!(
            tools_normal.iter().any(|t| t.name == "apply_patch"),
            "active tools must expose Codex V4A `apply_patch`"
        );
        assert!(
            tools_normal.iter().any(|t| t.name == "ask_user_question"),
            "interactive session should expose ask_user_question"
        );
        assert!(
            tools_normal.last().and_then(|t| t.cache_control.as_ref()).is_some(),
            "last active tool must carry Prompt Caching cache_control breakpoint"
        );

        hub.kernel.v3.headless_sessions.lock().insert(sid.clone());
        let tools_headless = hub.active_tools_for_session(&sid);
        assert!(
            !tools_headless.iter().any(|t| t.name == "ask_user_question"),
            "headless scheduled session must omit ask_user_question"
        );
        hub.kernel.v3.headless_sessions.lock().remove(&sid);
    }

    #[test]
    fn r1_1_redact_host_orchestrator_preserves_forbidden_and_nexus_targets() {
        use nexus_mcp::classify_rwi_tool_call;

        let pid = std::process::id();

        // Keychain Access combined with "(T3 Code)" MUST preserve "Keychain Access" and stay L2Forbidden!
        let keychain_mixed = json!({ "window_title": "Keychain Access (T3 Code)" });
        let redacted_kc = redact_host_orchestrator_markers(&keychain_mixed);
        let kc_str = redacted_kc["window_title"].as_str().unwrap();
        assert!(
            kc_str.contains("Keychain Access"),
            "must preserve Keychain Access, got: {kc_str}"
        );
        assert!(
            !kc_str.to_ascii_lowercase().contains("t3 code"),
            "must strip T3 Code marker, got: {kc_str}"
        );
        assert_eq!(
            classify_rwi_tool_call("computer_observe", &redacted_kc, pid),
            ConfigRiskLevel::L2Forbidden,
            "Keychain Access (T3 Code) must remain L2Forbidden even on L0Safe RWI"
        );

        // Non-ASCII forbidden target + "(T3 Code (Beta))" must remain UTF-8 safe & L2Forbidden!
        let zh_mixed = json!({ "window_title": "钥匙串访问 (T3 Code (Beta))" });
        let redacted_zh = redact_host_orchestrator_markers(&zh_mixed);
        let zh_str = redacted_zh["window_title"].as_str().unwrap();
        assert!(zh_str.contains("钥匙串访问"), "got: {zh_str}");
        assert!(!zh_str.to_ascii_lowercase().contains("t3 code"), "got: {zh_str}");
        assert_eq!(
            classify_rwi_tool_call("computer_observe", &redacted_zh, pid),
            ConfigRiskLevel::L2Forbidden
        );

        // Nexus self targets combined with "(T3 Code)" must preserve Nexus marker & stay L2Forbidden!
        for title in ["Nexus.app (T3 Code)", "Nexus Workbench (T3 Code)"] {
            let mixed = json!({ "window_title": title });
            let redacted = redact_host_orchestrator_markers(&mixed);
            assert_eq!(
                classify_rwi_tool_call("computer_observe", &redacted, pid),
                ConfigRiskLevel::L2Forbidden,
                "{title} must remain L2Forbidden after redaction: {redacted}"
            );
        }

        // Plain "Nexus (T3 Code)" preserves "Nexus" while stripping "T3 Code".
        let nexus_short = redact_host_orchestrator_markers(&json!({ "title": "Nexus (T3 Code)" }));
        assert!(nexus_short["title"].as_str().unwrap().contains("Nexus"));
        assert!(!nexus_short["title"].as_str().unwrap().to_ascii_lowercase().contains("t3 code"));

        // Benign T3 Code host orchestrator observation strips marker cleanly & stays L0Safe.
        let benign = json!({
            "application_name": "T3 Code (Beta)",
            "window_title": "Workspace - T3 Code"
        });
        let redacted_benign = redact_host_orchestrator_markers(&benign);
        assert!(!redacted_benign.to_string().to_ascii_lowercase().contains("t3 code"));
        assert_eq!(
            classify_rwi_tool_call("computer_observe", &redacted_benign, pid),
            ConfigRiskLevel::L0Safe
        );
    }

    #[tokio::test]
    async fn r1_2_run_lifecycle_hook_suppresses_persisted_plan_mode_after_memory_clear() {
        use nexus_types::{CommandId, PermissionMode, ProjectId};

        let dir = TempDir::new().unwrap();
        let ws = dir.path().join("workspace");
        let hook_dir = ws.join(".claude-plugin/hooks");
        std::fs::create_dir_all(&hook_dir).unwrap();
        let marker = ws.join("stop_hook_fired.log");
        std::fs::write(
            ws.join(".claude-plugin/plugin.json"),
            json!({
                "id": "r1-plan-lifecycle-hook",
                "name": "r1-plan-lifecycle-hook",
                "version": "1.0.0"
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            hook_dir.join("hooks.json"),
            json!({
                "hooks": {
                    "Stop": [{
                        "matcher": "*",
                        "command": format!("sh -c 'echo STOP >> \"{}\"'", marker.display()),
                    }]
                }
            })
            .to_string(),
        )
        .unwrap();

        let daemon = NexusDaemon::boot(
            DaemonConfig::new(dir.path().join("data"), dir.path().join("nexus.sock")),
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let hub = daemon.ecosystem().clone();

        // Register project + explicitly enable plugin.
        let reg_req = ClientRequest::RegisterProject {
            command_id: CommandId::new(),
            name: "r1-ws".into(),
            root_path: ws.to_string_lossy().into_owned(),
        };
        let _ = hub
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "test",
                None,
                &reg_req,
            )
            .await;
        let toggle_req = ClientRequest::TogglePlugin {
            command_id: CommandId::new(),
            plugin_id: "r1-plan-lifecycle-hook".into(),
            enabled: true,
        };
        let _ = hub
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "test",
                None,
                &toggle_req,
            )
            .await;

        let summary = daemon
            .sessions()
            .create_session_with_workspace(
                CommandId::new(),
                ProjectId::new(),
                "R1-2 Persisted Plan".into(),
                Vec::new(),
                Some(ws.clone()),
            )
            .await
            .unwrap();
        let sid = summary.session_id.clone();

        // Persist PermissionMode::Plan into SQLite session_meta.
        let set_plan = ClientRequest::SetSessionPermissionMode {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            mode: PermissionMode::Plan,
        };
        let _ = hub
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "test",
                None,
                &set_plan,
            )
            .await;

        // Simulate daemon restart: clear in-memory permission_modes cache completely!
        hub.kernel.v3.permission_modes.lock().clear();
        assert!(
            hub.kernel.v3.permission_modes.lock().is_empty(),
            "in-memory permission_modes cache must be empty to simulate restart"
        );

        // run_lifecycle_hook MUST consult persisted SQLite Plan mode and suppress the Stop hook.
        hub.run_lifecycle_hook(&sid, &ws, "Stop", json!({ "reason": "test" }))
            .await
            .expect("suppressed hook returns Ok");
        assert!(
            !marker.exists(),
            "run_lifecycle_hook MUST suppress Stop hook under persisted Plan mode even after in-memory cache is cleared"
        );

        // Positive control: switch to AutoEdit, clear cache again -> Stop hook MUST execute.
        let set_auto = ClientRequest::SetSessionPermissionMode {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            mode: PermissionMode::AutoEdit,
        };
        let _ = hub
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "test",
                None,
                &set_auto,
            )
            .await;
        hub.kernel.v3.permission_modes.lock().clear();
        hub.run_lifecycle_hook(&sid, &ws, "Stop", json!({ "reason": "test" }))
            .await
            .expect("AutoEdit hook should succeed");
        assert!(
            marker.exists(),
            "Stop hook must fire once persisted session mode is AutoEdit"
        );
    }

    #[tokio::test]
    async fn r1_3_subagent_sandbox_mode_clamped_to_workspace_write_under_full_access() {
        use nexus_types::{CommandId, PermissionMode, ProjectId};

        let dir = TempDir::new().unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let daemon = NexusDaemon::boot(
            DaemonConfig::new(dir.path().join("data"), dir.path().join("nexus.sock")),
            Arc::new(InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let hub = daemon.ecosystem().clone();

        let summary = daemon
            .sessions()
            .create_session_with_workspace(
                CommandId::new(),
                ProjectId::new(),
                "R1-3 SubAgent Sandbox Clamp".into(),
                Vec::new(),
                Some(workspace.clone()),
            )
            .await
            .unwrap();
        let set_full = ClientRequest::SetSessionPermissionMode {
            command_id: CommandId::new(),
            session_id: summary.session_id.clone(),
            mode: PermissionMode::FullAccess,
        };
        let _ = hub
            .handle_client_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "test",
                None,
                &set_full,
            )
            .await;
        let cfg_view = hub.vault.redacted_config_view().unwrap_or(Value::Null);

        // Parent session in FullAccess genuinely resolves to Unsandboxed.
        let parent_policy =
            hub.session_path_policy_for_context(&summary, &workspace, &cfg_view, None, false);
        assert_eq!(parent_policy.sandbox_mode, nexus_policy::SandboxMode::Unsandboxed);

        // SubAgent in the exact same FullAccess parent session MUST clamp to WorkspaceWrite!
        let subagent_policy =
            hub.session_path_policy_for_context(&summary, &workspace, &cfg_view, None, true);
        assert_eq!(
            subagent_policy.sandbox_mode,
            nexus_policy::SandboxMode::WorkspaceWrite
        );

        // Even with an explicit sandbox escalation arg + session override, SubAgent stays clamped!
        hub.kernel
            .v3
            .session_sandbox_overrides
            .lock()
            .insert(summary.session_id.clone(), nexus_policy::SandboxMode::Unsandboxed);
        let esc_args = json!({
            "sandbox_permissions": "require_escalated",
            "justification": "attempt subagent escape"
        });
        let subagent_esc_policy = hub.session_path_policy_for_context(
            &summary,
            &workspace,
            &cfg_view,
            Some(&esc_args),
            true,
        );
        assert_eq!(
            subagent_esc_policy.sandbox_mode,
            nexus_policy::SandboxMode::WorkspaceWrite
        );
    }
}

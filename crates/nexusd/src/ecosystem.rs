//! M2 Ecosystem Hub inside `nexusd`: wires `T2` (`nexus-mcp` 8 built-in first-party pillars
//! including **RWI Native Computer Use**, `nexus-providers`, `nexus-tools`) directly into `T1`'s
//! `NexusVault`, `PolicyEngine`, `SqliteStorage`, `MemoryEngine`, `StateGraph`, and `SessionManager`.

use nexus_mcp::builtin::{
    ControlledPreviewTab, DEFAULT_FETCH_MAX_BYTES, GitStatusSummary, GitTurnSnapshot,
    HttpWebBackend, PrChecksAndReviews, PrReviewReplyReceipt, RagMcpBackend, TieredMemoryEntry,
    WebMcpBackend, WorktreeInfo, html_to_markdown,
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

    fn delete_secret(&self, _cred_id: &str) -> Result<(), McpError> {
        // Vault credentials are strictly write-only and revoked via Touch ID L2 path.
        Ok(())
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
                Ok(st) => Ok(GitStatusSummary {
                    branch: st.branch.unwrap_or_else(|| "HEAD".to_string()),
                    head_sha: st.head_commit.unwrap_or_default(),
                    staged_files: st.staged_paths,
                    modified_files: st.worktree_changed_paths,
                    untracked_files: Vec::new(),
                    clean: !st.is_dirty,
                }),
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
            let status = self.status_summary(ctx).await?;
            Ok(PrChecksAndReviews {
                pr_number,
                head_sha: status.head_sha,
                checks_state: "unknown_offline".to_string(),
                review_decision: "pending".to_string(),
                unresolved_threads: 0,
            })
        })
    }

    fn pr_reply_review<'life0, 'life1, 'life2, 'life3, 'async_trait>(
        &'life0 self,
        _ctx: &'life1 McpCallContext,
        pr_number: u64,
        comment_id: &'life2 str,
        _body: &'life3 str,
    ) -> Pin<Box<dyn Future<Output = Result<PrReviewReplyReceipt, McpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        'life3: 'async_trait,
        Self: 'async_trait,
    {
        let comment_owned = comment_id.to_string();
        Box::pin(async move {
            let receipt = PrReviewReplyReceipt {
                pr_number,
                comment_id: comment_owned,
                reply_id: format!("rpl_{}", Ulid::new()),
                posted_at_ms: now_epoch_ms(),
            };
            self.replies.write().push(receipt.clone());
            Ok(receipt)
        })
    }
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
            .with_git_pr(Arc::new(LiveGitPrMcpAdapter::new()))
            .with_computer_use(live_rwi.clone())
            .with_rag(live_rag.clone())
            .with_web(live_web.clone())
            .with_artifacts(Arc::new(SqliteArtifactsBackend::new(storage.clone())));

        if let Some(ref mem_engine) = memory {
            backends = backends.with_memory(Arc::new(LiveMemoryMcpAdapter::new(mem_engine.clone())));
        }

        let mcp_router = Arc::new(InProcessMcpRouter::with_backends(backends));
        let mut assembler = LazyToolAssembler::new();
        // These three default BuiltinBackends are deterministic in-memory reference
        // implementations, not production session/marketplace/UI adapters. Do not publish their
        // schemas to an LLM and thereby invite a fake successful side effect. They remain
        // reachable by explicit control-plane callers, where the backend response is visible.
        let exposed_tools = mcp_router
            .all_tools()
            .into_iter()
            .filter(|tool| {
                !matches!(
                    tool.server_id.as_str(),
                    "nexus-session" | "nexus-marketplace" | "nexus-ui-auto"
                )
            })
            .collect::<Vec<_>>();
        assembler.register_tools(exposed_tools);
        let plugin_overrides = Arc::new(RwLock::new(load_plugin_overrides(&vault)));
        let external_mcp = Arc::new(crate::external_mcp::ExternalMcpRegistry::new(
            data_dir.clone(), user_home,
        ));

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
                match self.external_mcp.upsert(config.clone()).await {
                    Ok(tools) => {
                        let tools = self.add_external_resource_reader(&config.server_id, tools).await;
                        let tool_count = tools.len();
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
            } => match self.external_mcp.restart(server_id).await {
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
            },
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

    /// Raw tool executor (no permission gating, no trace emission). Callers MUST run
    /// `NexusEcosystemHub::execute_tool_gated` which enforces L2 baselines, the session
    /// `PermissionMode`, granular rules, approvals, and emits `ToolCallObserved` traces.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_agent_tool_call(
        &self,
        _sessions: &SessionManager,
        actor: &SessionActorHandle,
        summary: &SessionSummary,
        workspace_root: &Path,
        cfg_view: &Value,
        superstep: u64,
        default_idem_key: &str,
        tool_name: &str,
        arguments_json: &str,
    ) -> (String, bool) {
        let args_val: Value = match serde_json::from_str(arguments_json) {
            Ok(v) => v,
            Err(e) => {
                return (
                    json!({
                        "ok": false,
                        "error": format!("invalid tool JSON arguments: {e}"),
                    })
                    .to_string(),
                    true,
                );
            }
        };

        match tool_name {
            "fs_read" => {
                let req: FsReadRequest = match serde_json::from_value(args_val) {
                    Ok(r) => r,
                    Err(e) => {
                        return (
                            json!({ "ok": false, "error": format!("invalid fs_read args: {e}") })
                                .to_string(),
                            true,
                        );
                    }
                };
                let engine = FsReadEngine::new(workspace_root);
                match engine.read(&req) {
                    Ok(resp) => (fs_read_to_content(&resp), false),
                    Err(err) => {
                        // Also allow reading STRICTLY verified image media (`png|jpg|jpeg|webp|gif`)
                        // stored inside this daemon's own `data_dir` (fail-closed allowlist: NEVER
                        // return text or sensitive daemon files such as `key_anchor`, `vault.nxcfg`,
                        // or `external_mcp_servers.json`, even if renamed with `.png`).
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
                        (
                            json!({ "ok": false, "error": err.to_string() }).to_string(),
                            true,
                        )
                    }
                }
            }
            "fs_edit_cas" => {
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
                let intel = CodeIntelEngine::new(workspace_root);

                match action {
                    "symbols" => match resolve_confined_path(workspace_root, rel_path)
                        .and_then(|p| std::fs::read_to_string(p).map_err(ToolError::from))
                    {
                        Ok(src) => {
                            let symbols = intel.index_source_symbols(rel_path, &src);
                            (json!({ "ok": true, "symbols": symbols }).to_string(), false)
                        }
                        Err(err) => (
                            json!({ "ok": false, "error": err.to_string() }).to_string(),
                            true,
                        ),
                    },
                    "goto_definition" => match intel.goto_definition(rel_path, line, col).await {
                        Ok(locs) => (
                            json!({ "ok": true, "locations": locs }).to_string(),
                            false,
                        ),
                        Err(err) => (
                            json!({ "ok": false, "error": err.to_string() }).to_string(),
                            true,
                        ),
                    },
                    "hover" => match resolve_confined_path(workspace_root, rel_path)
                        .and_then(|p| std::fs::read_to_string(p).map_err(ToolError::from))
                    {
                        Ok(src) => {
                            let symbols = intel.index_source_symbols(rel_path, &src);
                            let hover_sym = symbols
                                .into_iter()
                                .find(|s| line >= s.start_line && line <= s.end_line)
                                .map(|s| s.signature);
                            match hover_sym {
                                Some(hover) => (json!({ "ok": true, "hover": hover, "metadata": { "source": "lexical_symbol_fallback" } }).to_string(), false),
                                None => (json!({ "ok": false, "error": "no hover information is available for this location", "metadata": { "source": "lexical_symbol_fallback" } }).to_string(), true),
                            }
                        }
                        Err(err) => (
                            json!({ "ok": false, "error": err.to_string() }).to_string(),
                            true,
                        ),
                    },
                    "diagnostics" => match resolve_confined_path(workspace_root, rel_path)
                        .and_then(|p| std::fs::read_to_string(p).map_err(ToolError::from))
                    {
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
            "pty_exec" => {
                let yield_time_ms = args_val
                    .get("yield_time_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(15_000)
                    .min(60_000);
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
                        match resolve_confined_path(workspace_root, rel) {
                            Ok(p) => p,
                            Err(e) => {
                                return (
                                    json!({ "ok": false, "error": e.to_string() }).to_string(),
                                    true,
                                );
                            }
                        }
                    }
                    _ => workspace_root.to_path_buf(),
                };

                let sandbox_enabled = cfg_view
                    .pointer("/security/sandbox_enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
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
                let tmp = session_tmp.to_string_lossy().into_owned();
                for key in ["TMPDIR", "TEMP", "TMP", "BUN_TMPDIR"] {
                    child_env.insert(key.to_string(), tmp.clone());
                }
                let seatbelt = if sandbox_enabled && host_seatbelt_available() {
                    let data_dir = self
                        .vault
                        .vault_path()
                        .parent()
                        .unwrap_or(workspace_root)
                        .to_path_buf();
                    let sock_dir = pty_sock.parent().unwrap_or(&data_dir).to_path_buf();
                    Some(SeatbeltSpawnSpec {
                        workspace_root: workspace_root.to_path_buf(),
                        nexus_data_dir: data_dir,
                        ui_socket_path: sock_dir.join("nexusd-ui.sock"),
                        agent_socket_path: Some(sock_dir.join("nexusd-agent.sock")),
                        vault_cfg_path: self.vault.vault_path().to_path_buf(),
                        allow_outbound_network: !offline_lock,
                        extra_writable_roots: vec![session_tmp],
                    })
                } else {
                    None
                };

                let client = PtyShimClient::new(pty_sock);
                let spawn_res = client
                    .call(&ShimRpcRequest::Spawn {
                        spec: Box::new(PtySpawnSpec {
                            pty_id: None,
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
                            if let Some(ref pol) = self.policy {
                                let _ = pol.process_registry().register_agent_root_pid(child_pid);
                            }
                            let mut display_output = String::from_utf8_lossy(&output).into_owned();
                            if exit_code != 0
                                && display_output.contains("sandbox-exec: execvp()")
                                && display_output.contains("Operation not permitted")
                            {
                                display_output.push_str("\n[diagnostic] macOS Seatbelt blocks setuid binaries such as /bin/ps or sudo; use process_list to inspect processes, or computer_use_targets / computer.discover for desktop windows.");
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
                            // Register as a background PTY task so it can be listed/polled/written/killed.
                            self.register_background_task(
                                pty_id.clone(),
                                Some(summary.session_id.clone()),
                                joined_cmd.clone(),
                                tail.clone(),
                            );
                            let resp = PtyExecResponse {
                                pty_session_id: pty_id,
                                exit_code: None,
                                output_head_tail: tail,
                            };
                            (serde_json::to_string(&resp).unwrap_or_default(), false)
                        }
                    },
                    Ok(ShimRpcResponse::Error { message }) => {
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
                let res = assembler.lock().tool_search_from_value(args_val);
                match res {
                    Ok(mounted) => (
                        json!({
                            "ok": true,
                            "mounted_count": mounted.len(),
                            "tools": mounted,
                        })
                        .to_string(),
                        false,
                    ),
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
                let root = args_val.get("root").and_then(Value::as_str).unwrap_or("");
                let glob_root = match resolve_workspace_or_absolute_path(workspace_root, if root.trim().is_empty() { "." } else { root }) {
                    Ok(path) => path,
                    Err(e) => return (json!({ "ok": false, "error": e.to_string() }).to_string(), true),
                };
                let glob_root_s = glob_root.to_string_lossy().to_string();
                let ws = workspace_root.to_path_buf();
                let res = tokio::task::spawn_blocking(move || run_glob(&glob_root_s, &pattern, &ws))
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
                    Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                }
            }
            "grep" => {
                let pattern = match args_val.get("pattern").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    Some(pattern) => pattern.to_string(),
                    None => return (json!({ "ok": false, "error": "grep requires a non-empty string `pattern`; do not pass `query`, `regex`, or `glob` instead" }).to_string(), true),
                };
                let path = args_val.get("path").and_then(Value::as_str).unwrap_or("");
                let search_path = match resolve_workspace_or_absolute_path(workspace_root, if path.trim().is_empty() { "." } else { path }) {
                    Ok(path) => path,
                    Err(e) => return (json!({ "ok": false, "error": e.to_string() }).to_string(), true),
                };
                let search_path_s = search_path.to_string_lossy().to_string();
                let ws = workspace_root.to_path_buf();
                let res = tokio::task::spawn_blocking(move || run_grep(&search_path_s, &pattern, &ws))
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
                    Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                }
            }
            "fs_write" => {
                let requested_path = args_val.get("path").and_then(Value::as_str).unwrap_or("");
                let content = match args_val.get("content").and_then(Value::as_str) {
                    Some(content) => content,
                    None => return (json!({ "ok": false, "error": format!("fs_write requires string field \"content\" (got {}); do not pass \"text\"/\"body\"/\"data\"", args_val.get("content").unwrap_or(&Value::Null)) }).to_string(), true),
                };
                let workspace = std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
                let requested = Path::new(requested_path);
                // Preserve the tool's existing support for explicit absolute paths outside the
                // active workspace; .nexusignore is a workspace policy and applies to paths
                // inside that workspace after deepest-ancestor canonicalization (including symlinks).
                let target = match resolve_confined_path(workspace_root, requested_path) {
                    Ok(path) => path,
                    Err(_e) if requested.is_absolute() => {
                        nexus_tools::fs_read::canonicalize_with_deepest_ancestor(requested)
                    }
                    Err(e) => return (json!({ "ok": false, "error": e.to_string() }).to_string(), true),
                };
                let canonical_target = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(&target);
                let canonical_spill_root = nexus_tools::fs_read::canonicalize_with_deepest_ancestor(&managed_tool_output_dir());
                if canonical_target.starts_with(&canonical_spill_root) {
                    return (
                        json!({ "ok": false, "error": "ERR_SPILL_DIR_READONLY: managed tool output directory is strictly read-only" }).to_string(),
                        true,
                    );
                }
                if canonical_target == workspace.join(".nexusignore") {
                    return (json!({ "ok": false, "error": "ERR_NEXUSIGNORE_DENIED: editing .nexusignore is not allowed" }).to_string(), true);
                }
                if canonical_target.starts_with(&workspace)
                    && let Err(e) = nexus_tools::fs_read::check_nexusignore(workspace_root, &canonical_target)
                {
                    return (json!({ "ok": false, "error": e.to_string() }).to_string(), true);
                }
                let path = canonical_target.to_string_lossy().to_string();
                let before = std::fs::read(&canonical_target).ok();
                let before_text = before.as_deref().and_then(|b| std::str::from_utf8(b).ok());
                if let Err(e) = nexus_tools::fs_edit_cas::validate_new_text(requested_path, before_text, content) {
                    return (json!({ "ok": false, "error": e.to_string() }).to_string(), true);
                }
                match run_fs_write(&path, content) {
                    Ok(()) => {
                        let after = std::fs::read(&canonical_target).ok();
                        // Stage a rollback snapshot so `UndoLastTurn` can restore this file.
                        self.stage_fs_write_snapshot(actor, summary, requested_path, before, after)
                            .await;
                        // Attach real external-LSP diagnostics with explicit real_process vs
                        // syntax_fallback labelling.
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
            "pty_poll" => {
                let task_id = args_val
                    .get("task_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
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
                match self.kill_background_task(task_id).await {
                    Ok(()) => (json!({ "ok": true }).to_string(), false),
                    Err(e) => (json!({ "ok": false, "error": e }).to_string(), true),
                }
            }
            "pty_list" => {
                let tasks = self.list_background_tasks(None);
                (json!({ "ok": true, "tasks": tasks }).to_string(), false)
            }
            other => {
                let mcp_ctx = McpCallContext::new(
                    summary.session_id.clone(),
                    CallerOrigin::AgentSubprocess,
                )
                .with_project_id(summary.project_id.clone())
                .with_workspace_root(workspace_root.to_path_buf());

                // Check if this is a `nexus-computer-use` wrapper tool or a bare RWI tool.
                let is_computer_use_wrapper = other.starts_with("mcp__nexus-computer-use__");
                let is_bare_rwi = other.starts_with("computer_") || other.starts_with("browser_");

                if is_computer_use_wrapper {
                    // Route the 5 wrapper tools (`computer_use_status/route/targets/call/
                    // emergency_stop`) through `NexusComputerUseServer`, which extracts the inner
                    // tool and enforces the L2 anti-self-tamper gate WITHOUT mangling wrapper names.
                    match self.mcp_router.call_qualified(&mcp_ctx, other, args_val).await {
                        Ok(out) => (out.to_string(), false),
                        Err(err) => (
                            json!({ "ok": false, "code": err.code(), "error": err.to_string() })
                                .to_string(),
                            true,
                        ),
                    }
                } else if is_bare_rwi {
                    let normalized = normalize_rwi_tool_name(other);
                    // L2 anti-self-tamper pre-flight (mirrors `ComputerUsePolicyGate::enforce`) so
                    // Nexus.app / Keychain targets are hard-blocked before any backend dispatch.
                    let read_only_rwi = classify_rwi_tool_risk(&normalized) == ConfigRiskLevel::L0Safe;
                    let tamper_args = if read_only_rwi {
                        redact_host_orchestrator_markers(&args_val)
                    } else {
                        args_val.clone()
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
                        // L1 approval is enforced by the session `PermissionMode` gate upstream.
                        ConfigRiskLevel::L1Sensitive | ConfigRiskLevel::L0Safe => {}
                    }

                    match self.computer_use.call_rwi_tool(&mcp_ctx, &normalized, args_val).await {
                        Ok((_, out)) => (out.to_string(), false),
                        Err(err) => (
                            json!({ "ok": false, "code": err.code(), "error": err.to_string() })
                                .to_string(),
                            true,
                        ),
                    }
                } else {
                    // Route dynamically-mounted external MCP servers before the in-process router.
                    let external = other
                        .strip_prefix("mcp__")
                        .and_then(|stripped| stripped.split_once("__"))
                        .map(|(sid, tool)| (sid.to_string(), tool.to_string()))
                        .filter(|(sid, _)| self.external_mcp.has(sid));
                    match external {
                        Some((server_id, tool_name)) => {
                            if tool_name == "resources_read" {
                                let uri = args_val.get("uri").and_then(Value::as_str).unwrap_or("");
                                return match self.external_mcp.read_resource(&server_id, uri).await {
                                    Ok((mime_type, text)) => (json!({ "uri": uri, "mime_type": mime_type, "text": text }).to_string(), false),
                                    Err(e) => (json!({ "ok": false, "code": "ERR_EXTERNAL_MCP_RESOURCE", "error": e }).to_string(), true),
                                };
                            }
                            match self
                                .external_mcp
                                .call_tool(&server_id, &tool_name, args_val)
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
                                    // Propagate any hot-refreshed tool list (from a
                                    // `notifications/tools/list_changed` signal) into the master
                                    // and per-session assemblers without a restart.
                                    if let Some(tools) =
                                        self.external_mcp.take_refreshed_tools(&server_id)
                                    {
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
                                .call_qualified(&mcp_ctx, other, args_val)
                                .await
                            {
                                Ok(out) => {
                                    // LLM-published artifacts must surface as `ArtifactPublished`
                                    // semantic events so the desktop workbench updates live.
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
                                Err(err) => (
                                    json!({ "ok": false, "code": err.code(), "error": err.to_string() })
                                        .to_string(),
                                    true,
                                ),
                            }
                        }
                    }
                }
            }
        }
    }

    /// Stages a rollback snapshot for a `fs_write` mutation so `UndoLastTurn` can restore the file
    /// via the persisted `StagedDiffBatchRecord` (same pattern as `execute_fs_edit_cas_staged`).
    async fn stage_fs_write_snapshot(
        &self,
        actor: &SessionActorHandle,
        summary: &SessionSummary,
        path: &str,
        before: Option<Vec<u8>>,
        after: Option<Vec<u8>>,
    ) {
        let Some(storage) = self.storage.as_ref() else {
            return;
        };
        let batch = StagedDiffBatchSummary {
            batch_id: DiffBatchId::new(),
            session_id: summary.session_id.clone(),
            label: format!("fs_write · {path}"),
            files: vec![StagedFileDiff {
                path: path.to_string(),
                before_sha256: before.as_deref().map(crate::kernel::sha256_hex),
                after_sha256: after.as_deref().map(crate::kernel::sha256_hex),
                unified_diff: String::new(),
                added_lines: 0,
                removed_lines: 0,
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
                    None,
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

impl NexusEcosystemHub {
    /// Seam for V3-A (`turn.rs`) <-> V3-B (`ecosystem.rs`): returns active tool specs for a session
    /// (per-session lazy tools + external MCP tools + Tier-0 kernel tools, filtered by active skill `allowed_tools`).
    pub(crate) fn active_tools_for_session(
        &self,
        session_id: &SessionId,
    ) -> Vec<nexus_providers::CanonicalToolSpec> {
        let assembler = self.get_or_create_session_assembler(session_id);
        let mut tools: Vec<nexus_providers::CanonicalToolSpec> = {
            let guard = assembler.lock();
            guard
                .active_tools()
                .iter()
                .map(|desc| nexus_providers::CanonicalToolSpec {
                    name: desc.qualified_name.clone(),
                    description: desc.description.clone(),
                    input_schema: desc.input_schema.clone(),
                    cache_control: None,
                })
                .collect()
        };
        for spec in crate::kernel::tools::tier0_kernel_tool_specs() {
            if !tools.iter().any(|t| t.name == spec.name) {
                tools.push(spec);
            }
        }
        // Filter to the active skill's `allowed_tools` when non-empty (same bare/qualified matching
        // as the execute-time gate in `kernel/tools.rs`).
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
        _session_id: &SessionId,
        workspace_root: &Path,
        event: &str,
        payload: Value,
    ) -> Result<(), String> {
        self.run_lifecycle_hooks(workspace_root, event, payload).await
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

fn resolve_workspace_or_absolute_path(workspace_root: &Path, candidate: &str) -> Result<PathBuf, String> {
    match resolve_confined_path(workspace_root, candidate) {
        Ok(path) => Ok(path),
        Err(_err) if Path::new(candidate).is_absolute() => Ok(PathBuf::from(candidate)),
        Err(err) => Err(err.to_string()),
    }
}

fn redact_host_orchestrator_markers(value: &Value) -> Value {
    match value {
        Value::String(s) => {
            let low = s.to_ascii_lowercase();
            if low.contains("t3 code") || low.contains("t3 code (beta)") {
                Value::String("<read-only host orchestrator target>".into())
            } else {
                value.clone()
            }
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_host_orchestrator_markers).collect()),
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
    let root_path = Path::new(root);
    check_forbidden_scan_root(root, root_path)?;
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
    let p = Path::new(path);
    check_forbidden_scan_root(path, p)?;
    let ignore = nexus_tools::fs_read::NexusIgnoreMatcher::load(workspace_root);
    let mut out = Vec::new();
    let searcher = GrepMatcher::new(pattern);
    if p.is_file() {
        if !ignore.as_ref().is_some_and(|m| m.is_ignored(p)) {
            grep_file(p.parent().unwrap_or(p), p, &searcher, &mut out, 10_000, budget);
        }
        Ok(GrepWalkMatches {
            matches: out,
            truncated: budget.truncated,
        })
    } else if p.is_dir() {
        if !ignore.as_ref().is_some_and(|m| m.is_ignored(p)) {
            collect_grep_matches(p, p, &searcher, ignore.as_ref(), &mut out, 10_000, budget);
        }
        Ok(GrepWalkMatches {
            matches: out,
            truncated: budget.truncated,
        })
    } else {
        Err(format!("grep path not found: {path}"))
    }
}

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
    let p = Path::new(path);
    if let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(p, content).map_err(|e| e.to_string())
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
}

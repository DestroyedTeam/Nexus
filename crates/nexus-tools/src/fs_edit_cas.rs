//! `fs_edit_cas`: Multi-File Optimistic BLAKE3 CAS + Lexicographical Path-Lock 2PC Atomic Engine.
//!
//! Combines:
//! - `oh-my-pi` Hashline single-file short-hash anchored edits (`HashlineEditOp`)
//! - `codex-apply-patch` 4-tier tolerant sequence hunks (`SearchReplaceHunk`)
//! - Deadlock-free lexicographical canonical path locking (`LexicographicalPathLockTable`)
//! - Write-ahead `EffectIntent` (`EffectIntentWalSink`) + staged `sync_all` temp files + permission preservation
//! - 100% deterministic reverse-order rollback on ANY mid-commit conflict or fault (`GT-02`)
//! - Automatic post-write 150ms LSP Diagnostics attachment (`CodeIntelEngine`)

use crate::code_intel::{CodeIntelEngine, LspDiagnostic};
use crate::error::ToolError;
use crate::fs_read::{check_nexusignore, resolve_confined_path};
use crate::hashline::{DEFAULT_RELOCATION_WINDOW, HashlineEditOp, apply_hashline_ops};
use crate::seek_sequence::{MatchTier, SearchReplaceHunk, apply_tolerant_hunks};
use async_trait::async_trait;
use nexus_types::{EffectCommit, EffectId, EffectIntent, SessionId};
use parking_lot::Mutex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::Permissions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileEditMutation {
    /// Create a brand-new file (fails if the file already exists on disk).
    Create { path: String, content: String },
    /// Delete an existing file verified by `expected_blake3`.
    Delete {
        path: String,
        expected_blake3: String,
    },
    /// Apply `oh-my-pi` Hashline span operations verified by `expected_blake3`.
    Hashline {
        path: String,
        expected_blake3: String,
        ops: Vec<HashlineEditOp>,
        relocation_window: Option<usize>,
    },
    /// Apply 4-tier `codex-apply-patch` search/replace hunks verified by `expected_blake3`.
    TolerantPatch {
        path: String,
        expected_blake3: String,
        hunks: Vec<SearchReplaceHunk>,
    },
    /// Replace full file contents verified by `expected_blake3`.
    ReplaceFull {
        path: String,
        expected_blake3: String,
        content: String,
    },
}

impl FileEditMutation {
    pub fn path(&self) -> &str {
        match self {
            Self::Create { path, .. }
            | Self::Delete { path, .. }
            | Self::Hashline { path, .. }
            | Self::TolerantPatch { path, .. }
            | Self::ReplaceFull { path, .. } => path,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FsEditBatchRequest {
    pub session_id: SessionId,
    pub superstep: u64,
    pub idempotency_key: String,
    pub mutations: Vec<FileEditMutation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PerFileCommitSummary {
    pub path: String,
    pub pre_blake3: Option<String>,
    pub post_blake3: Option<String>,
    pub unified_diff: String,
    pub relocated_hashlines: usize,
    pub match_tiers: Vec<MatchTier>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FsEditBatchReceipt {
    pub tx_id: String,
    pub intent: EffectIntent,
    pub commit: EffectCommit,
    pub files: Vec<PerFileCommitSummary>,
    pub lsp_diagnostics: Vec<LspDiagnostic>,
    pub lsp_diagnostics_timed_out: bool,
}

/// Write-ahead WAL hook invoked strictly BEFORE Phase 2 mutates any target path on disk,
/// allowing `T1` (`nexusd`) to persist `EffectIntent` synchronously before commit.
#[async_trait]
pub trait EffectIntentWalSink: Send + Sync {
    async fn record_intent_before_commit(&self, intent: &EffectIntent) -> Result<(), ToolError>;
}

/// Optional test/chaos observer invoked during Phase 2 right after file `index` commits on disk.
pub trait CommitPhaseObserver: Send + Sync {
    fn after_file_committed(&self, committed_index: usize, canonical_path: &Path);
}

/// Process-wide deadlock-free lexicographical canonical path lock manager.
#[derive(Default, Clone)]
pub struct LexicographicalPathLockTable {
    locks: Arc<Mutex<BTreeMap<PathBuf, Arc<AsyncMutex<()>>>>>,
}

impl LexicographicalPathLockTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acquires async mutex guards in strict ascending `PathBuf` order to prevent AB-BA deadlocks.
    pub async fn acquire_sorted(&self, paths: &BTreeSet<PathBuf>) -> Vec<OwnedMutexGuard<()>> {
        let mutexes: Vec<Arc<AsyncMutex<()>>> = {
            let mut map = self.locks.lock();
            paths
                .iter()
                .map(|p| {
                    map.entry(p.clone())
                        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                        .clone()
                })
                .collect()
        };
        let mut guards = Vec::with_capacity(mutexes.len());
        for m in mutexes {
            guards.push(m.lock_owned().await);
        }
        guards
    }
}

struct PreparedOp {
    rel_path: String,
    canonical_path: PathBuf,
    existed_before: bool,
    pre_bytes: Option<Vec<u8>>,
    pre_blake3: Option<String>,
    pre_permissions: Option<Permissions>,
    post_bytes: Option<Vec<u8>>,
    post_blake3: Option<String>,
    staged_tmp_path: Option<PathBuf>,
    created_dirs: Vec<PathBuf>,
    unified_diff: String,
    relocated_hashlines: usize,
    match_tiers: Vec<MatchTier>,
}

type CustomPathResolver = Arc<dyn Fn(&str) -> Result<PathBuf, ToolError> + Send + Sync>;

pub struct FsEditCasEngine {
    workspace_root: PathBuf,
    lock_table: LexicographicalPathLockTable,
    code_intel: Option<Arc<CodeIntelEngine>>,
    intent_wal_sink: Option<Arc<dyn EffectIntentWalSink>>,
    observer: Option<Arc<dyn CommitPhaseObserver>>,
    path_resolver: Option<CustomPathResolver>,
}

impl FsEditCasEngine {
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            lock_table: LexicographicalPathLockTable::new(),
            code_intel: None,
            intent_wal_sink: None,
            observer: None,
            path_resolver: None,
        }
    }

    pub fn with_path_resolver(mut self, resolver: CustomPathResolver) -> Self {
        self.path_resolver = Some(resolver);
        self
    }

    pub fn with_shared_lock_table(mut self, table: LexicographicalPathLockTable) -> Self {
        self.lock_table = table;
        self
    }

    pub fn with_code_intel(mut self, intel: Arc<CodeIntelEngine>) -> Self {
        self.code_intel = Some(intel);
        self
    }

    pub fn with_intent_wal_sink(mut self, sink: Arc<dyn EffectIntentWalSink>) -> Self {
        self.intent_wal_sink = Some(sink);
        self
    }

    pub fn with_commit_observer(mut self, observer: Arc<dyn CommitPhaseObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    pub async fn execute_batch(
        &self,
        req: &FsEditBatchRequest,
    ) -> Result<FsEditBatchReceipt, ToolError> {
        if req.mutations.is_empty() {
            return Err(ToolError::PatchMatchFailed {
                path: "<fs_edit_cas>".to_string(),
                snippet: "mutations must be a non-empty JSON array".to_string(),
            });
        }
        for mutation in &req.mutations {
            match mutation {
                FileEditMutation::Hashline { ops, .. } if ops.is_empty() => {
                    return Err(ToolError::PatchMatchFailed {
                        path: mutation.path().to_string(),
                        snippet: "hashline `ops` must be a non-empty JSON array".to_string(),
                    });
                }
                FileEditMutation::TolerantPatch { hunks, .. } if hunks.is_empty() => {
                    return Err(ToolError::PatchMatchFailed {
                        path: mutation.path().to_string(),
                        snippet: "seek_sequence `hunks` must be a non-empty JSON array".to_string(),
                    });
                }
                _ => {}
            }
        }
        let tx_id = format!("tx_{}", ulid::Ulid::new());

        // Step 0: Resolve confined canonical paths & reject duplicate target paths.
        let mut resolved_targets: Vec<(String, PathBuf)> = Vec::with_capacity(req.mutations.len());
        let mut sorted_unique_paths = BTreeSet::new();
        for m in &req.mutations {
            let canon = if let Some(ref resolver) = self.path_resolver {
                resolver(m.path())?
            } else {
                resolve_confined_path(&self.workspace_root, m.path())?
            };
            let ws_canon = std::fs::canonicalize(&self.workspace_root)
                .unwrap_or_else(|_| self.workspace_root.clone());
            if canon == ws_canon.join(".nexusignore") {
                return Err(ToolError::NexusIgnoreDenied(canon));
            }
            if canon.starts_with(&ws_canon) {
                check_nexusignore(&self.workspace_root, &canon)?;
            }
            if !sorted_unique_paths.insert(canon.clone()) {
                return Err(ToolError::DuplicatePathInBatch(m.path().to_string()));
            }
            resolved_targets.push((m.path().to_string(), canon));
        }

        // Step 1: Acquire per-path locks in strict lexicographical order (deadlock-free).
        let _guards = self.lock_table.acquire_sorted(&sorted_unique_paths).await;

        // Step 2 (Phase 1 — Prepare & Stage): Verify all CAS preconditions and write synced temp files.
        let mut prepared: Vec<PreparedOp> = Vec::with_capacity(req.mutations.len());
        if let Err(prepare_err) =
            self.prepare_phase_one(&tx_id, &req.mutations, &resolved_targets, &mut prepared)
        {
            cleanup_staged_files(&prepared);
            return Err(prepare_err);
        }

        // Record write-ahead `EffectIntent` strictly BEFORE mutating any target path on disk.
        let mut pre_file_hashes = BTreeMap::new();
        for op in &prepared {
            pre_file_hashes.insert(
                op.rel_path.clone(),
                op.pre_blake3
                    .clone()
                    .unwrap_or_else(|| "ABSENT".to_string()),
            );
        }
        let intent = EffectIntent {
            effect_id: EffectId::new(),
            session_id: req.session_id.clone(),
            superstep: req.superstep,
            tool_name: "fs_edit_cas".to_string(),
            idempotency_key: req.idempotency_key.clone(),
            pre_file_hashes,
            payload_summary: format!("{} file mutation(s) in {tx_id}", prepared.len()),
            recorded_at_ms: now_ms(),
        };

        if let Some(wal_sink) = &self.intent_wal_sink
            && let Err(wal_err) = wal_sink.record_intent_before_commit(&intent).await
        {
            cleanup_staged_files(&prepared);
            return Err(wal_err);
        }

        // Step 3 (Phase 2 — Re-verify CAS & Atomic Commit with Reverse-Order Rollback).
        for i in 0..prepared.len() {
            let step_result = self.commit_single_op(&prepared[i]);
            if let Err(cause_err) = step_result {
                let cause = cause_err.to_string();
                let failed_path = prepared[i].rel_path.clone();
                // Roll back committed indices `0..i` in STRICT REVERSE ORDER (`i-1` down to `0`).
                self.rollback_reverse(&tx_id, &prepared[..i]);
                cleanup_staged_files(&prepared[i..]);
                let rollback_verified = verify_pre_state_restored(&prepared[..i]);
                return Err(ToolError::RollbackTriggered {
                    failed_index: i,
                    failed_path,
                    cause,
                    rolled_back_count: i,
                    rollback_verified,
                });
            }
            if let Some(obs) = &self.observer {
                obs.after_file_committed(i, &prepared[i].canonical_path);
            }
        }

        // Step 4: Collect post-write LSP diagnostics within the 150ms budget.
        let mut written_for_lsp: Vec<(String, String)> = Vec::new();
        let mut post_file_hashes = BTreeMap::new();
        let mut summaries = Vec::with_capacity(prepared.len());

        for op in prepared {
            post_file_hashes.insert(
                op.rel_path.clone(),
                op.post_blake3
                    .clone()
                    .unwrap_or_else(|| "DELETED".to_string()),
            );
            if let Some(bytes) = &op.post_bytes
                && let Ok(utf8) = std::str::from_utf8(bytes)
            {
                if let Some(intel) = &self.code_intel {
                    let _ = intel.index_source_symbols(&op.rel_path, utf8);
                }
                written_for_lsp.push((op.rel_path.clone(), utf8.to_string()));
            }
            summaries.push(PerFileCommitSummary {
                path: op.rel_path,
                pre_blake3: op.pre_blake3,
                post_blake3: op.post_blake3,
                unified_diff: op.unified_diff,
                relocated_hashlines: op.relocated_hashlines,
                match_tiers: op.match_tiers,
            });
        }

        let (lsp_diagnostics, lsp_diagnostics_timed_out) = if let Some(intel) = &self.code_intel {
            intel.collect_post_write_diagnostics(&written_for_lsp).await
        } else {
            (Vec::new(), false)
        };

        let has_lsp_errors = lsp_diagnostics
            .iter()
            .any(|d| d.severity == crate::code_intel::DiagnosticSeverity::Error);

        let commit = EffectCommit {
            effect_id: intent.effect_id.clone(),
            succeeded: true,
            goal_verified: !has_lsp_errors,
            post_file_hashes,
            outcome_blob_hash: None,
            completed_at_ms: now_ms(),
        };

        Ok(FsEditBatchReceipt {
            tx_id,
            intent,
            commit,
            files: summaries,
            lsp_diagnostics,
            lsp_diagnostics_timed_out,
        })
    }

    fn prepare_phase_one(
        &self,
        tx_id: &str,
        mutations: &[FileEditMutation],
        targets: &[(String, PathBuf)],
        prepared: &mut Vec<PreparedOp>,
    ) -> Result<(), ToolError> {
        for (idx, (mutation, (rel_path, canon_path))) in
            mutations.iter().zip(targets.iter()).enumerate()
        {
            match mutation {
                FileEditMutation::Create { content, .. } => {
                    if canon_path.exists() {
                        return Err(ToolError::FileAlreadyExists(canon_path.clone()));
                    }
                    let created_dirs = ensure_parent_dirs(canon_path)?;
                    validate_new_text(rel_path, None, content)?;
                    let post_bytes = content.as_bytes().to_vec();
                    let post_blake3 = Some(blake3::hash(&post_bytes).to_hex().to_string());
                    let staged =
                        write_synced_stage_file(canon_path, tx_id, idx, &post_bytes, None)?;
                    let diff = compute_unified_diff(rel_path, "", content);
                    prepared.push(PreparedOp {
                        rel_path: rel_path.clone(),
                        canonical_path: canon_path.clone(),
                        existed_before: false,
                        pre_bytes: None,
                        pre_blake3: None,
                        pre_permissions: None,
                        post_bytes: Some(post_bytes),
                        post_blake3,
                        staged_tmp_path: Some(staged),
                        created_dirs,
                        unified_diff: diff,
                        relocated_hashlines: 0,
                        match_tiers: Vec::new(),
                    });
                }
                FileEditMutation::Delete {
                    expected_blake3, ..
                } => {
                    let (pre_bytes, actual_hash, perms) =
                        read_and_verify_cas(rel_path, canon_path, expected_blake3)?;
                    let pre_text = String::from_utf8_lossy(&pre_bytes);
                    let diff = compute_unified_diff(rel_path, &pre_text, "");
                    prepared.push(PreparedOp {
                        rel_path: rel_path.clone(),
                        canonical_path: canon_path.clone(),
                        existed_before: true,
                        pre_bytes: Some(pre_bytes),
                        pre_blake3: Some(actual_hash),
                        pre_permissions: Some(perms),
                        post_bytes: None,
                        post_blake3: None,
                        staged_tmp_path: None,
                        created_dirs: Vec::new(),
                        unified_diff: diff,
                        relocated_hashlines: 0,
                        match_tiers: Vec::new(),
                    });
                }
                FileEditMutation::Hashline {
                    expected_blake3,
                    ops,
                    relocation_window,
                    ..
                } => {
                    let (pre_bytes, actual_hash, perms) =
                        read_and_verify_cas(rel_path, canon_path, expected_blake3)?;
                    let pre_text = std::str::from_utf8(&pre_bytes)
                        .map_err(|_| ToolError::BinaryFileUnsupported(canon_path.clone()))?;
                    let report = apply_hashline_ops(
                        rel_path,
                        pre_text,
                        ops,
                        relocation_window.unwrap_or(DEFAULT_RELOCATION_WINDOW),
                    )?;
                    validate_new_text(rel_path, Some(pre_text), &report.new_content)?;
                    let post_bytes = report.new_content.as_bytes().to_vec();
                    let post_blake3 = Some(blake3::hash(&post_bytes).to_hex().to_string());
                    let staged =
                        write_synced_stage_file(canon_path, tx_id, idx, &post_bytes, Some(&perms))?;
                    let diff = compute_unified_diff(rel_path, pre_text, &report.new_content);
                    prepared.push(PreparedOp {
                        rel_path: rel_path.clone(),
                        canonical_path: canon_path.clone(),
                        existed_before: true,
                        pre_bytes: Some(pre_bytes),
                        pre_blake3: Some(actual_hash),
                        pre_permissions: Some(perms),
                        post_bytes: Some(post_bytes),
                        post_blake3,
                        staged_tmp_path: Some(staged),
                        created_dirs: Vec::new(),
                        unified_diff: diff,
                        relocated_hashlines: report.relocated_ops,
                        match_tiers: Vec::new(),
                    });
                }
                FileEditMutation::TolerantPatch {
                    expected_blake3,
                    hunks,
                    ..
                } => {
                    let (pre_bytes, actual_hash, perms) =
                        read_and_verify_cas(rel_path, canon_path, expected_blake3)?;
                    let pre_text = std::str::from_utf8(&pre_bytes)
                        .map_err(|_| ToolError::BinaryFileUnsupported(canon_path.clone()))?;
                    let report = apply_tolerant_hunks(rel_path, pre_text, hunks)?;
                    validate_new_text(rel_path, Some(pre_text), &report.new_content)?;
                    let post_bytes = report.new_content.as_bytes().to_vec();
                    let post_blake3 = Some(blake3::hash(&post_bytes).to_hex().to_string());
                    let staged =
                        write_synced_stage_file(canon_path, tx_id, idx, &post_bytes, Some(&perms))?;
                    let diff = compute_unified_diff(rel_path, pre_text, &report.new_content);
                    prepared.push(PreparedOp {
                        rel_path: rel_path.clone(),
                        canonical_path: canon_path.clone(),
                        existed_before: true,
                        pre_bytes: Some(pre_bytes),
                        pre_blake3: Some(actual_hash),
                        pre_permissions: Some(perms),
                        post_bytes: Some(post_bytes),
                        post_blake3,
                        staged_tmp_path: Some(staged),
                        created_dirs: Vec::new(),
                        unified_diff: diff,
                        relocated_hashlines: 0,
                        match_tiers: report.tiers_used,
                    });
                }
                FileEditMutation::ReplaceFull {
                    expected_blake3,
                    content,
                    ..
                } => {
                    let (pre_bytes, actual_hash, perms) =
                        read_and_verify_cas(rel_path, canon_path, expected_blake3)?;
                    if content.contains("... existing code ...")
                        || content.contains("... existing code…")
                    {
                        return Err(ToolError::PatchMatchFailed {
                            path: rel_path.clone(),
                            snippet: "lazy-elision placeholder is not valid replacement content"
                                .into(),
                        });
                    }
                    let pre_text = std::str::from_utf8(&pre_bytes)
                        .map_err(|_| ToolError::BinaryFileUnsupported(canon_path.clone()))?;
                    let content = preserve_newline_and_bom(&pre_bytes, content);
                    validate_new_text(rel_path, Some(pre_text), &content)?;
                    let post_bytes = content.as_bytes().to_vec();
                    let post_blake3 = Some(blake3::hash(&post_bytes).to_hex().to_string());
                    let staged =
                        write_synced_stage_file(canon_path, tx_id, idx, &post_bytes, Some(&perms))?;
                    let diff = compute_unified_diff(rel_path, pre_text, &content);
                    prepared.push(PreparedOp {
                        rel_path: rel_path.clone(),
                        canonical_path: canon_path.clone(),
                        existed_before: true,
                        pre_bytes: Some(pre_bytes),
                        pre_blake3: Some(actual_hash),
                        pre_permissions: Some(perms),
                        post_bytes: Some(post_bytes),
                        post_blake3,
                        staged_tmp_path: Some(staged),
                        created_dirs: Vec::new(),
                        unified_diff: diff,
                        relocated_hashlines: 0,
                        match_tiers: Vec::new(),
                    });
                }
            }
        }
        Ok(())
    }

    fn commit_single_op(&self, op: &PreparedOp) -> Result<(), ToolError> {
        if op.existed_before {
            let expected = op.pre_blake3.as_deref().unwrap_or("");
            let disk_bytes = std::fs::read(&op.canonical_path)
                .map_err(|_| ToolError::FileNotFound(op.canonical_path.clone()))?;
            let actual = blake3::hash(&disk_bytes).to_hex().to_string();
            if actual != expected {
                return Err(ToolError::CasMismatch {
                    path: op.rel_path.clone(),
                    expected: expected.to_string(),
                    actual,
                });
            }
        } else if op.canonical_path.exists() {
            return Err(ToolError::FileAlreadyExists(op.canonical_path.clone()));
        }

        match &op.staged_tmp_path {
            Some(staged) => {
                std::fs::rename(staged, &op.canonical_path)?;
            }
            None => {
                std::fs::remove_file(&op.canonical_path)?;
            }
        }
        Ok(())
    }

    fn rollback_reverse(&self, tx_id: &str, committed_prefix: &[PreparedOp]) {
        for (rev_idx, op) in committed_prefix.iter().enumerate().rev() {
            match (&op.existed_before, &op.pre_bytes) {
                (false, _) => {
                    let _ = std::fs::remove_file(&op.canonical_path);
                    for dir in op.created_dirs.iter().rev() {
                        let _ = std::fs::remove_dir(dir);
                    }
                }
                (true, Some(original_bytes)) => {
                    if let Ok(rb_tmp) = write_synced_rollback_file(
                        &op.canonical_path,
                        tx_id,
                        rev_idx,
                        original_bytes,
                        op.pre_permissions.as_ref(),
                    ) {
                        let _ = std::fs::rename(&rb_tmp, &op.canonical_path);
                    }
                }
                (true, None) => {}
            }
        }
    }
}

fn read_and_verify_cas(
    rel_path: &str,
    canon_path: &Path,
    expected_blake3: &str,
) -> Result<(Vec<u8>, String, Permissions), ToolError> {
    let meta = std::fs::metadata(canon_path)
        .map_err(|_| ToolError::FileNotFound(canon_path.to_path_buf()))?;
    let perms = meta.permissions();
    let bytes = std::fs::read(canon_path)?;
    let actual = blake3::hash(&bytes).to_hex().to_string();
    let expected_norm = expected_blake3.trim().to_ascii_lowercase();
    if actual != expected_norm {
        return Err(ToolError::CasMismatch {
            path: rel_path.to_string(),
            expected: expected_norm,
            actual,
        });
    }
    Ok((bytes, actual, perms))
}

pub fn validate_new_text(path: &str, old: Option<&str>, new: &str) -> Result<(), ToolError> {
    if new.contains("... existing code ...") || new.contains("... existing code…") {
        return Err(ToolError::PatchMatchFailed { path: path.to_string(), snippet: "lazy-elision placeholder is not valid replacement content".into() });
    }
    if new.contains('\u{fffd}') && !old.is_some_and(|text| text.contains('\u{fffd}')) {
        return Err(ToolError::PatchMatchFailed { path: path.to_string(), snippet: "new U+FFFD replacement character is not allowed".into() });
    }
    Ok(())
}

fn preserve_newline_and_bom(original: &[u8], replacement: &str) -> String {
    let had_bom = original.starts_with(&[0xef, 0xbb, 0xbf]);
    let old_text = std::str::from_utf8(original).unwrap_or("");
    let old_crlf = old_text.contains("\r\n");
    let replacement = replacement.strip_prefix('\u{feff}').unwrap_or(replacement);
    let normalized = replacement.replace("\r\n", "\n").replace('\r', "\n");
    let normalized = if old_crlf { normalized.replace('\n', "\r\n") } else { normalized };
    if had_bom { format!("\u{feff}{normalized}") } else { normalized }
}

fn ensure_parent_dirs(target: &Path) -> Result<Vec<PathBuf>, ToolError> {
    let mut missing = Vec::new();
    let mut cur = target.parent();
    while let Some(dir) = cur {
        if dir.exists() {
            break;
        }
        missing.push(dir.to_path_buf());
        cur = dir.parent();
    }
    missing.reverse();
    for dir in &missing {
        std::fs::create_dir(dir)?;
    }
    Ok(missing)
}

fn write_synced_stage_file(
    target: &Path,
    tx_id: &str,
    idx: usize,
    bytes: &[u8],
    perms: Option<&Permissions>,
) -> Result<PathBuf, ToolError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let tmp_name = format!(".nexus-stage-{tx_id}-{idx}.tmp");
    let tmp_path = parent.join(tmp_name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    file.write_all(bytes)?;
    if let Some(p) = perms {
        file.set_permissions(p.clone())?;
    }
    file.sync_all()?;
    Ok(tmp_path)
}

fn write_synced_rollback_file(
    target: &Path,
    tx_id: &str,
    idx: usize,
    bytes: &[u8],
    perms: Option<&Permissions>,
) -> Result<PathBuf, ToolError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let tmp_name = format!(".nexus-rollback-{tx_id}-{idx}.tmp");
    let tmp_path = parent.join(tmp_name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp_path)?;
    file.write_all(bytes)?;
    if let Some(p) = perms {
        file.set_permissions(p.clone())?;
    }
    file.sync_all()?;
    Ok(tmp_path)
}

fn cleanup_staged_files(ops: &[PreparedOp]) {
    // Pass 1: delete all temporary stage files first so newly created directories become empty.
    for op in ops {
        if let Some(staged) = &op.staged_tmp_path {
            let _ = std::fs::remove_file(staged);
        }
    }
    // Pass 2: remove newly created directories in reverse creation order.
    for op in ops.iter().rev() {
        if !op.existed_before && !op.canonical_path.exists() {
            for dir in op.created_dirs.iter().rev() {
                let _ = std::fs::remove_dir(dir);
            }
        }
    }
}

fn verify_pre_state_restored(ops: &[PreparedOp]) -> bool {
    for op in ops {
        if !op.existed_before {
            if op.canonical_path.exists() {
                return false;
            }
        } else {
            let Some(expected) = &op.pre_blake3 else {
                return false;
            };
            let Ok(disk) = std::fs::read(&op.canonical_path) else {
                return false;
            };
            if blake3::hash(&disk).to_hex().as_str() != expected {
                return false;
            }
        }
    }
    true
}

fn compute_unified_diff(path_label: &str, old: &str, new: &str) -> String {
    similar::TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{path_label}"), &format!("b/{path_label}"))
        .to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn empty_mutation_batch_is_rejected_before_touching_disk() {
        let engine = FsEditCasEngine::new(std::env::temp_dir());
        let error = engine
            .execute_batch(&FsEditBatchRequest {
                session_id: SessionId("ses_test".into()),
                superstep: 1,
                idempotency_key: "test".into(),
                mutations: Vec::new(),
            })
            .await
            .expect_err("empty mutations must fail");
        assert!(error.to_string().contains("mutations"));
    }
}

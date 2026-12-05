//! Clean-Room `ContextSlice` SubAgent Scheduler.
//!
//! Enforces:
//! - Zero implicit parent conversation history inheritance (`ContextSlice` `<= 4,000` tokens).
//! - Strict `max_subagent_depth = 1` (no recursive SubAgent storms).
//! - Concurrent disjoint `write_paths` lock isolation across parallel SubAgents.
//! - Output JSON Schema validation + `<= 1,200` inline token cap (oversized payloads externalized to BLAKE3 CAS).

use crate::GraphError;
use nexus_storage::SqliteStorage;
use nexus_types::{ContextSlice, SubAgentRequest, SubAgentResult, SubAgentRunId};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MAX_SUBAGENT_DEPTH: u8 = 1;
pub const MAX_DYNAMIC_SUBAGENT_DEPTH: u8 = 6;
pub const MAX_CONTEXT_SLICE_TOKENS: u32 = 4_000;
pub const MAX_SUBAGENT_INLINE_OUTPUT_TOKENS: u32 = 1_200;

/// Validates a target SubAgent recursion `depth` against a dynamic governance `max_depth` (`1..=6`).
pub fn validate_subagent_depth(depth: u8, max_depth: u8) -> Result<(), GraphError> {
    let effective_max = max_depth.clamp(1, MAX_DYNAMIC_SUBAGENT_DEPTH);
    if depth == 0 || depth > effective_max {
        return Err(GraphError::SubAgentDepthExceeded {
            depth,
            max: effective_max,
        });
    }
    Ok(())
}

pub fn estimate_tokens_conservative(text: &str) -> u32 {
    let mut ascii_bytes = 0usize;
    let mut non_ascii_chars = 0usize;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii_bytes += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    (ascii_bytes.div_ceil(4) + non_ascii_chars) as u32
}

pub fn estimate_context_slice_tokens(slice: &ContextSlice) -> u32 {
    let mut total = estimate_tokens_conservative(&slice.objective);
    for fact in &slice.explicit_facts {
        total += estimate_tokens_conservative(fact);
    }
    for snippet in &slice.memory_snippets {
        total += estimate_tokens_conservative(snippet);
    }
    for fref in &slice.file_refs {
        total += estimate_tokens_conservative(&fref.path) + 8;
    }
    total
}

#[derive(Default)]
pub struct CleanRoomSubAgentScheduler {
    /// Active normalized write path prefixes -> owning `SubAgentRunId`
    active_write_locks: Arc<Mutex<BTreeMap<PathBuf, SubAgentRunId>>>,
}

impl CleanRoomSubAgentScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates Clean-Room isolation rules (with default `MAX_SUBAGENT_DEPTH`), acquires disjoint
    /// write locks, runs `executor` under `req.timeout_ms`, validates `output_schema`, and caps
    /// output to `<= 1,200` tokens.
    pub async fn dispatch<F, Fut>(
        &self,
        caller_depth: u8,
        req: SubAgentRequest,
        storage: &SqliteStorage,
        executor: F,
    ) -> Result<SubAgentResult, GraphError>
    where
        F: FnOnce(SubAgentRequest) -> Fut,
        Fut: Future<Output = Result<SubAgentResult, GraphError>>,
    {
        self.dispatch_with_max_depth(caller_depth, MAX_SUBAGENT_DEPTH, req, storage, executor)
            .await
    }

    /// Validates Clean-Room isolation rules with a dynamic governance `max_depth` (`1..=6`),
    /// acquires disjoint write locks, runs `executor` under `req.timeout_ms`, validates
    /// `output_schema`, and caps output to `<= 1,200` tokens.
    pub async fn dispatch_with_max_depth<F, Fut>(
        &self,
        caller_depth: u8,
        max_depth: u8,
        req: SubAgentRequest,
        storage: &SqliteStorage,
        executor: F,
    ) -> Result<SubAgentResult, GraphError>
    where
        F: FnOnce(SubAgentRequest) -> Fut,
        Fut: Future<Output = Result<SubAgentResult, GraphError>>,
    {
        let next_depth = caller_depth.saturating_add(1);
        validate_subagent_depth(next_depth, max_depth)?;

        if req.context_slice.max_input_tokens > MAX_CONTEXT_SLICE_TOKENS {
            return Err(GraphError::ContextSliceBudgetExceeded {
                actual: req.context_slice.max_input_tokens,
                max: MAX_CONTEXT_SLICE_TOKENS,
            });
        }
        let slice_tokens = estimate_context_slice_tokens(&req.context_slice);
        let effective_cap = req
            .context_slice
            .max_input_tokens
            .min(MAX_CONTEXT_SLICE_TOKENS);
        if slice_tokens > effective_cap {
            return Err(GraphError::ContextSliceBudgetExceeded {
                actual: slice_tokens,
                max: effective_cap,
            });
        }

        let normalized_writes: Vec<PathBuf> = req
            .write_paths
            .iter()
            .map(|p| normalize_rel_or_abs_path(Path::new(p)))
            .collect();

        let _write_guard = WritePathLease::acquire(
            self.active_write_locks.clone(),
            &req.run_id,
            &normalized_writes,
        )?;

        let expected_schema = req.output_schema.clone();
        let timeout_dur = Duration::from_millis(req.timeout_ms.max(1));
        let started = Instant::now();

        let mut result = tokio::time::timeout(timeout_dur, executor(req))
            .await
            .map_err(|_| GraphError::SubAgentTimeout(timeout_dur.as_millis() as u64))??;

        if result.duration_ms == 0 {
            result.duration_ms = started.elapsed().as_millis() as u64;
        }

        if let Some(schema) = &expected_schema {
            validate_minimal_json_schema(&result.structured_output, schema)?;
        }

        // Enforce <= 1,200 inline output token budget by spilling oversized output into BLAKE3 CAS!
        let serialized = serde_json::to_string(&result.structured_output)?;
        let out_tokens = estimate_tokens_conservative(&serialized);
        if out_tokens > MAX_SUBAGENT_INLINE_OUTPUT_TOKENS {
            let blob_hash = storage.cas().put(serialized.as_bytes())?;
            result.artifact_blobs.push(blob_hash.clone());
            let preview_chars: String = serialized.chars().take(600).collect();
            result.structured_output = json!({
                "_externalized_cas_blob": blob_hash,
                "_original_estimated_tokens": out_tokens,
                "preview": preview_chars,
            });
        }

        Ok(result)
    }
}

struct WritePathLease {
    table: Arc<Mutex<BTreeMap<PathBuf, SubAgentRunId>>>,
    acquired: Vec<PathBuf>,
}

impl WritePathLease {
    fn acquire(
        table: Arc<Mutex<BTreeMap<PathBuf, SubAgentRunId>>>,
        run_id: &SubAgentRunId,
        paths: &[PathBuf],
    ) -> Result<Self, GraphError> {
        if paths.is_empty() {
            return Ok(Self {
                table,
                acquired: Vec::new(),
            });
        }
        let mut guard = table.lock();
        for candidate in paths {
            for (existing_path, holder) in guard.iter() {
                if paths_overlap(candidate, existing_path) {
                    return Err(GraphError::OverlappingSubAgentWritePaths {
                        requested: candidate.to_string_lossy().into_owned(),
                        conflicting: existing_path.to_string_lossy().into_owned(),
                        holder: holder.clone(),
                    });
                }
            }
        }
        let mut acquired = Vec::with_capacity(paths.len());
        for p in paths {
            guard.insert(p.clone(), run_id.clone());
            acquired.push(p.clone());
        }
        drop(guard);
        Ok(Self { table, acquired })
    }
}

impl Drop for WritePathLease {
    fn drop(&mut self) {
        if !self.acquired.is_empty() {
            let mut guard = self.table.lock();
            for p in &self.acquired {
                guard.remove(p);
            }
        }
    }
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    a == b || a.starts_with(b) || b.starts_with(a)
}

fn normalize_rel_or_abs_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn validate_minimal_json_schema(instance: &Value, schema: &Value) -> Result<(), GraphError> {
    let Some(schema_obj) = schema.as_object() else {
        return Ok(());
    };
    if let Some(expected_type) = schema_obj.get("type").and_then(Value::as_str) {
        let matches = match expected_type {
            "object" => instance.is_object(),
            "array" => instance.is_array(),
            "string" => instance.is_string(),
            "number" => instance.is_number(),
            "integer" => instance.is_i64() || instance.is_u64(),
            "boolean" => instance.is_boolean(),
            "null" => instance.is_null(),
            _ => true,
        };
        if !matches {
            return Err(GraphError::OutputSchemaViolation(format!(
                "expected JSON type '{expected_type}', got {instance}"
            )));
        }
    }
    if let Some(req_arr) = schema_obj.get("required").and_then(Value::as_array)
        && let Some(inst_obj) = instance.as_object()
    {
        for key_val in req_arr {
            if let Some(key) = key_val.as_str()
                && !inst_obj.contains_key(key)
            {
                return Err(GraphError::OutputSchemaViolation(format!(
                    "missing required schema property '{key}'"
                )));
            }
        }
    }
    Ok(())
}

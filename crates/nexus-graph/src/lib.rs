//! `nexus-graph`: Elastic Rust `StateGraph` (`FastLoop` ⇄ `ParallelFanOut` / `BoundedVerifyRepairLoop`),
//! `Arc` Copy-on-Write state (`CowSequence`), two-phase `EffectIntent/EffectCommit` crash recovery,
//! and Clean-Room `ContextSlice` SubAgent scheduler.

pub mod effects;
pub mod observer;
pub mod reorient;
pub mod runtime;
pub mod state;
pub mod subagent;

pub use effects::{
    CrashRecoveryEngine, EffectRecoveryPayload, IdempotentExecutionOutcome,
    InflightRecoveryOutcome, execute_idempotent_effect,
};
pub use observer::{
    DiagnosticCircuitBreaker, GraphTransition, GraphTransitionSink, NoopTransitionSink,
    RecordingTransitionSink, phase, run_fast_loop_observed,
};
pub use reorient::{
    ActionObservation, CourseCorrection, DEFAULT_CHECKPOINT_CADENCE_STEPS, DriftAction,
    MAX_AUTO_PIVOTS, ObjectiveLedger, PhaseCheckpoint, ReorientationEngine, SemanticDriftVerdict,
};
pub use runtime::{
    ActStepOutput, BoxFuture, GraphRunOutcome, ReasonStepDecision, VerificationReport, VerifyRepairSummary,
    compute_diagnostic_fingerprint, run_bounded_verify_repair_loop, run_fast_loop,
    run_parallel_fan_out,
};
pub use state::{CowSequence, GraphState, GraphTurnItem};
pub use tokio_util::sync::CancellationToken;
pub use subagent::{
    CleanRoomSubAgentScheduler, MAX_CONTEXT_SLICE_TOKENS, MAX_DYNAMIC_SUBAGENT_DEPTH,
    MAX_SUBAGENT_DEPTH, MAX_SUBAGENT_INLINE_OUTPUT_TOKENS, estimate_context_slice_tokens,
    validate_minimal_json_schema, validate_subagent_depth,
};

use nexus_storage::StorageError;
use nexus_types::{EffectId, SubAgentRunId};
use thiserror::Error;

pub const CRATE_NAME: &str = "nexus-graph";

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("checkpoint not found: {0}")]
    CheckpointNotFound(String),

    #[error("exceeded max supersteps ({0})")]
    MaxSuperstepsExceeded(u64),

    #[error("unreconciled in-flight effect {effect_id} (key={idempotency_key}); run CrashRecoveryEngine first")]
    UnreconciledInflightEffect {
        effect_id: EffectId,
        idempotency_key: String,
    },

    #[error("circuit breaker tripped: identical failure fingerprint '{fingerprint}' repeated {occurrences} times")]
    CircuitBreakerRepeatedFailure {
        fingerprint: String,
        occurrences: u32,
    },

    #[error("verify-repair loop exhausted after {attempts} attempts: {last_diagnostics}")]
    VerifyRepairExhausted {
        attempts: u32,
        last_diagnostics: String,
    },

    #[error("SubAgent depth {depth} exceeds max_subagent_depth ({max})")]
    SubAgentDepthExceeded { depth: u8, max: u8 },

    #[error("ContextSlice token count {actual} exceeds Clean-Room limit {max}")]
    ContextSliceBudgetExceeded { actual: u32, max: u32 },

    #[error("SubAgent write path '{requested}' overlaps active lock '{conflicting}' held by {holder}")]
    OverlappingSubAgentWritePaths {
        requested: String,
        conflicting: String,
        holder: SubAgentRunId,
    },

    #[error("SubAgent timed out after {0} ms")]
    SubAgentTimeout(u64),

    #[error("SubAgent structured output failed JSON Schema validation: {0}")]
    OutputSchemaViolation(String),

    #[error("parallel branch join error: {0}")]
    JoinFailure(String),

    #[error("storage error: {0}")]
    Storage(#[from] StorageError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_storage::{SqliteStorage, StorageConfig};
    use nexus_types::{
        ApprovalId, ApprovalRequest, ConfigRiskLevel, ContextSlice, EffectCommit, EffectId,
        EffectIntent, FileSpanRef, ModelRole, SessionId, SubAgentRequest, SubAgentResult,
        SubAgentRunId,
    };
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    fn test_storage(tmp: &TempDir) -> SqliteStorage {
        SqliteStorage::open(StorageConfig {
            root_dir: tmp.path().join("db"),
            group_commit_interval_ms: 10,
            max_batch_size: 32,
            enforce_apfs: true,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn cow_state_fast_loop_interrupt_and_sub_50ms_time_travel_fork() {
        let tmp = TempDir::new().unwrap();
        let storage = test_storage(&tmp);
        let sid = SessionId::new();

        let mut initial = GraphState::new(sid.clone(), vec!["NO_GPL".into(), "RUST_2024".into()]);
        for i in 0..40 {
            initial.items.push(GraphTurnItem::UserPrompt {
                prompt: format!("turn {i}"),
            });
        }
        assert!(initial.items.shared_frozen_chunk_count() >= 1);

        let step = Arc::new(AtomicUsize::new(0));
        let step_clone = step.clone();
        let sid_for_apr = sid.clone();

        let outcome = run_fast_loop(
            &storage,
            initial,
            8,
            move |_st| {
                let cur = step_clone.fetch_add(1, Ordering::SeqCst);
                let sid_inner = sid_for_apr.clone();
                async move {
                    if cur == 0 {
                        Ok(ReasonStepDecision::Act {
                            thought: "inspecting workspace".into(),
                            action_plan: "fs_read Cargo.toml".into(),
                        })
                    } else {
                        Ok(ReasonStepDecision::Interrupt {
                            approval: ApprovalRequest {
                                approval_id: ApprovalId::new(),
                                session_id: sid_inner,
                                expected_state_rev: 3,
                                risk_level: ConfigRiskLevel::L1Sensitive,
                                title: "Approve MCP".into(),
                                summary: "Mount test MCP".into(),
                                diff_preview: None,
                                created_at_ms: 1000,
                                expires_at_ms: None,
                            },
                        })
                    }
                }
            },
            |_st, plan| async move {
                Ok(ActStepOutput {
                    summary: format!("ran {plan}"),
                    succeeded: true,
                    goal_verified: true,
                })
            },
            || 1_700_000_000,
        )
        .await
        .unwrap();

        let chk_id = match outcome {
            GraphRunOutcome::Interrupted { checkpoint_id, .. } => checkpoint_id,
            other => panic!("expected Interrupted outcome, got {other:?}"),
        };
        storage.flush().await.unwrap();

        // Time-Travel Fork into a fresh session ID in < 50ms (50,000 us)!
        let forked_sid = SessionId::new();
        let forked = GraphState::restore_or_fork(&storage, &chk_id, Some(forked_sid.clone())).unwrap();
        assert_eq!(forked.session_id, forked_sid);
        assert!(
            forked.metrics.checkpoint_restore_us < 50_000,
            "GT-04 checkpoint restore took {} us (>= 50ms)!",
            forked.metrics.checkpoint_restore_us
        );
        assert_eq!(*forked.pinned_constraints, vec!["NO_GPL", "RUST_2024"]);
    }

    #[tokio::test]
    async fn gt04_two_phase_effect_idempotency_and_kill9_zero_duplicate_recovery() {
        let tmp = TempDir::new().unwrap();
        let storage = test_storage(&tmp);
        let sid = SessionId::new();
        let webhook_counter = Arc::new(AtomicUsize::new(0));

        // 1. Execute effect once -> runs closure; re-run with same idempotency_key -> 0 duplicate execution!
        let payload = EffectRecoveryPayload::NonIdempotentExternal {
            target: "release_webhook".into(),
            operation: "publish_v1".into(),
        };
        for round in 0..2 {
            let c = webhook_counter.clone();
            let res = execute_idempotent_effect(
                &storage,
                &sid,
                1,
                "webhook.publish",
                "idem_release_step_4",
                BTreeMap::new(),
                &payload,
                1000 + round,
                move || async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(EffectCommit {
                        effect_id: EffectId::new(),
                        succeeded: true,
                        goal_verified: true,
                        post_file_hashes: BTreeMap::new(),
                        outcome_blob_hash: None,
                        completed_at_ms: 1005,
                    })
                },
            )
            .await
            .unwrap();
            if round == 0 {
                assert!(matches!(res, IdempotentExecutionOutcome::ExecutedFresh(_)));
            } else {
                assert!(matches!(res, IdempotentExecutionOutcome::CachedDuplicateHit(_)));
            }
        }
        assert_eq!(
            webhook_counter.load(Ordering::SeqCst),
            1,
            "idempotent ledger MUST prevent duplicate side effect execution"
        );

        // 2. Simulate `kill -9` mid-flight on BOTH a dirty fs_edit_cas AND a non-idempotent webhook!
        let target_file = tmp.path().join("lib.rs");
        let clean_src = b"pub fn original() -> i32 { 1 }\n";
        fs::write(&target_file, clean_src).unwrap();
        let pre_hash = blake3::hash(clean_src).to_hex().to_string();
        let backup_blob = storage.cas().put(clean_src).unwrap();

        // Corrupt file half-way as if crashed before 2PC finished
        fs::write(&target_file, b"pub fn CORRUPT_HALF_WRITE").unwrap();

        let fs_intent = EffectIntent {
            effect_id: EffectId::new(),
            session_id: sid.clone(),
            superstep: 2,
            tool_name: "fs_edit_cas".into(),
            idempotency_key: "idem_fs_crash_1".into(),
            pre_file_hashes: BTreeMap::from([(
                target_file.to_string_lossy().into_owned(),
                pre_hash,
            )]),
            payload_summary: serde_json::to_string(&EffectRecoveryPayload::FsEditCas {
                expected_post_hashes: BTreeMap::from([(
                    target_file.to_string_lossy().into_owned(),
                    blake3::hash(b"pub fn updated() -> i32 { 2 }\n").to_hex().to_string(),
                )]),
                pre_backup_blobs: BTreeMap::from([(
                    target_file.to_string_lossy().into_owned(),
                    Some(backup_blob),
                )]),
            })
            .unwrap(),
            recorded_at_ms: 2000,
        };
        storage.record_effect_intent(fs_intent).await.unwrap();

        let ext_intent = EffectIntent {
            effect_id: EffectId::new(),
            session_id: sid.clone(),
            superstep: 3,
            tool_name: "mcp.stripe.charge".into(),
            idempotency_key: "idem_webhook_crash_2".into(),
            pre_file_hashes: BTreeMap::new(),
            payload_summary: serde_json::to_string(&EffectRecoveryPayload::NonIdempotentExternal {
                target: "mcp.stripe".into(),
                operation: "charge".into(),
            })
            .unwrap(),
            recorded_at_ms: 2001,
        };
        storage.record_effect_intent(ext_intent).await.unwrap();

        // Run CrashRecoveryEngine after simulated restart -> dirty file rolled back, external call suspended (0 replays)!
        let recovered = CrashRecoveryEngine::recover_inflight_effects(&storage, None, &sid, 5, 3000)
            .await
            .unwrap();
        assert_eq!(recovered.len(), 2);
        assert_eq!(fs::read(&target_file).unwrap(), clean_src);
        assert!(recovered.iter().any(|r| matches!(
            r,
            InflightRecoveryOutcome::SuspendedExternalForHuman { .. }
        )));
    }

    #[tokio::test]
    async fn parallel_fanout_verify_repair_circuit_breaker_and_clean_room_subagent() {
        let tmp = TempDir::new().unwrap();
        let storage = test_storage(&tmp);

        // 1. ParallelFanOut merges deterministically in branch order (0, 1, 2) even when branch 0 sleeps longest!
        type TestBranch = Box<
            dyn FnOnce(CancellationToken) -> runtime::BoxFuture<'static, Result<String, GraphError>>
                + Send,
        >;
        let branches: Vec<TestBranch> = vec![
            Box::new(|_tok| {
                Box::pin(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                    Ok("branch-0".to_string())
                })
            }),
            Box::new(|_tok| Box::pin(async move { Ok("branch-1".to_string()) })),
            Box::new(|_tok| {
                Box::pin(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    Ok("branch-2".to_string())
                })
            }),
        ];
        let merged = run_parallel_fan_out(branches, |items| items.join(",")).await.unwrap();
        assert_eq!(merged, "branch-0,branch-1,branch-2");

        // 2. BoundedVerifyRepairLoop catches GT-07 false-positive (exit 0 with 0 assertions) AND trips fingerprint breaker!
        let trap_res = run_bounded_verify_repair_loop(
            5,
            2,
            |_attempt| async move {
                Ok(VerificationReport {
                    exit_code: 0,
                    executed_assertions: 0, // GT-07 skipped assertion trap!
                    skipped_all_checks: true,
                    raw_diagnostics: "running 0 tests ... test result: ok. 0 passed".into(),
                })
            },
            |_attempt, _rep| async move { Ok(()) },
        )
        .await;
        assert!(
            matches!(trap_res, Err(GraphError::CircuitBreakerRepeatedFailure { occurrences: 2, .. })),
            "GT-07 false positive + repeated diagnostic must trip circuit breaker on attempt 2!"
        );

        // 3. Clean-Room SubAgent: enforces depth <= 1, disjoint write_paths, schema check, and >1200 token CAS externalization!
        let scheduler = Arc::new(CleanRoomSubAgentScheduler::new());
        let parent_sid = SessionId::new();

        // Depth 1 trying to spawn grandchild -> rejected!
        let bad_depth = scheduler
            .dispatch(
                1,
                SubAgentRequest {
                    run_id: SubAgentRunId::new(),
                    parent_session_id: parent_sid.clone(),
                    role: ModelRole::SubagentExplore,
                    context_slice: ContextSlice {
                        objective: "nested".into(),
                        explicit_facts: vec![],
                        file_refs: vec![],
                        memory_snippets: vec![],
                        max_input_tokens: 500,
                    },
                    allowed_tools: vec![],
                    write_paths: vec![],
                    token_budget: 1000,
                    timeout_ms: 1000,
                    output_schema: None,
                },
                &storage,
                |req| async move {
                    Ok(SubAgentResult {
                        run_id: req.run_id,
                        succeeded: true,
                        structured_output: json!({}),
                        artifact_blobs: vec![],
                        input_tokens: 10,
                        output_tokens: 10,
                        duration_ms: 1,
                    })
                },
            )
            .await;
        assert!(matches!(bad_depth, Err(GraphError::SubAgentDepthExceeded { .. })));

        // Oversized output (>1200 tokens) gets validated against schema AND externalized to BLAKE3 CAS!
        let huge_text = "x".repeat(8000);
        let res = scheduler
            .dispatch(
                0,
                SubAgentRequest {
                    run_id: SubAgentRunId::new(),
                    parent_session_id: parent_sid,
                    role: ModelRole::SubagentReview,
                    context_slice: ContextSlice {
                        objective: "audit vault".into(),
                        explicit_facts: vec!["NXV2 magic".into()],
                        file_refs: vec![FileSpanRef {
                            path: "crates/nexus-vault/src/lib.rs".into(),
                            start_line: Some(1),
                            end_line: Some(80),
                        }],
                        memory_snippets: vec![],
                        max_input_tokens: 2000,
                    },
                    allowed_tools: vec!["fs_read".into()],
                    write_paths: vec!["crates/nexus-vault".into()],
                    token_budget: 4000,
                    timeout_ms: 2000,
                    output_schema: Some(json!({
                        "type": "object",
                        "required": ["verdict", "details"]
                    })),
                },
                &storage,
                move |req| async move {
                    Ok(SubAgentResult {
                        run_id: req.run_id,
                        succeeded: true,
                        structured_output: json!({
                            "verdict": "PASS",
                            "details": huge_text,
                        }),
                        artifact_blobs: vec![],
                        input_tokens: 120,
                        output_tokens: 2100,
                        duration_ms: 5,
                    })
                },
            )
            .await
            .unwrap();
        assert_eq!(res.artifact_blobs.len(), 1);
        assert!(res.structured_output.get("_externalized_cas_blob").is_some());
    }
}

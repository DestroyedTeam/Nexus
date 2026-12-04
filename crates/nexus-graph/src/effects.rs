//! Two-phase write-ahead side-effect ledger (`EffectIntent -> EffectCommit`)
//! and `kill -9` crash-recovery reconciliation (`GT-04` zero-duplicate external side effects).

use crate::GraphError;
use nexus_pty_shim::{PtyShimClient, ShimRpcRequest, ShimRpcResponse};
use nexus_storage::{EffectRecordStatus, SqliteStorage};
use nexus_types::{
    ApprovalId, ApprovalRequest, ConfigRiskLevel, EffectCommit, EffectId, EffectIntent, SessionId,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::future::Future;
use std::path::PathBuf;

/// Structured recovery metadata serialized into `EffectIntent.payload_summary` for crash reconciliation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "effect_kind", rename_all = "snake_case")]
pub enum EffectRecoveryPayload {
    FsEditCas {
        /// Map of absolute file path -> expected post-edit BLAKE3 hash
        expected_post_hashes: BTreeMap<String, String>,
        /// Map of absolute file path -> pre-edit backup blob hash in `CasBlobStore` (`None` if newly created)
        pre_backup_blobs: BTreeMap<String, Option<String>>,
    },
    PtyExec {
        pty_id: String,
        command_preview: String,
    },
    NonIdempotentExternal {
        target: String,
        operation: String,
    },
}

#[derive(Debug, Clone)]
pub enum IdempotentExecutionOutcome {
    ExecutedFresh(EffectCommit),
    CachedDuplicateHit(EffectCommit),
}

#[derive(Debug, Clone)]
pub enum InflightRecoveryOutcome {
    /// Disk already matched `expected_post_hashes`; committed forward without re-running!
    HealedForwardFs { effect_id: EffectId },
    /// Partial/dirty crash state rolled back cleanly from CAS pre-image blobs!
    RolledBackFs { effect_id: EffectId },
    /// Reattached to surviving `nexus-pty-shim` and harvested output without re-executing!
    ReattachedPtyShim {
        effect_id: EffectId,
        exited: bool,
        exit_code: Option<u32>,
        output_blob_hash: String,
    },
    /// Non-idempotent external webhook / MCP call suspended for human verdict — NEVER auto-replayed!
    SuspendedExternalForHuman {
        effect_id: EffectId,
        approval_request: ApprovalRequest,
    },
}

/// Executes a mutating tool under strict write-ahead `EffectIntent` -> `EffectCommit` protection.
#[allow(clippy::too_many_arguments)]
pub async fn execute_idempotent_effect<F, Fut>(
    storage: &SqliteStorage,
    session_id: &SessionId,
    superstep: u64,
    tool_name: &str,
    idempotency_key: &str,
    pre_file_hashes: BTreeMap<String, String>,
    recovery_payload: &EffectRecoveryPayload,
    now_ms: i64,
    run_once: F,
) -> Result<IdempotentExecutionOutcome, GraphError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<EffectCommit, GraphError>>,
{
    let effect_id = EffectId::new();
    let payload_summary = serde_json::to_string(recovery_payload)?;
    let intent = EffectIntent {
        effect_id: effect_id.clone(),
        session_id: session_id.clone(),
        superstep,
        tool_name: tool_name.to_string(),
        idempotency_key: idempotency_key.to_string(),
        pre_file_hashes,
        payload_summary,
        recorded_at_ms: now_ms,
    };

    // Synchronous F_FULLFSYNC WAL barrier BEFORE a single byte of side effect runs!
    match storage.record_effect_intent(intent).await? {
        EffectRecordStatus::AlreadyExists { existing } => {
            if let Some(committed) = existing.commit {
                return Ok(IdempotentExecutionOutcome::CachedDuplicateHit(committed));
            }
            return Err(GraphError::UnreconciledInflightEffect {
                effect_id: existing.intent.effect_id,
                idempotency_key: idempotency_key.to_string(),
            });
        }
        EffectRecordStatus::Recorded => {}
    }

    let mut commit = run_once().await?;
    commit.effect_id = effect_id;
    storage.commit_effect(&commit).await?;
    Ok(IdempotentExecutionOutcome::ExecutedFresh(commit))
}

pub struct CrashRecoveryEngine;

impl CrashRecoveryEngine {
    /// Reconciles all uncommitted `EffectIntent`s left behind by a `kill -9` crash.
    /// Guarantees **0 duplicate external side effects** (`GT-04`).
    pub async fn recover_inflight_effects(
        storage: &SqliteStorage,
        pty_client: Option<&PtyShimClient>,
        session_id: &SessionId,
        current_state_rev: u64,
        now_ms: i64,
    ) -> Result<Vec<InflightRecoveryOutcome>, GraphError> {
        let inflight = storage.list_inflight_effects(Some(session_id))?;
        let mut outcomes = Vec::with_capacity(inflight.len());

        for intent in inflight {
            let parsed: Result<EffectRecoveryPayload, _> =
                serde_json::from_str(&intent.payload_summary);

            match parsed {
                Ok(EffectRecoveryPayload::FsEditCas {
                    expected_post_hashes,
                    pre_backup_blobs,
                }) => {
                    let all_match_post = expected_post_hashes.iter().all(|(path, exp_hash)| {
                        fs::read(path)
                            .map(|bytes| blake3::hash(&bytes).to_hex().as_str() == exp_hash)
                            .unwrap_or(false)
                    });

                    if all_match_post {
                        let commit = EffectCommit {
                            effect_id: intent.effect_id.clone(),
                            succeeded: true,
                            goal_verified: true,
                            post_file_hashes: expected_post_hashes,
                            outcome_blob_hash: None,
                            completed_at_ms: now_ms,
                        };
                        storage.commit_effect(&commit).await?;
                        outcomes.push(InflightRecoveryOutcome::HealedForwardFs {
                            effect_id: intent.effect_id,
                        });
                    } else {
                        // Roll back any dirty/partial files in reverse order from CAS backups!
                        for (path_str, backup_hash_opt) in pre_backup_blobs.iter().rev() {
                            let p = PathBuf::from(path_str);
                            match backup_hash_opt {
                                Some(blob_hash) => {
                                    let original = storage.cas().get(blob_hash)?;
                                    fs::write(&p, original)?;
                                }
                                None => {
                                    if p.exists() {
                                        let _ = fs::remove_file(&p);
                                    }
                                }
                            }
                        }
                        let commit = EffectCommit {
                            effect_id: intent.effect_id.clone(),
                            succeeded: false,
                            goal_verified: false,
                            post_file_hashes: intent.pre_file_hashes.clone(),
                            outcome_blob_hash: None,
                            completed_at_ms: now_ms,
                        };
                        storage.commit_effect(&commit).await?;
                        outcomes.push(InflightRecoveryOutcome::RolledBackFs {
                            effect_id: intent.effect_id,
                        });
                    }
                }
                Ok(EffectRecoveryPayload::PtyExec { pty_id, .. }) => {
                    if let Some(shim) = pty_client
                        && let Ok(ShimRpcResponse::Status { snapshot }) =
                            shim.call(&ShimRpcRequest::Poll { pty_id }).await
                    {
                        let blob_hash = storage.cas().put(&snapshot.output)?;
                        if snapshot.exited {
                            let ok = snapshot.exit_code == Some(0);
                            let commit = EffectCommit {
                                effect_id: intent.effect_id.clone(),
                                succeeded: ok,
                                goal_verified: ok,
                                post_file_hashes: BTreeMap::new(),
                                outcome_blob_hash: Some(blob_hash.clone()),
                                completed_at_ms: now_ms,
                            };
                            storage.commit_effect(&commit).await?;
                        }
                        outcomes.push(InflightRecoveryOutcome::ReattachedPtyShim {
                            effect_id: intent.effect_id,
                            exited: snapshot.exited,
                            exit_code: snapshot.exit_code,
                            output_blob_hash: blob_hash,
                        });
                        continue;
                    }
                    // If shim is gone, mark failed rather than silently re-executing shell command!
                    let commit = EffectCommit {
                        effect_id: intent.effect_id.clone(),
                        succeeded: false,
                        goal_verified: false,
                        post_file_hashes: BTreeMap::new(),
                        outcome_blob_hash: None,
                        completed_at_ms: now_ms,
                    };
                    storage.commit_effect(&commit).await?;
                    outcomes.push(InflightRecoveryOutcome::RolledBackFs {
                        effect_id: intent.effect_id,
                    });
                }
                Ok(EffectRecoveryPayload::NonIdempotentExternal { target, operation }) => {
                    let approval = ApprovalRequest {
                        approval_id: ApprovalId::new(),
                        session_id: session_id.clone(),
                        expected_state_rev: current_state_rev + 1,
                        risk_level: ConfigRiskLevel::L1Sensitive,
                        title: "崩溃恢复：外部非幂等副作用待人工裁决".into(),
                        summary: format!(
                            "进程在调用外部接口 '{target}::{operation}' (idempotency_key={}) 期间意外中断，内核已阻止自动重放以防重复触发，请确认是否已生效。",
                            intent.idempotency_key
                        ),
                        diff_preview: None,
                        created_at_ms: now_ms,
                        expires_at_ms: None,
                    };
                    outcomes.push(InflightRecoveryOutcome::SuspendedExternalForHuman {
                        effect_id: intent.effect_id,
                        approval_request: approval,
                    });
                }
                Err(_) => {
                    let approval = ApprovalRequest {
                        approval_id: ApprovalId::new(),
                        session_id: session_id.clone(),
                        expected_state_rev: current_state_rev + 1,
                        risk_level: ConfigRiskLevel::L1Sensitive,
                        title: "崩溃恢复：未知在途副作用待确认".into(),
                        summary: format!(
                            "工具 '{}' (key={}) 中途中断，已挂起等待人工裁决。",
                            intent.tool_name, intent.idempotency_key
                        ),
                        diff_preview: None,
                        created_at_ms: now_ms,
                        expires_at_ms: None,
                    };
                    outcomes.push(InflightRecoveryOutcome::SuspendedExternalForHuman {
                        effect_id: intent.effect_id,
                        approval_request: approval,
                    });
                }
            }
        }

        Ok(outcomes)
    }
}

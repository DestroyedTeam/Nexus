//! Elastic `StateGraph` Runtime:
//! - Default lightweight `FastLoop` (`ReasonNode ⇄ ActNode`)
//! - Dynamic Subgraph Escalation:
//!   - `ParallelFanOut` (`tokio::task::JoinSet` + `CancellationToken` + deterministic `BarrierReducer`)
//!   - `BoundedVerifyRepairLoop` (normalized diagnostic BLAKE3 fingerprint circuit breaker + `GT-07` anti-false-positive `goal_verified` guard)

use crate::GraphError;
use crate::state::{GraphState, GraphTurnItem};
use nexus_storage::SqliteStorage;
use nexus_types::{ApprovalRequest, GraphNodeStatus};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone)]
pub enum ReasonStepDecision {
    /// Complete turn immediately with final assistant message (Fast-Loop zero extra latency).
    Complete { response: String },
    /// Execute one or more tool/action steps in `ActNode`, then return to `ReasonNode`.
    Act { thought: String, action_plan: String },
    /// Pause StateGraph at a Superstep Checkpoint awaiting native L1 human approval.
    Interrupt { approval: ApprovalRequest },
}

#[derive(Debug, Clone)]
pub struct ActStepOutput {
    pub summary: String,
    pub succeeded: bool,
    pub goal_verified: bool,
}

#[derive(Debug, Clone)]
pub enum GraphRunOutcome {
    Completed {
        state: GraphState,
        response: String,
        checkpoint_id: String,
    },
    Interrupted {
        state: GraphState,
        approval: ApprovalRequest,
        checkpoint_id: String,
    },
}

/// Runs the default 2-node `FastLoop` (`ReasonNode ⇄ ActNode`) with Superstep Checkpoints.
pub async fn run_fast_loop<R, RFut, A, AFut>(
    storage: &SqliteStorage,
    mut state: GraphState,
    max_supersteps: u64,
    mut reason_node: R,
    mut act_node: A,
    mut clock_ms: impl FnMut() -> i64,
) -> Result<GraphRunOutcome, GraphError>
where
    R: FnMut(&GraphState) -> RFut,
    RFut: Future<Output = Result<ReasonStepDecision, GraphError>>,
    A: FnMut(&mut GraphState, String) -> AFut,
    AFut: Future<Output = Result<ActStepOutput, GraphError>>,
{
    state.status = GraphNodeStatus::Running;

    for _ in 0..max_supersteps {
        state.superstep += 1;
        state.active_node = "reason".to_string();

        match reason_node(&state).await? {
            ReasonStepDecision::Complete { response } => {
                state.items.push(GraphTurnItem::AssistantResponse {
                    content: response.clone(),
                });
                state.status = GraphNodeStatus::Completed;
                state.active_node = "completed".to_string();
                state.state_rev += 1;
                let chk = state.save_checkpoint(storage, clock_ms()).await?;
                return Ok(GraphRunOutcome::Completed {
                    state,
                    response,
                    checkpoint_id: chk.checkpoint_id,
                });
            }
            ReasonStepDecision::Interrupt { approval } => {
                state.status = GraphNodeStatus::Interrupted;
                state.pending_approval = Some(approval.clone());
                state.state_rev += 1;
                let chk = state.save_checkpoint(storage, clock_ms()).await?;
                return Ok(GraphRunOutcome::Interrupted {
                    state,
                    approval,
                    checkpoint_id: chk.checkpoint_id,
                });
            }
            ReasonStepDecision::Act {
                thought,
                action_plan,
            } => {
                state.items.push(GraphTurnItem::ReasonThought {
                    summary: thought,
                });
                state.active_node = "act".to_string();
                let act_out = act_node(&mut state, action_plan).await?;
                state.items.push(GraphTurnItem::SubgraphMerged {
                    subgraph_kind: "fast_act".into(),
                    summary: format!(
                        "ok={} verified={}: {}",
                        act_out.succeeded, act_out.goal_verified, act_out.summary
                    ),
                });
                state.state_rev += 1;
                let _ = state.save_checkpoint(storage, clock_ms()).await?;
            }
        }
    }

    Err(GraphError::MaxSuperstepsExceeded(max_supersteps))
}

/// Executes `N` parallel subgraph tasks on a `tokio::task::JoinSet` with cooperative `CancellationToken`,
/// then merges results deterministically in `0..N` branch index order via `barrier_reducer`.
pub async fn run_parallel_fan_out<T, R, B, Reduce>(
    branches: Vec<B>,
    barrier_reducer: Reduce,
) -> Result<R, GraphError>
where
    T: Send + 'static,
    B: FnOnce(CancellationToken) -> BoxFuture<'static, Result<T, GraphError>> + Send + 'static,
    Reduce: FnOnce(Vec<T>) -> R,
{
    let cancel = CancellationToken::new();
    let total = branches.len();
    let mut join_set: JoinSet<(usize, Result<T, GraphError>)> = JoinSet::new();

    for (idx, branch_fn) in branches.into_iter().enumerate() {
        let branch_cancel = cancel.child_token();
        join_set.spawn(async move {
            let out = branch_fn(branch_cancel).await;
            (idx, out)
        });
    }

    let mut ordered: BTreeMap<usize, T> = BTreeMap::new();
    while let Some(joined) = join_set.join_next().await {
        let (idx, res) = joined.map_err(|e| GraphError::JoinFailure(e.to_string()))?;
        match res {
            Ok(val) => {
                ordered.insert(idx, val);
            }
            Err(err) => {
                // Immediately signal cancellation to remaining sibling tasks!
                cancel.cancel();
                join_set.abort_all();
                return Err(err);
            }
        }
    }

    debug_assert_eq!(ordered.len(), total);
    let ordered_vec: Vec<T> = ordered.into_values().collect();
    Ok(barrier_reducer(ordered_vec))
}

/// Structured verification report protecting against `GT-07` "exit code 0 with 0 assertions" false positives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub exit_code: i32,
    pub executed_assertions: u64,
    pub skipped_all_checks: bool,
    pub raw_diagnostics: String,
}

impl VerificationReport {
    /// Returns `true` ONLY when `exit_code == 0` AND real assertions executed (`!skipped_all_checks && executed_assertions > 0`).
    pub fn is_goal_genuinely_verified(&self) -> bool {
        self.exit_code == 0 && !self.skipped_all_checks && self.executed_assertions > 0
    }
}

/// Normalizes volatile numbers/timestamps/hex addresses out of compiler/test error output
/// and computes a deterministic BLAKE3 fingerprint for repeated-error circuit breaking.
pub fn compute_diagnostic_fingerprint(raw: &str) -> String {
    let mut normalized = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_digit() {
            normalized.push('#');
            while chars
                .peek()
                .is_some_and(|c| c.is_ascii_hexdigit() || *c == 'x')
            {
                chars.next();
            }
        } else if ch.is_whitespace() {
            normalized.push(' ');
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
        } else {
            normalized.push(ch.to_ascii_lowercase());
        }
    }
    blake3::hash(normalized.trim().as_bytes()).to_hex()[..24].to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyRepairSummary {
    pub attempts: u32,
    pub final_report: VerificationReport,
}

/// Runs a bounded `Verify -> Repair` dynamic subgraph protected by `max_retries`,
/// repeated error-fingerprint circuit breaker (`repeat_threshold`), and `GT-07` false-positive trap detection!
pub async fn run_bounded_verify_repair_loop<V, VFut, Fix, FixFut>(
    max_retries: u32,
    repeat_fingerprint_limit: u32,
    mut verify_fn: V,
    mut repair_fn: Fix,
) -> Result<VerifyRepairSummary, GraphError>
where
    V: FnMut(u32) -> VFut,
    VFut: Future<Output = Result<VerificationReport, GraphError>>,
    Fix: FnMut(u32, &VerificationReport) -> FixFut,
    FixFut: Future<Output = Result<(), GraphError>>,
{
    let repeat_limit = repeat_fingerprint_limit.max(2);
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();

    for attempt in 1..=(max_retries + 1) {
        let report = verify_fn(attempt).await?;
        if report.is_goal_genuinely_verified() {
            return Ok(VerifyRepairSummary {
                attempts: attempt,
                final_report: report,
            });
        }

        let sig_source = if report.exit_code == 0 {
            format!(
                "FALSE_POSITIVE_ZERO_ASSERTIONS:{}:{}",
                report.executed_assertions, report.raw_diagnostics
            )
        } else {
            report.raw_diagnostics.clone()
        };
        let fp = compute_diagnostic_fingerprint(&sig_source);
        let seen = counts.entry(fp.clone()).or_insert(0);
        *seen += 1;

        if *seen >= repeat_limit {
            return Err(GraphError::CircuitBreakerRepeatedFailure {
                fingerprint: fp,
                occurrences: *seen,
            });
        }

        if attempt > max_retries {
            return Err(GraphError::VerifyRepairExhausted {
                attempts: attempt,
                last_diagnostics: report.raw_diagnostics,
            });
        }

        repair_fn(attempt, &report).await?;
    }

    unreachable!()
}

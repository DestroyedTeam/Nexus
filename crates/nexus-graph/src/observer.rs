//! Observable `StateGraph` execution: canonical phase names, an async `GraphTransitionSink`
//! hook used by `nexusd` to emit `SemanticEventPayload::GraphNodeTransition` ledger events,
//! a diagnostic-fingerprint `DiagnosticCircuitBreaker`, and `run_fast_loop_observed`.

use crate::GraphError;
use crate::runtime::compute_diagnostic_fingerprint;
use crate::runtime::{ActStepOutput, BoxFuture, GraphRunOutcome, ReasonStepDecision};
use crate::state::{GraphState, GraphTurnItem};
use nexus_storage::SqliteStorage;
use nexus_types::GraphNodeStatus;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

/// Canonical agent-turn phase node names emitted as `GraphNodeTransition.node`.
pub mod phase {
    pub const PLAN: &str = "plan";
    pub const TOOL_FANOUT: &str = "tool_fanout";
    pub const EDIT_2PC: &str = "edit_2pc";
    pub const VERIFY: &str = "verify";
    pub const REPAIR: &str = "repair";
    pub const FINALIZE: &str = "finalize";
}

/// One node status transition observed while a graph executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphTransition {
    pub node: String,
    pub status: GraphNodeStatus,
    pub attempt: u32,
    pub detail: Option<String>,
}

impl GraphTransition {
    pub fn new(node: &str, status: GraphNodeStatus, attempt: u32, detail: Option<String>) -> Self {
        Self {
            node: node.to_string(),
            status,
            attempt,
            detail,
        }
    }
}

/// Async observer invoked (and awaited, preserving ordering) on every node transition.
pub trait GraphTransitionSink: Send + Sync {
    fn on_transition(&self, transition: GraphTransition) -> BoxFuture<'_, ()>;
}

/// Discards all transitions.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopTransitionSink;

impl GraphTransitionSink for NoopTransitionSink {
    fn on_transition(&self, _transition: GraphTransition) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// Records all transitions in memory (tests / diagnostics).
#[derive(Debug, Default, Clone)]
pub struct RecordingTransitionSink {
    inner: Arc<Mutex<Vec<GraphTransition>>>,
}

impl RecordingTransitionSink {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn transitions(&self) -> Vec<GraphTransition> {
        self.inner.lock().clone()
    }
}

impl GraphTransitionSink for RecordingTransitionSink {
    fn on_transition(&self, transition: GraphTransition) -> BoxFuture<'_, ()> {
        self.inner.lock().push(transition);
        Box::pin(async {})
    }
}

/// Trips when the same normalized diagnostic fingerprint repeats `threshold` times, preventing
/// infinite "same tool error again" repair storms across supersteps.
#[derive(Debug, Clone)]
pub struct DiagnosticCircuitBreaker {
    threshold: u32,
    counts: BTreeMap<String, u32>,
}

impl DiagnosticCircuitBreaker {
    pub fn new(threshold: u32) -> Self {
        Self {
            threshold: threshold.max(2),
            counts: BTreeMap::new(),
        }
    }

    pub fn threshold(&self) -> u32 {
        self.threshold
    }

    /// Records one failure diagnostic; returns `Err(CircuitBreakerRepeatedFailure)` once tripped.
    pub fn record_failure(&mut self, raw_diagnostic: &str) -> Result<u32, GraphError> {
        let fp = compute_diagnostic_fingerprint(raw_diagnostic);
        let seen = self.counts.entry(fp.clone()).or_insert(0);
        *seen += 1;
        if *seen >= self.threshold {
            return Err(GraphError::CircuitBreakerRepeatedFailure {
                fingerprint: fp,
                occurrences: *seen,
            });
        }
        Ok(*seen)
    }

    pub fn reset(&mut self) {
        self.counts.clear();
    }
}

async fn checkpoint(
    storage: Option<&SqliteStorage>,
    state: &mut GraphState,
    now_ms: i64,
) -> Result<String, GraphError> {
    match storage {
        Some(s) => Ok(state.save_checkpoint(s, now_ms).await?.checkpoint_id),
        None => Ok(format!(
            "chk_ephemeral_{}_{}",
            state.session_id, state.superstep
        )),
    }
}

/// `FastLoop` (`plan ⇄ act`) with Superstep Checkpoints and observable transitions:
/// emits `plan` Running/Completed per superstep and `finalize` Completed/Failed at the end.
/// The act node is responsible for its own sub-phase transitions (`tool_fanout`, `edit_2pc`,
/// `verify`, `repair`) using the same sink. Storage is optional (ephemeral checkpoints when absent).
pub async fn run_fast_loop_observed<R, RFut, A, AFut>(
    storage: Option<&SqliteStorage>,
    mut state: GraphState,
    max_supersteps: u64,
    sink: &dyn GraphTransitionSink,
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
        let attempt = state.superstep as u32;
        state.active_node = phase::PLAN.to_string();
        sink.on_transition(GraphTransition::new(
            phase::PLAN,
            GraphNodeStatus::Running,
            attempt,
            None,
        ))
        .await;

        let decision = match reason_node(&state).await {
            Ok(d) => d,
            Err(err) => {
                sink.on_transition(GraphTransition::new(
                    phase::PLAN,
                    GraphNodeStatus::Failed,
                    attempt,
                    Some(err.to_string()),
                ))
                .await;
                sink.on_transition(GraphTransition::new(
                    phase::FINALIZE,
                    GraphNodeStatus::Failed,
                    attempt,
                    Some(err.to_string()),
                ))
                .await;
                return Err(err);
            }
        };

        match decision {
            ReasonStepDecision::Complete { response } => {
                sink.on_transition(GraphTransition::new(
                    phase::PLAN,
                    GraphNodeStatus::Completed,
                    attempt,
                    Some("final_response".into()),
                ))
                .await;
                state.items.push(GraphTurnItem::AssistantResponse {
                    content: response.clone(),
                });
                state.status = GraphNodeStatus::Completed;
                state.active_node = phase::FINALIZE.to_string();
                state.state_rev += 1;
                let checkpoint_id = checkpoint(storage, &mut state, clock_ms()).await?;
                sink.on_transition(GraphTransition::new(
                    phase::FINALIZE,
                    GraphNodeStatus::Completed,
                    attempt,
                    None,
                ))
                .await;
                return Ok(GraphRunOutcome::Completed {
                    state,
                    response,
                    checkpoint_id,
                });
            }
            ReasonStepDecision::Interrupt { approval } => {
                sink.on_transition(GraphTransition::new(
                    phase::PLAN,
                    GraphNodeStatus::Interrupted,
                    attempt,
                    Some(approval.title.clone()),
                ))
                .await;
                state.status = GraphNodeStatus::Interrupted;
                state.pending_approval = Some(approval.clone());
                state.state_rev += 1;
                let checkpoint_id = checkpoint(storage, &mut state, clock_ms()).await?;
                return Ok(GraphRunOutcome::Interrupted {
                    state,
                    approval,
                    checkpoint_id,
                });
            }
            ReasonStepDecision::Act {
                thought,
                action_plan,
            } => {
                sink.on_transition(GraphTransition::new(
                    phase::PLAN,
                    GraphNodeStatus::Completed,
                    attempt,
                    Some(action_plan.clone()),
                ))
                .await;
                state
                    .items
                    .push(GraphTurnItem::ReasonThought { summary: thought });
                state.active_node = phase::TOOL_FANOUT.to_string();
                let act_out = match act_node(&mut state, action_plan).await {
                    Ok(o) => o,
                    Err(err) => {
                        sink.on_transition(GraphTransition::new(
                            phase::FINALIZE,
                            GraphNodeStatus::Failed,
                            attempt,
                            Some(err.to_string()),
                        ))
                        .await;
                        return Err(err);
                    }
                };
                state.items.push(GraphTurnItem::SubgraphMerged {
                    subgraph_kind: "fast_act".into(),
                    summary: format!(
                        "ok={} verified={}: {}",
                        act_out.succeeded, act_out.goal_verified, act_out.summary
                    ),
                });
                state.state_rev += 1;
                let _ = checkpoint(storage, &mut state, clock_ms()).await?;
            }
        }
    }

    sink.on_transition(GraphTransition::new(
        phase::FINALIZE,
        GraphNodeStatus::Failed,
        max_supersteps as u32,
        Some(format!("max supersteps ({max_supersteps}) exceeded")),
    ))
    .await;
    Err(GraphError::MaxSuperstepsExceeded(max_supersteps))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_types::SessionId;

    #[tokio::test]
    async fn observed_fast_loop_emits_plan_and_finalize_transitions() {
        let sink = RecordingTransitionSink::new();
        let state = GraphState::new(SessionId::new(), Vec::new());
        let mut step = 0u32;
        let out = run_fast_loop_observed(
            None,
            state,
            5,
            &sink,
            |_s| {
                step += 1;
                let s = step;
                async move {
                    if s < 3 {
                        Ok(ReasonStepDecision::Act {
                            thought: format!("t{s}"),
                            action_plan: format!("tools:{s}"),
                        })
                    } else {
                        Ok(ReasonStepDecision::Complete {
                            response: "done".into(),
                        })
                    }
                }
            },
            |_st, _plan| async {
                Ok(ActStepOutput {
                    summary: "ok".into(),
                    succeeded: true,
                    goal_verified: true,
                })
            },
            || 1,
        )
        .await
        .unwrap();
        assert!(
            matches!(out, GraphRunOutcome::Completed { ref response, .. } if response == "done")
        );
        let t = sink.transitions();
        let plan_running = t
            .iter()
            .filter(|x| x.node == phase::PLAN && x.status == GraphNodeStatus::Running)
            .count();
        assert_eq!(plan_running, 3);
        assert_eq!(t.last().unwrap().node, phase::FINALIZE);
        assert_eq!(t.last().unwrap().status, GraphNodeStatus::Completed);
    }

    #[tokio::test]
    async fn observed_fast_loop_reports_max_superstep_failure() {
        let sink = RecordingTransitionSink::new();
        let err = run_fast_loop_observed(
            None,
            GraphState::new(SessionId::new(), Vec::new()),
            2,
            &sink,
            |_s| async {
                Ok(ReasonStepDecision::Act {
                    thought: String::new(),
                    action_plan: "loop".into(),
                })
            },
            |_st, _p| async {
                Ok(ActStepOutput {
                    summary: String::new(),
                    succeeded: true,
                    goal_verified: false,
                })
            },
            || 0,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, GraphError::MaxSuperstepsExceeded(2)));
        let last = sink.transitions().last().cloned().unwrap();
        assert_eq!(last.node, phase::FINALIZE);
        assert_eq!(last.status, GraphNodeStatus::Failed);
    }

    #[test]
    fn diagnostic_breaker_trips_on_repeated_fingerprint() {
        let mut cb = DiagnosticCircuitBreaker::new(3);
        assert_eq!(cb.record_failure("error at line 12: missing ;").unwrap(), 1);
        // Volatile numbers normalize to the same fingerprint.
        assert_eq!(cb.record_failure("error at line 99: missing ;").unwrap(), 2);
        assert!(cb.record_failure("different failure").is_ok());
        assert!(matches!(
            cb.record_failure("error at line 7: missing ;"),
            Err(GraphError::CircuitBreakerRepeatedFailure { occurrences: 3, .. })
        ));
    }
}

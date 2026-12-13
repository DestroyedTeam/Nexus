//! DSH `<goal_round>` + Gemini CLI cognitive loop/drift fusion:
//! - Immutable `ObjectiveLedger` (original request, acceptance criteria, `plan_revision`, evidence digest)
//! - Periodic model-visible `PhaseCheckpoint` (every 8–12 tool steps or consecutive failures)
//! - Two-layer (deterministic + semantic LLM) drift detector
//! - Bounded `SafePivotTransaction` (pause -> checkpoint -> re-anchor -> revise plan -> resume; max 2 pivots)

use crate::runtime::compute_diagnostic_fingerprint;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

pub const DEFAULT_CHECKPOINT_CADENCE_STEPS: u64 = 8;
pub const MAX_AUTO_PIVOTS: u32 = 2;

/// Session-scoped immutable objective & evolving evidence/plan ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectiveLedger {
    pub objective_id: String,
    pub objective_revision: u32,
    pub original_request: String,
    pub acceptance_criteria: Vec<String>,
    pub plan_revision: u32,
    pub completed_claims: Vec<String>,
    pub open_hypotheses: Vec<String>,
    pub rejected_hypotheses: Vec<String>,
    pub touched_paths: BTreeSet<String>,
    pub last_evidence_digest: String,
    pub last_checkpoint_step: u64,
    pub last_progress_score: f32,
    pub pivots_performed: u32,
    pub consecutive_failures: u32,
    pub steps_since_evidence_change: u64,
    pub latest_checkpoint: Option<PhaseCheckpoint>,
}

impl ObjectiveLedger {
    pub fn new(original_request: impl Into<String>, acceptance_criteria: Vec<String>) -> Self {
        let req = original_request.into();
        let digest = blake3::hash(req.as_bytes()).to_hex().to_string();
        Self {
            objective_id: format!("obj_{}", ulid::Ulid::new()),
            objective_revision: 1,
            original_request: req,
            acceptance_criteria,
            plan_revision: 1,
            completed_claims: Vec::new(),
            open_hypotheses: Vec::new(),
            rejected_hypotheses: Vec::new(),
            touched_paths: BTreeSet::new(),
            last_evidence_digest: digest,
            last_checkpoint_step: 0,
            last_progress_score: 0.0,
            pivots_performed: 0,
            consecutive_failures: 0,
            steps_since_evidence_change: 0,
            latest_checkpoint: None,
        }
    }

    pub fn record_completed_claim(&mut self, claim: impl Into<String>) {
        let c = claim.into();
        if !c.trim().is_empty() && !self.completed_claims.contains(&c) {
            self.completed_claims.push(c);
        }
    }

    pub fn update_evidence_digest(&mut self, new_paths: &[String], verified_note: Option<&str>) -> bool {
        let mut changed = false;
        for p in new_paths {
            if !p.trim().is_empty() && self.touched_paths.insert(p.clone()) {
                changed = true;
            }
        }
        if let Some(note) = verified_note
            && !note.trim().is_empty()
        {
            self.record_completed_claim(note.to_string());
            changed = true;
        }
        let mut hasher = blake3::Hasher::new();
        hasher.update(self.original_request.as_bytes());
        for p in &self.touched_paths {
            hasher.update(p.as_bytes());
            hasher.update(b"\n");
        }
        for c in &self.completed_claims {
            hasher.update(c.as_bytes());
            hasher.update(b"\n");
        }
        let next = hasher.finalize().to_hex().to_string();
        if next != self.last_evidence_digest {
            self.last_evidence_digest = next;
            self.steps_since_evidence_change = 0;
            changed = true;
        }
        changed
    }
}

/// Compact, durable, model-visible 3–4 line phase progress checkpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseCheckpoint {
    pub phase: String,
    pub step: u64,
    pub plan_revision: u32,
    pub done: String,
    pub learned: String,
    pub blockers: String,
    pub next_action: String,
    pub progress_score: f32,
}

impl PhaseCheckpoint {
    /// Renders a bounded `<progress_checkpoint>` block injected into model replay context.
    pub fn render_model_visible(&self) -> String {
        format!(
            "<progress_checkpoint phase=\"{}\" step=\"{}\" plan_rev=\"{}\" progress=\"{:.0}%\">\n\
             Done: {}\n\
             Learned: {}\n\
             Blockers: {}\n\
             Next: {}\n\
             </progress_checkpoint>",
            self.phase,
            self.step,
            self.plan_revision,
            (self.progress_score.clamp(0.0, 1.0)) * 100.0,
            self.done,
            self.learned,
            self.blockers,
            self.next_action,
        )
    }
}

/// One normalized tool action observed by the reorientation engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionObservation {
    pub step: u64,
    pub tool_name: String,
    pub args_signature: String,
    pub succeeded: bool,
    pub mutated_paths: Vec<String>,
    pub diagnostic: Option<String>,
}

/// Semantic drift evaluation returned by an optional utility LLM pass (Gemini CLI pattern).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SemanticDriftVerdict {
    pub productive: bool,
    pub progress_score: f32,
    pub drift_confidence: f32,
    pub reason: String,
    pub recommended_pivot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DriftAction {
    Continue,
    EmitCheckpoint(PhaseCheckpoint),
    SafePivot(CourseCorrection),
    StopAndAskUser {
        reason: String,
        checkpoint: PhaseCheckpoint,
    },
}

/// Durable safe-pivot transaction emitted when drift is detected.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseCorrection {
    pub old_plan_revision: u32,
    pub new_plan_revision: u32,
    pub trigger: String,
    pub user_visible_reason: String,
    pub rejected_hypothesis: String,
    pub checkpoint: PhaseCheckpoint,
    pub model_prompt_injection: String,
}

/// Stateful reorientation engine combining deterministic loop/stall checks with semantic drift
/// verdicts and bounded Safe Pivot transactions.
#[derive(Debug, Clone)]
pub struct ReorientationEngine {
    pub ledger: ObjectiveLedger,
    pub checkpoint_cadence: u64,
    pub max_auto_pivots: u32,
    recent_actions: Vec<ActionObservation>,
}

impl ReorientationEngine {
    pub fn new(original_request: impl Into<String>, acceptance_criteria: Vec<String>) -> Self {
        Self {
            ledger: ObjectiveLedger::new(original_request, acceptance_criteria),
            checkpoint_cadence: DEFAULT_CHECKPOINT_CADENCE_STEPS,
            max_auto_pivots: MAX_AUTO_PIVOTS,
            recent_actions: Vec::new(),
        }
    }

    pub fn with_cadence(mut self, cadence: u64) -> Self {
        self.checkpoint_cadence = cadence.clamp(4, 16);
        self
    }

    pub fn recent_actions(&self) -> &[ActionObservation] {
        &self.recent_actions
    }

    /// Observes one tool step and runs the deterministic reorientation & checkpoint layer.
    pub fn observe_action(&mut self, obs: ActionObservation) -> DriftAction {
        let step = obs.step;
        let evidence_changed = self
            .ledger
            .update_evidence_digest(&obs.mutated_paths, None);
        if obs.succeeded {
            self.ledger.consecutive_failures = 0;
        } else {
            self.ledger.consecutive_failures += 1;
        }
        if !evidence_changed {
            self.ledger.steps_since_evidence_change += 1;
        }

        self.recent_actions.push(obs);
        if self.recent_actions.len() > 24 {
            let drain = self.recent_actions.len() - 24;
            self.recent_actions.drain(..drain);
        }

        // 1. Detect repeated identical (tool + args + failure/outcome) with no progress.
        let mut sig_counts: HashMap<(String, String, bool), usize> = HashMap::new();
        for a in self.recent_actions.iter().rev().take(12) {
            *sig_counts
                .entry((a.tool_name.clone(), a.args_signature.clone(), a.succeeded))
                .or_insert(0) += 1;
        }
        if let Some(((tool, _args, _ok), count)) = sig_counts.into_iter().find(|(_, c)| *c >= 4)
            && self.ledger.steps_since_evidence_change >= 3
        {
            return self.trigger_pivot_or_stop(
                step,
                "repeated_identical_action",
                format!(
                    "Repeated `{tool}` with equivalent arguments {count} times without advancing workspace evidence"
                ),
                format!("Repeating `{tool}` with the same arguments will converge"),
                "Inspect the actual state with a different tool or re-check the original acceptance criteria before retrying.",
            );
        }

        // 2. Detect repeated normalized failure diagnostic across recent actions.
        let mut diag_counts: HashMap<String, usize> = HashMap::new();
        for a in self.recent_actions.iter().rev().take(10) {
            if let Some(ref d) = a.diagnostic
                && !a.succeeded
            {
                let fp = compute_diagnostic_fingerprint(d);
                *diag_counts.entry(fp).or_insert(0) += 1;
            }
        }
        if diag_counts.values().any(|&c| c >= 3) {
            return self.trigger_pivot_or_stop(
                step,
                "repeated_failure_fingerprint",
                "Same underlying failure repeated 3+ times; current hypothesis is stuck".into(),
                "Current repair approach fixes the recurring error".into(),
                "Stop repeating the same fix; re-read the failing boundary, state the rejected hypothesis, and switch strategy.",
            );
        }

        // 3. Detect prolonged no-progress stall (no evidence delta for >= 10 steps with failures).
        if self.ledger.steps_since_evidence_change >= 10 && self.ledger.consecutive_failures >= 2 {
            return self.trigger_pivot_or_stop(
                step,
                "no_evidence_delta_stall",
                format!(
                    "No verifiable file/evidence delta for {} consecutive steps",
                    self.ledger.steps_since_evidence_change
                ),
                "Current exploration branch is converging on the objective".into(),
                "Re-anchor on the original user request and take one concrete verifiable action.",
            );
        }

        // 4. Periodic PhaseCheckpoint (every `checkpoint_cadence` steps OR on 2 consecutive failures).
        if step.saturating_sub(self.ledger.last_checkpoint_step) >= self.checkpoint_cadence
            || self.ledger.consecutive_failures == 2
        {
            let cp = self.synthesize_checkpoint(
                step,
                if self.ledger.consecutive_failures >= 2 {
                    "recovery_check"
                } else {
                    "periodic_progress"
                },
                "Continue the next concrete step toward the acceptance criteria.",
            );
            return DriftAction::EmitCheckpoint(cp);
        }

        DriftAction::Continue
    }

    /// Evaluates an optional utility-LLM semantic drift verdict (Gemini CLI pattern).
    pub fn apply_semantic_verdict(
        &mut self,
        step: u64,
        verdict: SemanticDriftVerdict,
    ) -> DriftAction {
        self.ledger.last_progress_score = verdict.progress_score.clamp(0.0, 1.0);
        if !verdict.productive && verdict.drift_confidence >= 0.90 {
            let next = verdict
                .recommended_pivot
                .as_deref()
                .unwrap_or("Re-anchor on the original request and select a different approach.");
            return self.trigger_pivot_or_stop(
                step,
                "semantic_drift_detected",
                verdict.reason.clone(),
                verdict.reason,
                next,
            );
        }
        DriftAction::Continue
    }

    /// Builds a compact, grounded prompt for a utility LLM drift evaluation pass.
    pub fn build_semantic_drift_prompt(&self) -> String {
        let criteria = if self.ledger.acceptance_criteria.is_empty() {
            "none specified".to_string()
        } else {
            self.ledger.acceptance_criteria.join("; ")
        };
        let recent = self
            .recent_actions
            .iter()
            .rev()
            .take(15)
            .rev()
            .map(|a| {
                format!(
                    "- step={} tool={} ok={} mutated={:?} diag={}",
                    a.step,
                    a.tool_name,
                    a.succeeded,
                    a.mutated_paths,
                    a.diagnostic.as_deref().unwrap_or("-")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "Evaluate whether the agent is making genuine net progress toward the user's original objective or stuck in a counterproductive loop.\n\
             Original request: {}\n\
             Acceptance criteria: {}\n\
             Plan revision: {} | Pivots so far: {} | Touched files: {:?}\n\
             Recent actions:\n{}\n\n\
             Respond with JSON ONLY: {{\"productive\": true|false, \"progress_score\": 0.0..1.0, \"drift_confidence\": 0.0..1.0, \"reason\": \"...\", \"recommended_pivot\": \"...\"}}",
            self.ledger.original_request,
            criteria,
            self.ledger.plan_revision,
            self.ledger.pivots_performed,
            self.ledger.touched_paths,
            recent
        )
    }

    /// Returns `true` only when `todo_nudge` is safe to fire (downstream of drift/pivot budgets;
    /// NEVER amplifies a stuck or drifted branch).
    pub fn allow_todo_nudge(&self) -> bool {
        self.ledger.consecutive_failures < 2
            && self.ledger.steps_since_evidence_change < self.checkpoint_cadence
            && self.ledger.pivots_performed <= self.max_auto_pivots
    }

    fn synthesize_checkpoint(&mut self, step: u64, phase: &str, next_action: &str) -> PhaseCheckpoint {
        let touched: Vec<String> = self.ledger.touched_paths.iter().take(6).cloned().collect();
        let done = if !self.ledger.completed_claims.is_empty() {
            self.ledger.completed_claims.join("; ")
        } else if !touched.is_empty() {
            format!("Modified/verified files: {}", touched.join(", "))
        } else {
            format!("Completed {step} inspection step(s)")
        };
        let learned = if !self.ledger.rejected_hypotheses.is_empty() {
            format!(
                "Rejected approaches: {}",
                self.ledger.rejected_hypotheses.join("; ")
            )
        } else {
            format!(
                "Observed {} recent tool action(s); plan_rev={}",
                self.recent_actions.len(),
                self.ledger.plan_revision
            )
        };
        let blockers = if self.ledger.consecutive_failures > 0 {
            let last_diag = self
                .recent_actions
                .iter()
                .rev()
                .find_map(|a| a.diagnostic.as_deref())
                .unwrap_or("recent tool failures");
            format!(
                "{} consecutive failure(s): {}",
                self.ledger.consecutive_failures,
                last_diag.chars().take(140).collect::<String>()
            )
        } else {
            "none".to_string()
        };
        let progress = if !self.ledger.acceptance_criteria.is_empty() {
            (self.ledger.completed_claims.len() as f32
                / self.ledger.acceptance_criteria.len() as f32)
                .clamp(0.0, 1.0)
        } else if !self.ledger.touched_paths.is_empty() {
            0.5
        } else {
            self.ledger.last_progress_score
        };
        let cp = PhaseCheckpoint {
            phase: phase.to_string(),
            step,
            plan_revision: self.ledger.plan_revision,
            done,
            learned,
            blockers,
            next_action: next_action.to_string(),
            progress_score: progress,
        };
        self.ledger.last_checkpoint_step = step;
        self.ledger.last_progress_score = progress;
        self.ledger.latest_checkpoint = Some(cp.clone());
        cp
    }

    fn trigger_pivot_or_stop(
        &mut self,
        step: u64,
        trigger: &str,
        reason: String,
        rejected_hypothesis: String,
        next_action: &str,
    ) -> DriftAction {
        if self.ledger.pivots_performed >= self.max_auto_pivots {
            let cp = self.synthesize_checkpoint(
                step,
                "drift_stop",
                "Waiting for human guidance — automatic pivot budget exhausted.",
            );
            return DriftAction::StopAndAskUser {
                reason: format!(
                    "{reason} (reached max {} automatic pivots; pausing for user input)",
                    self.max_auto_pivots
                ),
                checkpoint: cp,
            };
        }

        let old_rev = self.ledger.plan_revision;
        self.ledger.plan_revision += 1;
        self.ledger.pivots_performed += 1;
        self.ledger.consecutive_failures = 0;
        self.ledger.steps_since_evidence_change = 0;
        if !self.ledger.rejected_hypotheses.contains(&rejected_hypothesis) {
            self.ledger.rejected_hypotheses.push(rejected_hypothesis.clone());
        }
        let cp = self.synthesize_checkpoint(step, "course_correction", next_action);
        let criteria = if self.ledger.acceptance_criteria.is_empty() {
            "satisfy original request with verified evidence".to_string()
        } else {
            self.ledger.acceptance_criteria.join("; ")
        };
        let prompt = format!(
            "<course_correction plan_rev=\"{}\" trigger=\"{trigger}\">\n\
             Original Objective (immutable): {}\n\
             Acceptance Criteria: {}\n\
             Reason for Pivot: {}\n\
             Rejected Hypothesis (do NOT repeat): {}\n\
             {}\n\
             Instruction: Revise your approach cleanly and execute ONE concrete, verifiable next action.\n\
             </course_correction>",
            self.ledger.plan_revision,
            self.ledger.original_request,
            criteria,
            reason,
            rejected_hypothesis,
            cp.render_model_visible(),
        );
        DriftAction::SafePivot(CourseCorrection {
            old_plan_revision: old_rev,
            new_plan_revision: self.ledger.plan_revision,
            trigger: trigger.to_string(),
            user_visible_reason: reason,
            rejected_hypothesis,
            checkpoint: cp,
            model_prompt_injection: prompt,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodic_checkpoint_and_bounded_safe_pivot_prevent_runaway_loops() {
        let mut engine = ReorientationEngine::new(
            "Fix sandbox escape in FullAccess mode",
            vec!["FullAccess runs pty_exec unsandboxed".into(), "Tests pass".into()],
        )
        .with_cadence(4);

        // 3 distinct steps -> Continue; 4th step -> EmitCheckpoint!
        for step in 1..=3 {
            let act = engine.observe_action(ActionObservation {
                step,
                tool_name: "read".into(),
                args_signature: format!("file_{step}.rs"),
                succeeded: true,
                mutated_paths: vec![],
                diagnostic: None,
            });
            assert!(matches!(act, DriftAction::Continue));
        }
        let cp_act = engine.observe_action(ActionObservation {
            step: 4,
            tool_name: "read".into(),
            args_signature: "file_4.rs".into(),
            succeeded: true,
            mutated_paths: vec![],
            diagnostic: None,
        });
        match cp_act {
            DriftAction::EmitCheckpoint(cp) => {
                assert!(cp.render_model_visible().contains("<progress_checkpoint"));
            }
            other => panic!("expected EmitCheckpoint, got {other:?}"),
        }

        // Repeating identical failing action 4 times -> triggers SafePivot #1!
        let mut saw_pivot = false;
        for step in 5..=8 {
            let act = engine.observe_action(ActionObservation {
                step,
                tool_name: "edit".into(),
                args_signature: "same_bad_hunk".into(),
                succeeded: false,
                mutated_paths: vec![],
                diagnostic: Some("patch hunk did not match".into()),
            });
            if let DriftAction::SafePivot(cc) = act {
                assert_eq!(cc.old_plan_revision, 1);
                assert_eq!(cc.new_plan_revision, 2);
                assert!(cc.model_prompt_injection.contains("<course_correction"));
                saw_pivot = true;
                break;
            }
        }
        assert!(saw_pivot, "expected SafePivot on repeated identical failure");

        // Exhaust pivot #2 via semantic drift, then #3 MUST StopAndAskUser!
        let p2 = engine.apply_semantic_verdict(
            10,
            SemanticDriftVerdict {
                productive: false,
                progress_score: 0.1,
                drift_confidence: 0.95,
                reason: "Editing unrelated file".into(),
                recommended_pivot: Some("Inspect roots.rs instead".into()),
            },
        );
        assert!(matches!(p2, DriftAction::SafePivot(_)));

        let stop = engine.apply_semantic_verdict(
            11,
            SemanticDriftVerdict {
                productive: false,
                progress_score: 0.1,
                drift_confidence: 0.96,
                reason: "Still stuck after 2 pivots".into(),
                recommended_pivot: None,
            },
        );
        assert!(matches!(stop, DriftAction::StopAndAskUser { .. }));
    }
}

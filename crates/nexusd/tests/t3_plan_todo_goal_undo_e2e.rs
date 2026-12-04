//! TDD Suite T3: Structured Plan Mode (`PlanProposed` -> `ApprovePlan` -> auto-switch execution),
//! live `todo_write` checklist events, `/goal` autonomous verification loop, and `/undo` rewind.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CallerOrigin, CommandId, PermissionMode, PlanStatus, RewindScope};
use serde_json::json;
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn t3_plan_mode_proposes_structured_plan_and_approve_plan_switches_mode_to_execute() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "propose_plan".into(),
                json!({
                    "title": "Add V3 CancelTurn Support",
                    "markdown": "## Plan\n1. Add CancellationToken registry\n2. Abort SSE stream",
                    "target_execution_mode": "auto_edit",
                    "steps": [
                        {"id": "s1", "title": "Add token registry", "status": "pending"},
                        {"id": "s2", "title": "Wire CancelTurn RPC", "status": "pending"}
                    ]
                }),
            )]),
            ScriptStep::Text("Plan proposed and awaiting approval.".into()),
        ],
        "ok",
    );
    h.install_primary(provider);
    let session = h.create_session("T3 Plan").await;
    let mut rx = h.subscribe();

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::Plan,
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    h.start_turn(&session.session_id, "Draft implementation plan")
        .await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::PlanProposed { .. })),
        "expected PlanProposed semantic event"
    );

    let plan = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetSessionPlan {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::SessionPlanReport { plan: Some(p), .. } => p,
        other => panic!("expected stored PlanDraftRecord, got {other:?}"),
    };
    assert_eq!(plan.status, PlanStatus::AwaitingApproval);

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ApprovePlan {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                plan_id: plan.plan_id.clone(),
                target_mode: Some(PermissionMode::AutoEdit),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // Approving plan must transition session permission_mode to AutoEdit!
    let meta = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListSessionMeta { project_id: None },
        )
        .await
    {
        ServerResponse::SessionMetaList { items } => items
            .into_iter()
            .find(|m| m.session_id == session.session_id)
            .expect("session meta"),
        other => panic!("unexpected ListSessionMeta: {other:?}"),
    };
    assert_eq!(meta.permission_mode, PermissionMode::AutoEdit);
}

#[tokio::test]
async fn t3_todo_write_emits_live_checklist_events_and_persists_steps() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "todo_write".into(),
                json!({
                    "steps": [
                        {"id": "1", "title": "Write red tests", "status": "completed"},
                        {"id": "2", "title": "Implement feature", "status": "in_progress"}
                    ]
                }),
            )]),
            ScriptStep::Text("Updated checklist.".into()),
        ],
        "ok",
    );
    h.install_primary(provider);
    let session = h.create_session("T3 Todo").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Track progress").await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    assert!(
        events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::TodoChecklistUpdated { .. })),
        "todo_write must emit TodoChecklistUpdated"
    );
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetSessionPlan {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::SessionPlanReport { steps, .. } => {
            assert_eq!(steps.len(), 2);
            assert_eq!(steps[0].title, "Write red tests");
        }
        other => panic!("expected SessionPlanReport with steps, got {other:?}"),
    }
}

#[tokio::test]
async fn t3_goal_loop_iterates_until_verification_command_succeeds_and_undo_restores_file() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let target_file = ws.path().join("goal_target.txt");
    std::fs::write(&target_file, "INITIAL_V0\n").unwrap();

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            // Iteration 1 writes wrong value -> verification command fails -> goal loop continues!
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": target_file.to_string_lossy(),
                    "content": "ATTEMPT_1\n"
                }),
            )]),
            ScriptStep::Text("First attempt written.".into()),
            // Iteration 2 fixes value -> verification command passes!
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": target_file.to_string_lossy(),
                    "content": "GOAL_ACHIEVED\n"
                }),
            )]),
            ScriptStep::Text("Goal achieved!".into()),
        ],
        "done",
    );
    h.install_primary(provider);
    let session = h.create_session("T3 Goal + Undo").await;
    let mut rx = h.subscribe();

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::AutoEdit,
            },
        )
        .await;

    let verify_cmd = format!("grep -q GOAL_ACHIEVED '{}'", target_file.display());
    let g_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionGoal {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                objective: "Write GOAL_ACHIEVED to goal_target.txt".into(),
                verification_command: Some(verify_cmd),
                max_iterations: 4,
            },
        )
        .await;
    assert!(matches!(g_resp, ServerResponse::GoalStatusReport { .. }), "SetSessionGoal: {g_resp:?}");

    h.start_turn(&session.session_id, "Achieve the active goal").await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 15).await;
    assert!(
        events.iter().any(|e| matches!(
            &e.payload,
            SemanticEventPayload::GoalProgressUpdated { goal } if goal.achieved
        )),
        "goal loop must keep iterating until verification_command passes and mark achieved=true"
    );
    assert_eq!(std::fs::read_to_string(&target_file).unwrap(), "GOAL_ACHIEVED\n");

    // Now test `/undo` (`UndoLastTurn`) restoring pre-turn file bytes!
    let undo_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UndoLastTurn {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                target_ledger_seq: None,
                scope: RewindScope::CodeAndConversation,
            },
        )
        .await;
    match undo_resp {
        ServerResponse::TurnRewoundReport { restored_files, .. } => {
            assert!(!restored_files.is_empty(), "expected restored files from UndoLastTurn");
        }
        other => panic!("expected TurnRewoundReport, got {other:?}"),
    }
    assert_eq!(
        std::fs::read_to_string(&target_file).unwrap(),
        "INITIAL_V0\n",
        "UndoLastTurn must restore exact pre-turn bytes"
    );
}

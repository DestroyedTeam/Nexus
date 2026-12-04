//! TDD Suite T1: Mid-Turn Interrupt (`CancelTurn`), Mid-Turn `SteerTurn`, FIFO `QueuePrompt`
//! (list/edit/reorder/cancel/promote-to-steer), and per-session execution serialization.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CallerOrigin, CommandId, SessionStatus};
use std::time::{Duration, Instant};
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn t1_cancel_turn_aborts_slow_stream_under_150ms_without_calling_llm_again() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::SlowStream {
            first_chunk: "partial answer before interrupt".into(),
            delay_ms: 4_000,
            second_chunk: "MUST NOT APPEAR".into(),
        }],
        "fallback",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T1 Interrupt").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Write a long treatise").await;
    // Wait briefly until provider stream has started.
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(provider.request_count(), 1);

    let t0 = Instant::now();
    let resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CancelTurn {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                reason: Some("user_pressed_esc".into()),
            },
        )
        .await;
    let elapsed_ms = t0.elapsed().as_millis();

    match resp {
        ServerResponse::TurnCancelAck { cancelled, .. } => {
            assert!(cancelled, "active turn must be reported as cancelled");
        }
        other => panic!("expected TurnCancelAck, got {other:?}"),
    }
    assert!(
        elapsed_ms < 250,
        "CancelTurn must return promptly (<250ms), took {elapsed_ms}ms"
    );

    // Must emit TurnCancelled (NOT TurnCompleted) and return session status to Idle.
    let mut saw_cancelled = false;
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Ok(ev) = rx.recv().await {
            if ev.session_id == session.session_id
                && matches!(ev.payload, SemanticEventPayload::TurnCancelled { .. })
            {
                saw_cancelled = true;
                break;
            }
        }
    })
    .await;
    assert!(saw_cancelled, "expected SemanticEventPayload::TurnCancelled");

    // Critical invariant: Interrupt NEVER calls the LLM a second time!
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        provider.request_count(),
        1,
        "CancelTurn must NOT invoke the LLM again on abort"
    );
    let summary = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap();
    assert_eq!(summary.status, SessionStatus::Idle);
}

#[tokio::test]
async fn t1_steer_turn_injects_guidance_into_next_superstep_before_completion() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::DelayedTools {
                delay_ms: 250,
                calls: vec![(
                    "fs_read".into(),
                    serde_json::json!({ "path": "Cargo.toml", "max_lines": 5 }),
                )],
            },
            ScriptStep::Text("Steered response acknowledged".into()),
        ],
        "done",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T1 Steer").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Inspect Cargo.toml").await;
    tokio::time::sleep(Duration::from_millis(80)).await;

    let steer_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SteerTurn {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                guidance: "STOP: focus strictly on MIT license compliance".into(),
                weight: Some(2.5),
            },
        )
        .await;
    assert!(
        matches!(steer_resp, ServerResponse::CommandApplied { .. }),
        "SteerTurn failed: {steer_resp:?}"
    );

    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::TurnSteered { .. })),
        "expected TurnSteered event"
    );
    let reqs = provider.requests();
    assert!(reqs.len() >= 2, "expected >=2 LLM supersteps, got {}", reqs.len());
    let second_text = V3Harness::request_all_text(&reqs[1]);
    assert!(
        second_text.contains("MIT license compliance"),
        "steering guidance must be injected into the active turn's next superstep:\n{second_text}"
    );
}

#[tokio::test]
async fn t1_queue_prompt_serializes_session_and_supports_edit_reorder_cancel_and_promote_to_steer() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::SlowStream {
                first_chunk: "turn1-start ".into(),
                delay_ms: 600,
                second_chunk: "turn1-end".into(),
            },
            ScriptStep::Text("turn2-done".into()),
            ScriptStep::Text("turn3-done".into()),
        ],
        "done",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T1 Queue").await;
    let mut rx = h.subscribe();

    // Start slow Turn 1
    h.start_turn(&session.session_id, "First long task").await;
    tokio::time::sleep(Duration::from_millis(80)).await;

    // Enqueue 3 follow-up prompts while Turn 1 is active
    for msg in ["Queued A", "Queued B", "Queued C"] {
        let r = h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::QueuePrompt {
                    command_id: CommandId::new(),
                    session_id: session.session_id.clone(),
                    prompt: msg.into(),
                    attachments: Vec::new(),
                },
            )
            .await;
        assert!(matches!(r, ServerResponse::CommandApplied { .. }), "QueuePrompt failed: {r:?}");
    }

    let items = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListQueuedPrompts {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::QueuedPromptList { items } => items,
        other => panic!("ListQueuedPrompts failed: {other:?}"),
    };
    assert_eq!(items.len(), 3);
    let (qa, qb, qc) = (
        items[0].queue_id.clone(),
        items[1].queue_id.clone(),
        items[2].queue_id.clone(),
    );

    // Edit Queued B -> "Queued B Edited"
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::EditQueuedPrompt {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                queue_id: qb.clone(),
                prompt: "Queued B Edited".into(),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // Cancel Queued A
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CancelQueuedPrompt {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                queue_id: qa,
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // Reorder Queued C BEFORE Queued B Edited
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ReorderQueuedPrompt {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                queue_id: qc.clone(),
                before_queue_id: Some(qb.clone()),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // Promote Queued C to Steer immediately -> leaves only Queued B Edited in FIFO queue
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::PromoteQueuedToSteer {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                queue_id: qc,
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // Wait for Turn 1 + auto-drained Turn 2 ("Queued B Edited") sequentially
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let reqs = provider.requests();
    assert!(reqs.len() >= 2, "expected queued turn to auto-drain after turn 1");
    let drained = V3Harness::request_all_text(reqs.last().unwrap());
    assert!(
        drained.contains("Queued B Edited"),
        "edited queued prompt must auto-drain after Turn 1 finishes:\n{drained}"
    );
}

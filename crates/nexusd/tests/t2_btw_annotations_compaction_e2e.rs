//! TDD Suite T2: `/btw` ephemeral side-question (zero ledger mutation), real-time weighted
//! `SessionAnnotation` + `pinned_constraints` prompt injection, and `/compact` rolling compaction.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CallerOrigin, CommandId};
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn t2_btw_side_question_sees_context_without_mutating_semantic_ledger() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Text("Main turn discussed BLAKE3 hash chaining.".into()),
            ScriptStep::Text("BTW answer: BLAKE3 is 256-bit and deterministic.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T2 BTW").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Explain our ledger hash algorithm")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let seq_before = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap()
        .last_ledger_seq;

    let btw_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::AskSideQuestion {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                question: "By the way, how many bits is BLAKE3?".into(),
            },
        )
        .await;

    match btw_resp {
        ServerResponse::SideQuestionAnswer {
            answer,
            ledger_mutated,
            ..
        } => {
            assert!(!ledger_mutated, "/btw must NEVER mutate the session ledger");
            assert!(answer.contains("256-bit"));
        }
        other => panic!("expected SideQuestionAnswer, got {other:?}"),
    }

    let seq_after = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap()
        .last_ledger_seq;
    assert_eq!(
        seq_before, seq_after,
        "/btw MUST leave semantic_ledger sequence strictly unchanged"
    );

    // Side-question provider call MUST have seen the main session's context!
    let btw_req = provider.requests().pop().unwrap();
    let txt = V3Harness::request_all_text(&btw_req);
    assert!(
        txt.contains("BLAKE3 hash chaining"),
        "/btw side-question must receive current session context:\n{txt}"
    );
}

#[tokio::test]
async fn t2_live_weighted_annotations_and_pinned_constraints_are_injected_in_priority_order() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::Text("Followed weighted constraints.".into())],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T2 Annotations").await;
    let mut rx = h.subscribe();

    // Add low-weight and high-weight pinned annotations
    let r_low = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertAnnotation {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                annotation_id: None,
                text: "LOW_WEIGHT_NOTE: prefer concise doc comments".into(),
                weight: 0.5,
                pinned: false,
                scope: "session".into(),
            },
        )
        .await;
    assert!(matches!(r_low, ServerResponse::AnnotationUpserted { .. }), "r_low={r_low:?}");

    let r_high = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertAnnotation {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                annotation_id: None,
                text: "CRITICAL_CONSTRAINT: zero unsafe blocks allowed".into(),
                weight: 4.5,
                pinned: true,
                scope: "session".into(),
            },
        )
        .await;
    assert!(matches!(r_high, ServerResponse::AnnotationUpserted { .. }), "r_high={r_high:?}");

    h.start_turn(&session.session_id, "Refactor parser").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let req = &provider.requests()[0];
    let full = V3Harness::request_all_text(req);
    let pos_high = full
        .find("CRITICAL_CONSTRAINT: zero unsafe blocks allowed")
        .expect("high-weight annotation must be injected into LLM prompt");
    let pos_low = full
        .find("LOW_WEIGHT_NOTE: prefer concise doc comments")
        .expect("low-weight annotation must be injected into LLM prompt");
    assert!(
        pos_high < pos_low,
        "higher-weight annotation must appear BEFORE lower-weight annotation in prompt"
    );
}

#[tokio::test]
async fn t2_manual_compact_summarizes_history_preserves_pinned_and_advances_epoch() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Text("Turn 1 detailed analysis: ".to_string() + &"alpha ".repeat(300)),
            ScriptStep::Text("Turn 2 detailed analysis: ".to_string() + &"beta ".repeat(300)),
            ScriptStep::Text("Rolling summary: kept CRITICAL_PIN and completed alpha/beta.".into()),
            ScriptStep::Text("Post-compact turn succeeded.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T2 Compact").await;
    let mut rx = h.subscribe();

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertAnnotation {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                annotation_id: None,
                text: "CRITICAL_PIN: never drop WAL fsync".into(),
                weight: 5.0,
                pinned: true,
                scope: "session".into(),
            },
        )
        .await;

    h.start_turn(&session.session_id, "Step 1").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    h.start_turn(&session.session_id, "Step 2").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let compact_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CompactSession {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                focus_instructions: Some("Keep WAL fsync invariant".into()),
            },
        )
        .await;
    match compact_resp {
        ServerResponse::SessionCompactedReport {
            epoch,
            compacted_through_ledger_seq,
            tokens_before,
            tokens_after,
            ..
        } => {
            assert!(epoch >= 1, "compaction epoch must increment");
            assert!(compacted_through_ledger_seq > 0);
            assert!(tokens_after <= tokens_before);
        }
        other => panic!("expected SessionCompactedReport, got {other:?}"),
    }

    // Next turn MUST carry rolling summary + CRITICAL_PIN without raw unbounded alpha/beta blobs
    h.start_turn(&session.session_id, "Step 3 after compaction").await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let _ = events;
    let last_req = provider.requests().pop().unwrap();
    let txt = V3Harness::request_all_text(&last_req);
    assert!(txt.contains("CRITICAL_PIN: never drop WAL fsync"));
    assert!(
        !txt.contains(&"alpha ".repeat(100)),
        "compacted raw history must not be replayed verbatim after compaction"
    );
}

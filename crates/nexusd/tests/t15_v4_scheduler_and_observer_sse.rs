//! T15 strict-red: durable scheduled tasks, StuckDetector/Observer intervention, and wired SSE stall policy.
mod v3_tdd_common;
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CallerOrigin, ScheduleTrigger, ScheduledTaskRecord, SseStallPolicy};
use v3_tdd_common::{boot_v3, ScriptStep, ScriptedV3Provider};

#[tokio::test]
async fn t15_scheduled_task_crud_survives_daemon_restart() {
    let mut h = boot_v3().await;
    let task = ScheduledTaskRecord {
        task_id: "daily-smoke".into(),
        title: "Daily smoke".into(),
        trigger: ScheduleTrigger::Interval { every_ms: 86_400_000 },
        enabled: true,
    };
    let upserted = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertScheduledTask { task: task.clone() },
        )
        .await;
    assert!(
        matches!(upserted, ServerResponse::ScheduledTasks { .. }),
        "scheduler upsert must persist and return records: {upserted:?}"
    );
    h.reboot().await;
    let listed = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListScheduledTasks)
        .await;
    match listed {
        ServerResponse::ScheduledTasks { tasks } => {
            assert!(tasks.iter().any(|t| t.task_id == task.task_id))
        }
        other => panic!("scheduled task missing after restart: {other:?}"),
    }
    let ran = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RunScheduledTaskNow {
                task_id: task.task_id.clone(),
            },
        )
        .await;
    assert!(
        matches!(ran, ServerResponse::ScheduledTaskRan { started: true, .. }),
        "RunScheduledTaskNow must report started=true: {ran:?}"
    );
    let deleted = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::DeleteScheduledTask {
                task_id: task.task_id,
            },
        )
        .await;
    assert!(
        matches!(deleted, ServerResponse::ScheduledTaskDeleted { .. }),
        "DeleteScheduledTask must confirm deletion: {deleted:?}"
    );
}

#[tokio::test]
async fn t15_observer_stall_policy_detects_repeated_tool_and_idle_sse() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![
                ("fs_read".into(), serde_json::json!({"path": "missing-repeat.txt"})),
                ("fs_read".into(), serde_json::json!({"path": "missing-repeat.txt"})),
                ("fs_read".into(), serde_json::json!({"path": "missing-repeat.txt"})),
            ]),
            ScriptStep::Text("stop".into()),
        ],
        "stop",
    );
    h.install_primary(provider);
    let session = h.create_session("stuck detector").await;
    let mut events = h.subscribe();
    h.start_turn(&session.session_id, "repeat the same failing read three times")
        .await;
    let found = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(event) = events.recv().await {
                if let SemanticEventPayload::ObserverIntervention { intervention } = event.payload {
                    break intervention;
                }
            }
        }
    })
    .await
    .expect("observer must intervene on repeated identical tool calls");
    assert_eq!(found.stuck_class, nexus_types::StuckClass::RepeatedToolCall);
    assert!(matches!(
        found.action,
        nexus_types::ObserverAction::InjectSteer | nexus_types::ObserverAction::PauseForHuman
    ));
}

#[tokio::test]
async fn t15_sse_stall_policy_recovers_a_real_idle_provider_stream() {
    let h = boot_v3().await;
    let policy = SseStallPolicy {
        idle_timeout_ms: 250,
        max_retries: 1,
    };
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::SlowStream {
                first_chunk: "started".into(),
                delay_ms: 900,
                second_chunk: "late".into(),
            },
            ScriptStep::Text("recovered cleanly".into()),
        ],
        "recovered cleanly",
    );
    h.install_primary(provider);
    let session = h.create_session("stalled stream").await;
    let wired = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionSsePolicy {
                session_id: session.session_id.clone(),
                policy: policy.clone(),
            },
        )
        .await;
    assert!(
        matches!(wired, ServerResponse::SessionSsePolicySet { .. }),
        "SetSessionSsePolicy must configure idle watchdog on session: {wired:?}"
    );
    let mut events = h.subscribe();
    h.start_turn(&session.session_id, "wait for delayed provider chunk")
        .await;
    let (saw_stalled, settled) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let mut saw_stalled = false;
        loop {
            if let Ok(event) = events.recv().await {
                if event.session_id != session.session_id {
                    continue;
                }
                if matches!(event.payload, SemanticEventPayload::StreamStalled { .. }) {
                    saw_stalled = true;
                }
                if matches!(
                    event.payload,
                    SemanticEventPayload::TurnCompleted { .. }
                        | SemanticEventPayload::TurnCancelled { .. }
                ) {
                    break (saw_stalled, true);
                }
            }
        }
    })
    .await
    .expect("SSE stall watchdog must fire and settle within 3s");
    assert!(saw_stalled, "SSE idle watchdog must emit StreamStalled after {}ms", policy.idle_timeout_ms);
    assert!(settled, "stalled turn must settle cleanly instead of hanging");
}

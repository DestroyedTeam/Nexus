//! Dedicated Track A-Rust regressions for strict todo state and anti-premature-stop recovery.

mod v3_tdd_common;

use nexus_protocol::SemanticEventPayload;
use nexus_types::ToolCallStatus;
use serde_json::json;
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

fn tool_traces(events: &[nexus_protocol::SemanticEvent]) -> Vec<nexus_types::ToolCallTrace> {
    events
        .iter()
        .filter_map(|event| match &event.payload {
            SemanticEventPayload::ToolCallObserved { trace } => Some(trace.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn todo_alias_is_normalized_and_invalid_status_is_an_actionable_error() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "todo_write".into(),
                json!({"steps": [{"id": "a", "title": "Alias step", "statusType": "in_progress"}]}),
            )]),
            ScriptStep::Text("Alias accepted.".into()),
            ScriptStep::Tools(vec![(
                "todo_write".into(),
                json!({"steps": [{"id": "b", "title": "Bad step", "status": "working"}]}),
            )]),
            ScriptStep::Text("The schema error is clear.".into()),
        ],
        "done",
    );
    h.install_primary(provider);
    let session = h.create_session("strict todo").await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "write the checklist")
        .await;
    let (_answer, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let traces = tool_traces(&events);
    let alias = traces
        .iter()
        .find(|trace| trace.tool_name == "todo_write" && trace.status == ToolCallStatus::Succeeded)
        .expect("alias todo_write should succeed");
    let alias_output = alias.output_preview.as_deref().unwrap_or_default();
    assert!(alias_output.contains("in_progress"), "{alias_output}");
    assert!(alias_output.contains("normalized_steps"), "{alias_output}");
    assert!(alias_output.contains("alias key"), "{alias_output}");

    let bad = tool_traces(&events)
        .into_iter()
        .find(|trace| trace.tool_name == "todo_write" && trace.status == ToolCallStatus::Failed)
        .expect("invalid todo_write trace");
    assert_eq!(bad.status, ToolCallStatus::Failed);
    let bad_output = bad.output_preview.as_deref().unwrap_or_default();
    assert!(bad_output.contains("expected_schema"), "{bad_output}");
    assert!(
        bad_output.contains("pending|in_progress|completed|skipped|failed"),
        "{bad_output}"
    );
}

#[tokio::test]
async fn pending_todos_trigger_one_recovery_then_complete_cleanly() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "todo_write".into(),
                json!({"steps": [{"id": "1", "title": "Finish pending work", "status": "pending"}]}),
            )]),
            ScriptStep::Text("I will continue.".into()),
            ScriptStep::Tools(vec![(
                "todo_write".into(),
                json!({"steps": [{"id": "1", "title": "Finish pending work", "status": "completed"}]}),
            )]),
            ScriptStep::Text("Checklist complete.".into()),
        ],
        "done",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("pending todo recovery").await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "finish all steps").await;
    let (_answer, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(
        events
            .iter()
            .any(|event| matches!(&event.payload, SemanticEventPayload::TurnCompleted { .. }))
    );
    assert!(
        provider
            .requests()
            .iter()
            .any(|request| V3Harness::request_all_text(request).contains("Unfinished todos remain")),
        "pending checklist must inject a continuation nudge"
    );
}

#[tokio::test]
async fn narration_only_stop_forces_the_next_tool_call_and_final_report() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    std::fs::write(ws.path().join("facts.txt"), "verified facts\n").unwrap();
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![("fs_read".into(), json!({"path": "facts.txt"}))]),
            ScriptStep::Text(
                "本地已有一套 GT01–GT08 自测套件，我来读取其结果文件核对实测数据。".into(),
            ),
            ScriptStep::Tools(vec![("fs_read".into(), json!({"path": "facts.txt"}))]),
            ScriptStep::Text("最终报告：实测数据已核对，结果通过。".into()),
        ],
        "done",
    );
    h.install_primary(provider.clone());
    let session = h
        .create_session_in_workspace("narration recovery", ws.path())
        .await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "read the facts and report")
        .await;
    let (_answer, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let requests = provider.requests();
    assert!(
        requests.len() >= 4,
        "narration recovery must make four model passes"
    );
    assert!(
        V3Harness::request_all_text(&requests[2]).contains("You narrated your next action"),
        "step 3 must carry the firm narration nudge"
    );
    assert_eq!(
        tool_traces(&events)
            .iter()
            .filter(
                |trace| trace.tool_name == "fs_read" && trace.status == ToolCallStatus::Succeeded
            )
            .count(),
        2,
        "step 3 must actually invoke the tool after the narration nudge"
    );
}

#[tokio::test]
async fn step_one_narration_without_prior_tools_is_reopened_for_tools() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    std::fs::write(ws.path().join("facts.txt"), "verified facts\n").unwrap();
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Text("我来读取其结果文件核对实测数据。".into()),
            ScriptStep::Tools(vec![("fs_read".into(), json!({"path": "facts.txt"}))]),
            ScriptStep::Text("核对完成，结果通过。".into()),
        ],
        "done",
    );
    h.install_primary(provider.clone());
    let session = h
        .create_session_in_workspace("step one narration", ws.path())
        .await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "read the facts and report")
        .await;
    let (_answer, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(
        provider
            .requests()
            .iter()
            .any(|request| V3Harness::request_all_text(request)
                .contains("You narrated your next action")),
        "step one narration must receive the continuation nudge"
    );
    assert!(
        tool_traces(&events)
            .iter()
            .any(|trace| trace.tool_name == "fs_read" && trace.status == ToolCallStatus::Succeeded)
    );
}

#[tokio::test]
async fn exhausted_empty_responses_fail_instead_of_completing() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "todo_write".into(),
                json!({"steps": [{"title": "unfinished", "status": "pending"}]}),
            )]),
            ScriptStep::Text(String::new()),
            ScriptStep::Text(String::new()),
            ScriptStep::Text(String::new()),
            ScriptStep::Text(String::new()),
        ],
        "",
    );
    h.install_primary(provider);
    let session = h.create_session("empty response failure").await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "finish the pending work")
        .await;
    let events = tokio::time::timeout(std::time::Duration::from_secs(12), async {
        let mut events = Vec::new();
        loop {
            let event = rx.recv().await.unwrap();
            if event.session_id != session.session_id {
                continue;
            }
            let failed = matches!(&event.payload, SemanticEventPayload::TurnFailed { .. });
            events.push(event);
            if failed {
                break events;
            }
        }
    })
    .await
    .expect("timed out waiting for TurnFailed");
    assert!(events.iter().any(|event| matches!(
        &event.payload,
        SemanticEventPayload::TurnFailed { code, .. } if code == "ERR_INCOMPLETE_PROVIDER_RESPONSE"
    )));
    assert!(
        !events
            .iter()
            .any(|event| matches!(&event.payload, SemanticEventPayload::TurnCompleted { .. }))
    );
}

#[tokio::test]
async fn stubborn_narration_is_bounded_at_three_auto_continuations() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    std::fs::write(ws.path().join("facts.txt"), "facts\n").unwrap();
    let narration = "I will now read the file.";
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![("fs_read".into(), json!({"path": "facts.txt"}))]),
            ScriptStep::Text(narration.into()),
            ScriptStep::Text(narration.into()),
            ScriptStep::Text(narration.into()),
            ScriptStep::Text(narration.into()),
        ],
        narration,
    );
    h.install_primary(provider.clone());
    let session = h
        .create_session_in_workspace("bounded narration", ws.path())
        .await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "read the facts").await;
    let (_answer, _events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(
        provider.request_count() <= 5,
        "auto continuation cap must be three"
    );
}

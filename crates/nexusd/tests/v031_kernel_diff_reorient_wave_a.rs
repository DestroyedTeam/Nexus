//! Wave-A Lane 2 Regression Matrix (v0.3.1):
//! - `V031-LIVE-1`: Real unified diff + line counts + human-readable labels in `stage_fs_write_snapshot`
//! - `V031-LIVE-3`: Desktop placeholder session auto-naming (`新会话 #53`, `<project> · 新会话`, etc.) + `SessionRenamed`
//! - `V031-LIVE-9`: Tool execution `duration_ms` excludes human L1 approval wait time
//! - New RPCs & Question Expiry: `ListPendingQuestions`, `UserQuestionExpired`, `SetSessionBranch`, `MarkSessionHeadless`
//! - `project.allowed_paths` wired into `PathPolicy`
//! - Re-orientation kernel: `allow_todo_nudge()`, SQLite `ObjectiveLedger` persistence, `CourseCorrection` events, and `StopAndAskUser` hard stop gate
//! - Toolchain hygiene: `fs_edit_cas` & secondary daemon tools deferred out of cold turn-1, `dispatch_subagent` schema parity, `ApprovePlan` `FullAccess` escalation guard.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_storage::{ProjectRecord, SessionDocKind};
use nexus_types::{
    ApprovalDecision, CallerOrigin, CommandId, PermissionMode, PlanStatus, ProjectId,
    ToolCallStatus,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn v031_live_1_edit_and_fs_write_emit_real_unified_diff_counts_and_human_labels() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let target = ws.path().join("src/widget.rs");

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            // 1. Create a new file via fs_write
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": "src/widget.rs",
                    "content": "pub fn greet() -> &'static str {\n    \"hello\"\n}\n"
                }),
            )]),
            // 2. Edit the file via flat `edit`
            ScriptStep::Tools(vec![(
                "edit".into(),
                json!({
                    "path": "src/widget.rs",
                    "old_string": "\"hello\"",
                    "new_string": "\"hello v031\"\n// extra line"
                }),
            )]),
            // 3. Test strict `write` on an unread existing file (seed externally first? We'll test in step 4!)
            ScriptStep::Text("Created and edited widget.rs.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h
        .create_session_in_workspace("V031 Live 1 Diff", ws.path())
        .await;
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

    h.start_turn(&session.session_id, "Create and edit src/widget.rs")
        .await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    assert!(target.is_file());
    let batches: Vec<_> = events
        .iter()
        .filter_map(|ev| match &ev.payload {
            SemanticEventPayload::StagedDiffBatch { batch } => Some(batch.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        batches.len(),
        2,
        "expected 2 StagedDiffBatch events (create + edit), got {batches:?}"
    );

    // First batch: Created src/widget.rs
    let create_batch = &batches[0];
    assert_eq!(create_batch.label, "Created src/widget.rs");
    assert!(!create_batch.label.contains("fs_write"));
    assert_eq!(create_batch.files.len(), 1);
    assert!(
        create_batch.files[0].unified_diff.contains("+\"hello\"")
            || create_batch.files[0].unified_diff.contains("+pub fn greet"),
        "expected real unified diff on create, got: {:?}",
        create_batch.files[0].unified_diff
    );
    assert_eq!(create_batch.files[0].added_lines, 3);
    assert_eq!(create_batch.files[0].removed_lines, 0);

    // Second batch: Edited src/widget.rs
    let edit_batch = &batches[1];
    assert_eq!(edit_batch.label, "Edited src/widget.rs");
    assert!(!edit_batch.label.contains("fs_write"));
    assert!(!edit_batch.label.contains("fs_edit_cas"));
    assert_eq!(edit_batch.files.len(), 1);
    assert!(
        edit_batch.files[0].unified_diff.contains("-\"hello\"")
            || edit_batch.files[0].unified_diff.contains("-    \"hello\""),
        "expected removed line in edit unified_diff, got: {:?}",
        edit_batch.files[0].unified_diff
    );
    assert!(
        edit_batch.files[0].unified_diff.contains("hello v031"),
        "expected added line in edit unified_diff, got: {:?}",
        edit_batch.files[0].unified_diff
    );
    assert_eq!(edit_batch.files[0].added_lines, 2);
    assert_eq!(edit_batch.files[0].removed_lines, 1);

    // Also verify `fs_write` output includes `observed_version` (BLAKE3) in tool result sent back to LLM.
    let reqs = provider.requests();
    assert!(reqs.len() >= 2);
    let step2_text = V3Harness::request_all_text(&reqs[1]);
    assert!(
        step2_text.contains("\"observed_version\""),
        "fs_write JSON output must return observed_version:\n{step2_text}"
    );

    // Also verify strict `write` rejects overwriting an unread existing file unless `force: true`.
    let unread = ws.path().join("existing_unread.txt");
    std::fs::write(&unread, "precious content\n").unwrap();
    let provider2 = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "write".into(),
                json!({ "path": "existing_unread.txt", "content": "clobbered\n" }),
            )]),
            ScriptStep::Tools(vec![(
                "write".into(),
                json!({ "path": "existing_unread.txt", "content": "forced\n", "force": true }),
            )]),
            ScriptStep::Text("Done.".into()),
        ],
        "ok",
    );
    h.install_primary(provider2.clone());
    h.start_turn(&session.session_id, "Overwrite existing_unread.txt")
        .await;
    let (_ans2, events2) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let write_traces: Vec<_> = events2
        .iter()
        .filter_map(|e| match &e.payload {
            SemanticEventPayload::ToolCallObserved { trace }
                if trace.tool_name == "write" && trace.status != ToolCallStatus::Running =>
            {
                Some(trace.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(write_traces.len(), 2);
    assert_eq!(
        write_traces[0].status,
        ToolCallStatus::Failed,
        "unread overwrite via `write` without force=true must fail"
    );
    assert_eq!(
        write_traces[1].status,
        ToolCallStatus::Succeeded,
        "`write` with force=true must succeed"
    );
    assert_eq!(std::fs::read_to_string(&unread).unwrap(), "forced\n");
}

#[tokio::test]
async fn v031_live_3_desktop_placeholder_titles_auto_rename_and_emit_session_renamed() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Text("Done 1.".into()),
            ScriptStep::Text("Done 2.".into()),
            ScriptStep::Text("Done 3.".into()),
        ],
        "ok",
    );
    h.install_primary(provider);

    // 1. Desktop placeholder `新会话 #53` -> auto-renamed + emits SessionRenamed
    let s1 = h.create_session("新会话 #53").await;
    let mut rx = h.subscribe();
    h.start_turn(
        &s1.session_id,
        "### Fix the SQLite migration race in nexusd storage",
    )
    .await;
    let (_ans, events1) = V3Harness::wait_turn_completed(&mut rx, &s1.session_id, 10).await;
    let renamed1 = events1.iter().find_map(|e| match &e.payload {
        SemanticEventPayload::SessionRenamed { title } => Some(title.clone()),
        _ => None,
    });
    let renamed1 = renamed1.expect("新会话 #53 must emit SemanticEventPayload::SessionRenamed");
    assert!(
        renamed1.chars().count() <= 48,
        "derived title must be <= 48 chars: {renamed1}"
    );
    assert!(
        renamed1.contains("Fix the SQLite migration race"),
        "expected cleaned prompt title, got: {renamed1}"
    );
    assert!(!renamed1.starts_with('#'));

    // 2. Project-prefixed placeholder `nexus · 新会话` -> auto-renamed!
    let s2 = h.create_session("nexus · 新会话").await;
    h.start_turn(&s2.session_id, "Inspect tool timing logic")
        .await;
    let (_ans2, events2) = V3Harness::wait_turn_completed(&mut rx, &s2.session_id, 10).await;
    let renamed2 = events2.iter().find_map(|e| match &e.payload {
        SemanticEventPayload::SessionRenamed { title } => Some(title.clone()),
        _ => None,
    });
    assert_eq!(renamed2.as_deref(), Some("Inspect tool timing logic"));

    // 3. Explicit custom title MUST NOT be overwritten!
    let s3 = h.create_session("T1 Interrupt").await;
    h.start_turn(&s3.session_id, "Some unrelated prompt text")
        .await;
    let (_ans3, events3) = V3Harness::wait_turn_completed(&mut rx, &s3.session_id, 10).await;
    assert!(
        !events3
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::SessionRenamed { .. })),
        "custom session title must never be overwritten"
    );
    let summary3 = h
        .daemon
        .sessions()
        .get_actor(&s3.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap();
    assert_eq!(summary3.title, "T1 Interrupt");
}

#[tokio::test]
async fn v031_live_9_tool_duration_excludes_human_l1_approval_wait() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": "timed.txt",
                    "content": "fast write after slow human click\n"
                }),
            )]),
            ScriptStep::Text("Write finished.".into()),
        ],
        "ok",
    );
    h.install_primary(provider);
    let session = h
        .create_session_in_workspace("V031 Timing Test", ws.path())
        .await;
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::Ask,
            },
        )
        .await;

    let actor = h.daemon.sessions().get_actor(&session.session_id).unwrap();
    let mut approver_rx = actor.subscribe_semantic();
    let approver_actor = actor.clone();
    let approver = tokio::spawn(async move {
        while let Ok(ev) = approver_rx.recv().await {
            match ev.payload {
                SemanticEventPayload::ApprovalPending { request } => {
                    // Simulate a human taking 450ms to read & click Approve.
                    tokio::time::sleep(Duration::from_millis(450)).await;
                    approver_actor
                        .resolve_approval(
                            CallerOrigin::VerifiedHumanSurface,
                            "desktop",
                            CommandId::new(),
                            request.approval_id,
                            request.expected_state_rev,
                            ApprovalDecision::ApproveOnce,
                        )
                        .await
                        .unwrap();
                }
                SemanticEventPayload::TurnCompleted { .. } => break,
                _ => {}
            }
        }
    });

    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "Write timed.txt").await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    approver.await.unwrap();

    let final_trace = events
        .iter()
        .find_map(|e| match &e.payload {
            SemanticEventPayload::ToolCallObserved { trace }
                if trace.tool_name == "fs_write" && trace.status == ToolCallStatus::Succeeded =>
            {
                Some(trace.clone())
            }
            _ => None,
        })
        .expect("fs_write Succeeded trace");
    let dur = final_trace.duration_ms.expect("duration_ms must be set");
    assert!(
        dur < 350,
        "V031-LIVE-9 violated: tool duration_ms ({dur}ms) included the 450ms human approval wait!"
    );
}

#[tokio::test]
async fn v031_rpcs_list_pending_questions_user_question_expired_set_branch_and_mark_headless() {
    let h = boot_v3().await;
    let session = h.create_session("V031 RPCs").await;

    // 1. SetSessionBranch persists branch into SQLite + actor summary.
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionBranch {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                branch: "feat/v031-wave-a".into(),
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
    let updated_summary = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap();
    assert_eq!(updated_summary.branch.as_deref(), Some("feat/v031-wave-a"));
    let persisted = h
        .daemon
        .storage()
        .get_session(&session.session_id)
        .unwrap()
        .expect("persisted session");
    assert_eq!(persisted.summary.branch.as_deref(), Some("feat/v031-wave-a"));

    // 2. MarkSessionHeadless toggles headless mode and omits ask_user_question from turn-1 tools.
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::MarkSessionHeadless {
                session_id: session.session_id.clone(),
                headless: true,
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
    let headless_provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::Text("Headless ok.".into())],
        "ok",
    );
    h.install_primary(headless_provider.clone());
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "Check headless tool list")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let headless_reqs = headless_provider.requests();
    let headless_tools: Vec<&str> = headless_reqs[0]
        .tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(
        !headless_tools.contains(&"ask_user_question"),
        "MarkSessionHeadless(true) must omit ask_user_question from active tools"
    );

    // Clear headless mode back to false before testing ask_user_question expiry.
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::MarkSessionHeadless {
                session_id: session.session_id.clone(),
                headless: false,
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // 3. Ask a question with a short 1s timeout, observe it via ListPendingQuestions,
    //    then let it expire and assert UserQuestionExpired event!
    let q_provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "ask_user_question".into(),
                json!({
                    "title": "Pick target",
                    "timeout_secs": 1,
                    "questions": [{
                        "id": "q1",
                        "header": "Target",
                        "question": "Which target?",
                        "options": [{ "label": "A" }, { "label": "B" }]
                    }]
                }),
            )]),
            ScriptStep::Text("Proceeded after timeout.".into()),
        ],
        "ok",
    );
    h.install_primary(q_provider);
    h.start_turn(&session.session_id, "Ask a clarifying question")
        .await;

    // Wait for UserQuestionPending event, then immediately query ListPendingQuestions!
    let mut saw_pending_qid: Option<String> = None;
    let mut saw_expired_qid: Option<String> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            if ev.session_id != session.session_id {
                continue;
            }
            match ev.payload {
                SemanticEventPayload::UserQuestionPending { request } => {
                    saw_pending_qid = Some(request.question_id.as_str().to_string());
                    let list_resp = h
                        .rpc(
                            CallerOrigin::VerifiedHumanSurface,
                            ClientRequest::ListPendingQuestions {
                                session_id: Some(session.session_id.clone()),
                            },
                        )
                        .await;
                    match list_resp {
                        ServerResponse::PendingQuestionList { items } => {
                            assert!(
                                items.iter().any(|item| {
                                    item.get("question_id").and_then(|v| v.as_str())
                                        == Some(request.question_id.as_str())
                                }),
                                "ListPendingQuestions must return active pending question: {items:?}"
                            );
                        }
                        other => panic!("expected PendingQuestionList, got {other:?}"),
                    }
                }
                SemanticEventPayload::UserQuestionExpired { question_id, .. } => {
                    saw_expired_qid = Some(question_id);
                }
                SemanticEventPayload::TurnCompleted { .. } => break,
                _ => {}
            }
        }
    }
    assert!(saw_pending_qid.is_some(), "must observe UserQuestionPending");
    assert_eq!(
        saw_expired_qid, saw_pending_qid,
        "timed-out ask_user_question must emit SemanticEventPayload::UserQuestionExpired"
    );

    // After expiration, ListPendingQuestions must return empty for this session.
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListPendingQuestions {
                session_id: Some(session.session_id.clone()),
            },
        )
        .await
    {
        ServerResponse::PendingQuestionList { items } => {
            assert!(
                items.is_empty(),
                "expired question must no longer appear in ListPendingQuestions: {items:?}"
            );
        }
        other => panic!("expected PendingQuestionList, got {other:?}"),
    }
}

#[tokio::test]
async fn v031_project_allowed_paths_wired_into_path_policy() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let external_allowed = TempDir::new().unwrap();
    let project_id = ProjectId::new();

    h.daemon
        .storage()
        .upsert_project(&ProjectRecord {
            project_id: project_id.clone(),
            root_path: ws.path().to_string_lossy().to_string(),
            name: "allowed-paths-proj".into(),
            toolchain_fingerprint: json!({}),
            scripts: BTreeMap::new(),
            allowed_paths: vec![external_allowed.path().to_string_lossy().to_string()],
            passport_summary: String::new(),
            updated_at_ms: 1,
        })
        .await
        .unwrap();

    let summary = h
        .daemon
        .sessions()
        .create_session_with_workspace(
            CommandId::new(),
            project_id,
            "Allowed Paths Session".into(),
            Vec::new(),
            Some(ws.path().to_path_buf()),
        )
        .await
        .unwrap();

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: summary.session_id.clone(),
                mode: PermissionMode::AutoEdit,
            },
        )
        .await;

    let ext_file = external_allowed.path().join("shared_output.txt");
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": ext_file.to_string_lossy(),
                    "content": "allowed via project.allowed_paths\n"
                }),
            )]),
            ScriptStep::Text("Wrote to project.allowed_paths.".into()),
        ],
        "ok",
    );
    h.install_primary(provider);
    let mut rx = h.subscribe();
    h.start_turn(&summary.session_id, "Write shared_output.txt")
        .await;
    let (_ans, _events) = V3Harness::wait_turn_completed(&mut rx, &summary.session_id, 10).await;

    assert_eq!(
        std::fs::read_to_string(&ext_file).expect("file in project.allowed_paths must be written"),
        "allowed via project.allowed_paths\n"
    );
}

#[tokio::test]
async fn v031_reorientation_allow_todo_nudge_sqlite_persistence_and_stop_and_ask_gate() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();

    // Script 10 repeated failing `fs_read` calls on a missing file + an unfinished todo.
    // The ReorientationEngine will fire 2 SafePivots and on the 3rd repeated-failure trigger
    // emit `StopAndAskUser`, tripping `reorientation_stop_gate`, emitting `CourseCorrection`,
    // stripping autonomous tools, denying another autonomous tool call, and suppressing `todo_nudge`!
    let mut steps = vec![ScriptStep::Tools(vec![(
        "todo_write".into(),
        json!({
            "steps": [
                { "id": "1", "title": "Read missing file", "status": "in_progress" }
            ]
        }),
    )])];
    // 3 bursts of 3 failing reads -> pivot 1 (at 3), pivot 2 (at 6), StopAndAskUser (at 9)!
    // Each call fails with identical diagnostic ("file not found").
    for idx in 0..9 {
        steps.push(ScriptStep::Tools(vec![(
            "fs_read".into(),
            json!({ "path": format!("does_not_exist_{}.txt", idx % 2) }),
        )]));
    }
    // After StopAndAskUser trips, attempt one more autonomous tool call (must be denied by stop gate!)
    steps.push(ScriptStep::Tools(vec![(
        "fs_read".into(),
        json!({ "path": "after_stop_gate.txt" }),
    )]));
    // Final text without finishing the todo: `allow_todo_nudge()` + stop gate MUST allow stopping!
    steps.push(ScriptStep::Text(
        "Blocked: missing file does not exist; please tell me the correct path.".into(),
    ));

    let provider = ScriptedV3Provider::new("auto/deepseek-v4-pro", "deepseek", steps, "Stopped.");
    h.install_primary(provider.clone());

    let session = h
        .create_session_in_workspace("V031 Reorient Gate", ws.path())
        .await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "Inspect the missing file")
        .await;
    let (ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 15).await;

    assert!(
        ans.contains("Blocked") || ans.contains("Stopped"),
        "turn must complete cleanly without infinite todo_nudge loop, got: {ans}"
    );

    // 1. Verify CourseCorrection events (including stop_and_ask_user) were emitted on the ledger.
    let corrections: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.payload {
            SemanticEventPayload::CourseCorrection {
                reason,
                action,
                guidance,
            } => Some((reason.clone(), action.clone(), guidance.clone())),
            _ => None,
        })
        .collect();
    assert!(
        corrections.iter().any(|(_, a, _)| a.starts_with("safe_pivot:")),
        "expected SafePivot CourseCorrection event, got: {corrections:?}"
    );
    assert!(
        corrections.iter().any(|(_, a, _)| a == "stop_and_ask_user"),
        "expected stop_and_ask_user CourseCorrection event, got: {corrections:?}"
    );

    // 2. Verify the autonomous tool call after StopAndAskUser was HARD-DENIED by reorientation_stop_gate!
    let stop_gate_denied = events.iter().any(|e| match &e.payload {
        SemanticEventPayload::ToolCallObserved { trace } => {
            trace.status == ToolCallStatus::Denied
                && trace
                    .output_preview
                    .as_deref()
                    .is_some_and(|o| o.contains("ERR_REORIENTATION_STOP_GATE"))
        }
        _ => false,
    });
    assert!(
        stop_gate_denied,
        "StopAndAskUser must hard-deny subsequent autonomous tool calls with ERR_REORIENTATION_STOP_GATE"
    );

    // 3. Verify the LLM request after StopAndAskUser stripped autonomous tools (at most ask_user_question left).
    let reqs = provider.requests();
    let stripped_req = reqs.iter().any(|r| {
        !r.tools.iter().any(|t| t.name == "fs_read" || t.name == "pty_exec")
    });
    assert!(
        stripped_req,
        "reason_step must strip autonomous tools once reorientation_stop_gate is active"
    );

    // 4. Verify ObjectiveLedger was persisted durably in SQLite RuntimeState (`key = "reorientation_ledger"`).
    let persisted = h
        .daemon
        .storage()
        .get_session_doc(
            SessionDocKind::RuntimeState,
            &session.session_id,
            "reorientation_ledger",
        )
        .unwrap()
        .expect("reorientation_ledger must be persisted in SQLite RuntimeState");
    let ledger: nexus_graph::ObjectiveLedger =
        serde_json::from_value(persisted).expect("valid ObjectiveLedger JSON");
    assert!(
        ledger.pivots_performed >= 2,
        "persisted ledger must retain pivots_performed >= 2, got {}",
        ledger.pivots_performed
    );
    assert!(
        ledger.latest_checkpoint.is_some(),
        "persisted ledger must retain latest_checkpoint"
    );
}

#[tokio::test]
async fn v031_toolchain_hygiene_and_approve_plan_full_access_guard() {
    let h = boot_v3().await;
    let session = h.create_session("V031 Hygiene & Plan Guard").await;

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "propose_plan".into(),
                json!({
                    "title": "Risky Plan",
                    "markdown": "## Steps\n1. Run commands",
                    "target_execution_mode": "full_access",
                    "steps": [{ "id": "1", "title": "Execute", "status": "pending" }]
                }),
            )]),
            ScriptStep::Text("Plan proposed.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::Plan,
            },
        )
        .await;

    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "Propose a plan").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    // 1. Verify cold turn-1 tools demoted `fs_edit_cas` and deferred secondary daemon tools!
    let req0 = &provider.requests()[0];
    let names: Vec<&str> = req0.tools.iter().map(|t| t.name.as_str()).collect();
    assert!(
        !names.contains(&"fs_edit_cas"),
        "fs_edit_cas must be demoted out of cold turn-1 tools: {names:?}"
    );
    for deferred in [
        "agent_control",
        "session_list",
        "session_search",
        "schedule_create",
        "project_list",
    ] {
        assert!(
            !names.contains(&deferred),
            "secondary tool `{deferred}` should be deferred out of cold turn-1: {names:?}"
        );
    }
    for core in ["fs_read", "edit", "apply_patch", "fs_write", "pty_exec", "glob", "grep", "tool_search", "dispatch_subagent"] {
        assert!(
            names.contains(&core),
            "core tool `{core}` must remain in turn-1: {names:?}"
        );
    }

    // 2. Verify `dispatch_subagent` exposes model/effort/tier/verbosity/thinking/max_steps/mode!
    let subagent_spec = req0
        .tools
        .iter()
        .find(|t| t.name == "dispatch_subagent")
        .expect("dispatch_subagent spec");
    let props = subagent_spec.input_schema["properties"]
        .as_object()
        .expect("properties object");
    for field in [
        "model",
        "effort",
        "tier",
        "verbosity",
        "thinking",
        "max_steps",
        "mode",
    ] {
        assert!(
            props.contains_key(field),
            "dispatch_subagent schema missing `{field}`: {props:?}"
        );
    }

    // 3. Verify `ApprovePlan` guards escalation to `FullAccess` when session is NOT already in FullAccess!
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
        other => panic!("expected SessionPlanReport, got {other:?}"),
    };
    assert_eq!(plan.status, PlanStatus::AwaitingApproval);

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ApprovePlan {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                plan_id: plan.plan_id.clone(),
                target_mode: Some(PermissionMode::FullAccess),
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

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
    assert_eq!(
        meta.permission_mode,
        PermissionMode::AutoEdit,
        "ApprovePlan must guard silent escalation to FullAccess and downgrade to AutoEdit"
    );
}

#[tokio::test]
async fn v031_w_a_p0_1_fs_write_enforces_require_prior_read_on_existing_files() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let target = ws.path().join("unread_target.txt");
    let forced_target = ws.path().join("forced_target.txt");
    std::fs::write(&target, "original-bytes\n").unwrap();
    std::fs::write(&forced_target, "before-force\n").unwrap();

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            // 1. Overwriting an existing unread file via literal `fs_write` without force MUST fail.
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": "unread_target.txt",
                    "content": "clobbered-before-read\n"
                }),
            )]),
            // 2. Reading the file records its observation hash in `observation_ledger`.
            ScriptStep::Tools(vec![(
                "fs_read".into(),
                json!({ "path": "unread_target.txt" }),
            )]),
            // 3. Now `fs_write` without force MUST succeed.
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": "unread_target.txt",
                    "content": "updated-after-read\n"
                }),
            )]),
            // 4. `fs_write` with `force: true` on an unread existing file MUST succeed.
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({
                    "path": "forced_target.txt",
                    "content": "overwritten-with-force\n",
                    "force": true
                }),
            )]),
            ScriptStep::Text("Completed fs_write prior-read verification.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());

    let session = h
        .create_session_in_workspace("V031 fs_write prior read", ws.path())
        .await;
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

    h.start_turn(&session.session_id, "Test fs_write prior-read guard")
        .await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let fs_write_traces: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.payload {
            SemanticEventPayload::ToolCallObserved { trace }
                if trace.tool_name == "fs_write" && trace.status != ToolCallStatus::Running =>
            {
                Some(trace.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        fs_write_traces.len(),
        3,
        "expected 3 completed fs_write traces, got {fs_write_traces:?}"
    );
    assert_eq!(
        fs_write_traces[0].status,
        ToolCallStatus::Failed,
        "first fs_write on existing unread file without force must fail"
    );
    assert!(
        fs_write_traces[0]
            .output_preview
            .as_deref()
            .is_some_and(|p| p.contains("FS_NOT_OBSERVED")),
        "expected FS_NOT_OBSERVED rejection on unread fs_write, got {:?}",
        fs_write_traces[0].output_preview
    );
    assert_eq!(
        fs_write_traces[1].status,
        ToolCallStatus::Succeeded,
        "fs_write after fs_read must succeed"
    );
    assert_eq!(
        fs_write_traces[2].status,
        ToolCallStatus::Succeeded,
        "fs_write with force=true must succeed"
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "updated-after-read\n"
    );
    assert_eq!(
        std::fs::read_to_string(&forced_target).unwrap(),
        "overwritten-with-force\n"
    );
}

//! T22/T23/T24 strict-red: disk-persisted diff hunk decision, .nexusignore + git rewind preserving untracked files, and hard budget gate.
mod v3_tdd_common;
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{
    ApplyDiffHunkDecision, CallerOrigin, CommandId, DiffHunkDecision, PermissionMode, ProjectId,
    RewindScope, SessionBudget,
};
use std::fs;
use v3_tdd_common::{boot_v3, ScriptStep, ScriptedV3Provider, V3Harness};

#[tokio::test]
async fn t22_diff_hunk_decision_persists_real_staged_hunk_and_preserves_crlf() {
    let h = boot_v3().await;
    let ws = tempfile::tempdir().unwrap();
    fs::create_dir_all(ws.path().join("src")).unwrap();
    let original = "pub fn v() -> u32 {\r\n    1\r\n}\r\n";
    fs::write(ws.path().join("src/lib.rs"), original).unwrap();
    let orig_blake3 = blake3::hash(original.as_bytes()).to_hex().to_string();

    let created = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "diff hunk persist".into(),
                workspace_root: Some(ws.path().to_path_buf()),
                permission_mode: Some(PermissionMode::AutoEdit),
            },
        )
        .await;
    let session = match created {
        ServerResponse::SessionCreated { summary } => summary,
        other => panic!("create session failed: {other:?}"),
    };

    let updated = "pub fn v() -> u32 {\r\n    2\r\n}\r\n";
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_edit_cas".into(),
                serde_json::json!({
                    "mutations": [{
                        "kind": "replace_full",
                        "path": "src/lib.rs",
                        "expected_blake3": orig_blake3,
                        "content": updated
                    }]
                }),
            )]),
            ScriptStep::Text("edited".into()),
        ],
        "edited",
    );
    h.install_primary(provider);
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "update src/lib.rs to return 2").await;
    let (_summary, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 5).await;
    let batch = events
        .iter()
        .find_map(|e| match &e.payload {
            SemanticEventPayload::StagedDiffBatch { batch } => Some(batch.clone()),
            _ => None,
        })
        .expect("AutoEdit fs_edit_cas must emit a real StagedDiffBatch");

    // Reject hunk 0 with persist_to_disk=true must revert src/lib.rs back to original CRLF bytes on disk.
    let decision = ApplyDiffHunkDecision {
        session_id: session.session_id.clone(),
        batch_id: batch.batch_id,
        file_path: "src/lib.rs".into(),
        hunk_index: 0,
        decision: DiffHunkDecision::Reject,
        persist_to_disk: true,
    };
    let resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ApplyDiffHunkDecision { decision },
        )
        .await;
    assert!(
        matches!(resp, ServerResponse::DiffHunkDecisionApplied { persisted: true }),
        "hunk decision must persist via backend: {resp:?}"
    );
    let after = fs::read_to_string(ws.path().join("src/lib.rs")).unwrap();
    assert_eq!(after, original, "rejected hunk must restore original CRLF bytes on disk");
}

#[tokio::test]
async fn t23_nexusignore_and_rewind_restore_bash_edits_without_wiping_untracked_gitignore() {
    let h = boot_v3().await;
    let root = tempfile::tempdir().unwrap();
    // Initialize a real git repository with tracked app.txt, .gitignore, and .nexusignore.
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.email", "test@nexus.local"],
        vec!["config", "user.name", "Nexus Test"],
    ] {
        assert!(std::process::Command::new("git").args(&args).current_dir(root.path()).status().unwrap().success());
    }
    fs::create_dir_all(root.path().join("secrets")).unwrap();
    fs::write(root.path().join(".nexusignore"), "secrets/**\n").unwrap();
    fs::write(root.path().join("secrets/token.txt"), "TOP_SECRET_SENTINEL").unwrap();
    fs::write(root.path().join(".gitignore"), "local_untracked.log\n").unwrap();
    fs::write(root.path().join("app.txt"), "ORIGINAL_TRACKED_CONTENT\n").unwrap();
    for args in [vec!["add", ".gitignore", "app.txt"], vec!["commit", "-q", "-m", "init"]] {
        assert!(std::process::Command::new("git").args(&args).current_dir(root.path()).status().unwrap().success());
    }
    fs::write(root.path().join("local_untracked.log"), "KEEP_USER_LOG\n").unwrap();

    // 1. .nexusignore must block reading ignored secrets via FsReadEngine.
    let read = nexus_tools::fs_read::FsReadEngine::new(root.path()).read(
        &nexus_tools::fs_read::FsReadRequest {
            path: "secrets/token.txt".into(),
            start_line: None,
            end_line: None,
            include_hashlines: true,
            max_inline_bytes: None,
        },
    );
    assert!(read.is_err(), ".nexusignore must prevent reading secret fixture, got {read:?}");

    // 2. Session bound to canonical workspace_root + Bash edit + Rewind restores tracked file WITHOUT wiping untracked gitignored file.
    let created = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "isolated rewind".into(),
                workspace_root: Some(root.path().to_path_buf()),
                permission_mode: Some(PermissionMode::FullAccess),
            },
        )
        .await;
    let summary = match created {
        ServerResponse::SessionCreated { summary } => summary,
        other => panic!("session creation failed: {other:?}"),
    };
    let actual = fs::canonicalize(summary.worktree_path.as_deref().expect("worktree_path required")).unwrap();
    let expected = fs::canonicalize(root.path()).unwrap();
    assert_eq!(actual, expected, "session must bind canonical requested root");

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "pty_exec".into(),
                serde_json::json!({"command": ["/bin/sh", "-c", "printf 'MUTATED_BY_BASH\\n' > app.txt"]}),
            )]),
            ScriptStep::Text("mutated via bash".into()),
        ],
        "mutated via bash",
    );
    h.install_primary(provider);
    let mut rx = h.subscribe();
    h.start_turn(&summary.session_id, "modify app.txt via shell").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &summary.session_id, 5).await;
    assert_eq!(fs::read_to_string(root.path().join("app.txt")).unwrap(), "MUTATED_BY_BASH\n");

    let _rev = h.daemon.sessions().get_actor(&summary.session_id).unwrap().summary().await.unwrap().state_rev;
    let rewound = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UndoLastTurn {
                command_id: CommandId::new(),
                session_id: summary.session_id,
                target_ledger_seq: Some(0),
                scope: RewindScope::CodeAndConversation,
            },
        )
        .await;
    assert!(
        !matches!(rewound, ServerResponse::Error { .. }),
        "RewindSession must succeed: {rewound:?}"
    );
    assert_eq!(
        fs::read_to_string(root.path().join("app.txt")).unwrap(),
        "ORIGINAL_TRACKED_CONTENT\n",
        "shadow-Git rewind must restore Bash-edited tracked files"
    );
    assert_eq!(
        fs::read_to_string(root.path().join("local_untracked.log")).unwrap(),
        "KEEP_USER_LOG\n",
        "rewind must NEVER wipe untracked .gitignored user files"
    );
}

#[tokio::test]
async fn t24_token_usd_hard_budget_gate_blocks_before_provider_dispatch() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::Text("should never dispatch".into())],
        "unused",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("budget gate").await;
    let configured = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionBudget {
                session_id: session.session_id.clone(),
                budget: SessionBudget {
                    max_tokens: Some(10),
                    max_cost_usd: Some(0.0001),
                },
            },
        )
        .await;
    assert!(
        matches!(configured, ServerResponse::SessionBudgetSet { .. }),
        "session must accept hard budget cap: {configured:?}"
    );
    let rev = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap()
        .state_rev;
    let blocked = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SubmitPrompt {
                command_id: CommandId::new(),
                session_id: session.session_id,
                expected_state_rev: rev,
                prompt: "generate a long response".into(),
            },
        )
        .await;
    match blocked {
        ServerResponse::Error { code, .. } => assert_eq!(code, "ERR_SESSION_BUDGET_EXCEEDED"),
        other => panic!("budget gate must reject before provider dispatch: {other:?}"),
    }
    assert_eq!(
        provider.request_count(),
        0,
        "hard budget must be enforced before any provider dispatch"
    );
}

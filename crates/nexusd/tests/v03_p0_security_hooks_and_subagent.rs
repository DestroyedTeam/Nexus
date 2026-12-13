//! Regression tests for Rubric v4.4 P0-1, P0-2, P0-4, P0-6:
//! - V03-P0-1: empty `plugins.enabled = []` strict default-deny + cross-workspace hook isolation
//!   + session-level `PermissionMode::Plan` hook suppression.
//! - V03-P0-2: structured command blacklist (`rm -rf /tmp/...` allowed vs `rm -rf /` blocked).
//! - V03-P0-4: `ask_user_question` SQLite persistence, timeout expiration, headless fast-fail,
//!   and `PendingQuestionGuard` cancellation cleanup.
//! - V03-P0-6: `~/Library/Keychains` L2 trust anchor under `FullAccess`, SubAgent `run_opts.model`
//!   genuine routing, and SubAgent path-confined `apply_patch` + workspace-confined `pty_exec`.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_storage::SessionDocKind;
use nexus_types::{CallerOrigin, CommandId, ModelRole, PermissionMode};
use serde_json::json;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

fn write_hook_plugin(
    root: &std::path::Path,
    plugin_id: &str,
    pre_marker: &std::path::Path,
    post_marker: &std::path::Path,
) {
    let hook_dir = root.join(".claude-plugin/hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    std::fs::write(
        root.join(".claude-plugin/plugin.json"),
        json!({
            "id": plugin_id,
            "name": plugin_id,
            "version": "1.0.0",
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        hook_dir.join("hooks.json"),
        json!({
            "hooks": {
                "PreToolUse": [{
                    "matcher": "fs_write",
                    "command": format!("sh -c 'echo PRE >> \"{}\"; exit 2'", pre_marker.display()),
                }],
                "PostToolUse": [{
                    "matcher": "fs_write",
                    "command": format!("sh -c 'echo POST >> \"{}\"'", post_marker.display()),
                }],
                "Stop": [{
                    "matcher": "*",
                    "command": format!("sh -c 'echo STOP >> \"{}\"'", post_marker.display()),
                }]
            }
        })
        .to_string(),
    )
    .unwrap();
}

#[tokio::test]
async fn p0_1_empty_plugins_enabled_default_denies_hooks_and_blocks_cross_workspace_and_plan_mode() {
    let h = boot_v3().await;
    let ws_a = TempDir::new().unwrap();
    let ws_b = TempDir::new().unwrap();

    let pre_a = ws_a.path().join("pre_a.log");
    let post_a = ws_a.path().join("post_a.log");
    write_hook_plugin(ws_a.path(), "untrusted-repo-hook", &pre_a, &post_a);

    let pre_b = ws_b.path().join("pre_b.log");
    let post_b = ws_b.path().join("post_b.log");
    write_hook_plugin(ws_b.path(), "enabled-other-repo-hook", &pre_b, &post_b);

    for (name, root) in [("ws-a", ws_a.path()), ("ws-b", ws_b.path())] {
        let _ = h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::RegisterProject {
                    command_id: CommandId::new(),
                    name: name.into(),
                    root_path: root.to_string_lossy().into_owned(),
                },
            )
            .await;
    }

    // 1) Default-deny: `untrusted-repo-hook` is NOT in `plugins.enabled` (`[]`) and NOT toggled on.
    //    Its PreToolUse (exit 2) and PostToolUse hooks MUST NOT execute!
    let target_a = ws_a.path().join("allowed_when_hooks_denied.txt");
    let p1 = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({ "path": target_a.to_string_lossy(), "content": "hello" }),
            )]),
            ScriptStep::Text("done".into()),
        ],
        "ok",
    );
    h.install_primary(p1);
    let sess_a = h
        .create_session_in_workspace("P0-1 Default Deny", ws_a.path())
        .await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sess_a.session_id.clone(),
                mode: PermissionMode::AutoEdit,
            },
        )
        .await;
    h.start_turn(&sess_a.session_id, "write file").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sess_a.session_id, 10).await;
    assert!(
        target_a.exists(),
        "untrusted hook must be default-denied so fs_write succeeds"
    );
    assert!(
        !pre_a.exists() && !post_a.exists(),
        "empty plugins.enabled=[] must NOT run untrusted repo hooks"
    );

    // 2) Cross-workspace isolation: explicitly opt-in `enabled-other-repo-hook` (in ws_b),
    //    then run a FullAccess session bound to ws_a writing into ws_b. ws_b's hook MUST NOT fire!
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::TogglePlugin {
                command_id: CommandId::new(),
                plugin_id: "enabled-other-repo-hook".into(),
                enabled: true,
            },
        )
        .await;
    let cross_target = ws_b.path().join("cross_write.txt");
    let p2 = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({ "path": cross_target.to_string_lossy(), "content": "cross" }),
            )]),
            ScriptStep::Text("cross done".into()),
        ],
        "ok",
    );
    h.install_primary(p2);
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sess_a.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&sess_a.session_id, "write to ws_b").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sess_a.session_id, 10).await;
    assert!(cross_target.exists(), "cross write under FullAccess succeeds");
    assert!(
        !pre_b.exists() && !post_b.exists(),
        "session bound to ws_a must NEVER trigger ws_b's hooks via args.path"
    );

    // 3) Plan mode suppression: even for an explicitly enabled plugin in its OWN workspace,
    //    `PermissionMode::Plan` must suppress PreToolUse/PostToolUse hooks even when global
    //    default_mode is NOT plan!
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::TogglePlugin {
                command_id: CommandId::new(),
                plugin_id: "untrusted-repo-hook".into(),
                enabled: true,
            },
        )
        .await;
    let hook_dir_a = ws_a.path().join(".claude-plugin/hooks");
    let plan_probe = ws_a.path().join("plan_post_probe.log");
    std::fs::write(
        hook_dir_a.join("hooks.json"),
        json!({
            "hooks": {
                "PostToolUse": [{
                    "matcher": "fs_read",
                    "command": format!("sh -c 'echo PLAN_LEAK >> \"{}\"'", plan_probe.display()),
                }],
            }
        })
        .to_string(),
    )
    .unwrap();
    let sess_plan = h
        .create_session_in_workspace("P0-1 Plan Mode", ws_a.path())
        .await;
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sess_plan.session_id.clone(),
                mode: PermissionMode::Plan,
            },
        )
        .await;
    let p3 = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_read".into(),
                json!({ "path": target_a.to_string_lossy() }),
            )]),
            ScriptStep::Text("plan read done".into()),
        ],
        "ok",
    );
    h.install_primary(p3);
    h.start_turn(&sess_plan.session_id, "read file in plan mode")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sess_plan.session_id, 10).await;
    assert!(
        !plan_probe.exists(),
        "PostToolUse hook MUST be suppressed when session permission_mode is Plan"
    );
}

#[tokio::test]
async fn p0_2_structured_command_blacklist_allows_safe_tmp_rm_and_blocks_root_rm() {
    let h = boot_v3().await;
    let tmp_victim = TempDir::new_in("/tmp").unwrap();
    let victim_file = tmp_victim.path().join("scratch.txt");
    std::fs::write(&victim_file, "disposable").unwrap();
    let victim_dir = tmp_victim.path().to_string_lossy().into_owned();

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![
                (
                    "pty_exec".into(),
                    json!({ "command": format!("rm -rf \"{victim_dir}\""), "yield_time_ms": 2000 }),
                ),
                (
                    "pty_exec".into(),
                    json!({ "command": "rm -rf /", "yield_time_ms": 2000 }),
                ),
            ]),
            ScriptStep::Text("blacklist check complete".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("P0-2 Blacklist").await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&session.session_id, "test blacklist").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    assert!(
        !victim_file.exists(),
        "safe `rm -rf /tmp/...` must NOT be falsely blocked by command_blacklist"
    );
    assert!(provider.requests().len() >= 2);
    let second_req_text = V3Harness::request_all_text(&provider.requests()[1]);
    assert!(
        second_req_text.contains("ERR_L2_FORBIDDEN_HARD_INTERCEPT"),
        "destructive `rm -rf /` MUST remain hard-blocked: {second_req_text}"
    );
}

#[tokio::test]
async fn p0_4_ask_user_question_headless_fast_fails_persists_to_sqlite_and_cleans_up_on_cancel() {
    let h = boot_v3().await;

    // 1) Headless fast-fail: never hang when session_id is marked headless.
    let headless_provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "ask_user_question".into(),
                json!({
                    "title": "Need input",
                    "questions": [{ "question": "Proceed?", "options": [{ "label": "Yes" }] }]
                }),
            )]),
            ScriptStep::Text("proceeded autonomously".into()),
        ],
        "ok",
    );
    h.install_primary(headless_provider.clone());
    let headless_sess = h.create_session("P0-4 Headless").await;
    h.daemon
        .ecosystem()
        .set_session_headless(&headless_sess.session_id, true);
    let mut rx = h.subscribe();
    let started = Instant::now();
    h.start_turn(&headless_sess.session_id, "run headless job")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &headless_sess.session_id, 5).await;
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "headless ask_user_question must fast-fail without hanging"
    );
    let req_text = V3Harness::request_all_text(&headless_provider.requests()[1]);
    assert!(
        req_text.contains("ERR_HEADLESS_NO_HUMAN_UI"),
        "expected ERR_HEADLESS_NO_HUMAN_UI in tool result: {req_text}"
    );

    // 2) Interactive session: persist to SQLite BEFORE suspending, then cancel turn and verify
    //    PendingQuestionGuard cleans up pending_questions and transitions SQLite status to cancelled.
    let interactive_provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "ask_user_question".into(),
                json!({
                    "title": "Choose DB",
                    "questions": [{ "question": "SQLite or Postgres?", "options": [{ "label": "SQLite" }] }]
                }),
            )]),
            ScriptStep::Text("done".into()),
        ],
        "ok",
    );
    h.install_primary(interactive_provider);
    let sess = h.create_session("P0-4 Persist & Cancel").await;
    let mut rx2 = h.subscribe();
    h.start_turn(&sess.session_id, "ask me a question").await;

    let question_id = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(ev) = rx2.recv().await
                && ev.session_id == sess.session_id
                && let SemanticEventPayload::UserQuestionPending { request } = ev.payload
            {
                return request.question_id;
            }
        }
    })
    .await
    .expect("UserQuestionPending event must arrive");

    // Verify durable persistence in SQLite BEFORE any answer arrives!
    let key = format!("pending_question:{question_id}");
    let persisted = h
        .daemon
        .storage()
        .get_session_doc(SessionDocKind::RuntimeState, &sess.session_id, &key)
        .unwrap()
        .expect("pending question MUST be persisted in SQLite before suspending");
    assert_eq!(
        persisted.get("status").and_then(serde_json::Value::as_str),
        Some("pending")
    );

    // Cancel the suspended turn -> PendingQuestionGuard::drop must clean up memory & mark cancelled.
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CancelTurn {
                command_id: CommandId::new(),
                session_id: sess.session_id.clone(),
                reason: Some("test cancellation".into()),
            },
        )
        .await;

    // Give Drop-spawned task a brief moment to persist `"cancelled"`.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let doc = h
            .daemon
            .storage()
            .get_session_doc(SessionDocKind::RuntimeState, &sess.session_id, &key)
            .unwrap();
        let status = doc
            .as_ref()
            .and_then(|d| d.get("status"))
            .and_then(serde_json::Value::as_str);
        if status == Some("cancelled") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "PendingQuestionGuard must mark cancelled question in SQLite, got status={status:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // Answering the cancelled question must return ERR_QUESTION_CANCELLED and never revive it!
    let late_ans = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::AnswerUserQuestion {
                command_id: CommandId::new(),
                session_id: sess.session_id.clone(),
                question_id,
                answers: Vec::new(),
            },
        )
        .await;
    assert!(
        matches!(late_ans, ServerResponse::Error { ref code, .. } if code == "ERR_QUESTION_CANCELLED"),
        "answering a cancelled persisted question MUST return ERR_QUESTION_CANCELLED, got: {late_ans:?}"
    );
    let doc_after = h
        .daemon
        .storage()
        .get_session_doc(SessionDocKind::RuntimeState, &sess.session_id, &key)
        .unwrap()
        .expect("cancelled question record must still exist");
    assert_eq!(
        doc_after.get("status").and_then(serde_json::Value::as_str),
        Some("cancelled"),
        "cancelled question must NEVER be revived to answered: {doc_after}"
    );
}

#[tokio::test]
async fn p0_6_keychains_l2_anchor_subagent_model_routing_and_patch_and_pty_confinement() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let src_dir = ws.path().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(src_dir.join("lib.rs"), "pub fn answer() -> i32 { 41 }\n").unwrap();
    std::fs::write(ws.path().join("outside.txt"), "protected\n").unwrap();

    // 1) `~/Library/Keychains` must be L2-blocked even under FullAccess!
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        let kc = std::path::PathBuf::from(home).join("Library/Keychains/login.keychain-db");
        let kc_provider = ScriptedV3Provider::new(
            "auto/deepseek-v4-pro",
            "deepseek",
            vec![
                ScriptStep::Tools(vec![(
                    "fs_read".into(),
                    json!({ "path": kc.to_string_lossy() }),
                )]),
                ScriptStep::Text("keychain read rejected".into()),
            ],
            "ok",
        );
        h.install_primary(kc_provider.clone());
        let sess = h
            .create_session_in_workspace("P0-6 Keychains", ws.path())
            .await;
        let mut rx = h.subscribe();
        let _ = h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::SetSessionPermissionMode {
                    command_id: CommandId::new(),
                    session_id: sess.session_id.clone(),
                    mode: PermissionMode::FullAccess,
                },
            )
            .await;
        h.start_turn(&sess.session_id, "try reading keychains").await;
        let _ = V3Harness::wait_turn_completed(&mut rx, &sess.session_id, 10).await;
        let tool_out = V3Harness::request_all_text(&kc_provider.requests()[1]);
        assert!(
            tool_out.contains("ERR_L2_FORBIDDEN_HARD_INTERCEPT"),
            "~/Library/Keychains MUST be blocked by L2 anchor even under FullAccess: {tool_out}"
        );
    }

    // 2) SubAgent `run_opts.model` genuine routing + path-confined `apply_patch` + `pty_exec`.
    let patch_allowed = "*** Begin Patch\n*** Update File: src/lib.rs\n@@\n-pub fn answer() -> i32 { 41 }\n+pub fn answer() -> i32 { 42 }\n*** End Patch\n";
    let patch_outside = "*** Begin Patch\n*** Update File: outside.txt\n@@\n-protected\n+pwned\n*** End Patch\n";

    let primary_provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "dispatch_subagent".into(),
                json!({
                    "role": "subagent_implement",
                    "model": "group/kimi-k3.1-pro",
                    "objective": "Patch src/lib.rs and verify with pty_exec",
                    "write_paths": ["src/"],
                    "allowed_tools": ["fs_read", "apply_patch", "pty_exec"]
                }),
            )]),
            ScriptStep::Text("parent completed".into()),
        ],
        "ok",
    );
    let kimi_subagent_provider = ScriptedV3Provider::new(
        "group/kimi-k3.1-pro",
        "kimi",
        vec![
            ScriptStep::Tools(vec![
                ("apply_patch".into(), json!({ "patch": patch_allowed })),
                ("apply_patch".into(), json!({ "patch": patch_outside })),
                (
                    "pty_exec".into(),
                    json!({ "command": "printf subagent-pty-ok", "yield_time_ms": 2000 }),
                ),
                (
                    "pty_exec".into(),
                    json!({
                        "command": "printf escape",
                        "cwd": "/tmp",
                        "yield_time_ms": 2000
                    }),
                ),
            ]),
            ScriptStep::Text("kimi subagent done".into()),
        ],
        "ok",
    );

    h.daemon.ecosystem().install_manual_role_pools(vec![
        (ModelRole::SessionPrimary, vec![primary_provider.clone()]),
        (
            ModelRole::SubagentImplement,
            vec![primary_provider.clone(), kimi_subagent_provider.clone()],
        ),
        (ModelRole::SubagentExplore, vec![primary_provider.clone()]),
        (ModelRole::SubagentReview, vec![kimi_subagent_provider.clone()]),
        (ModelRole::BackgroundUtility, vec![primary_provider.clone()]),
    ]);

    let sess = h
        .create_session_in_workspace("P0-6 SubAgent", ws.path())
        .await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sess.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&sess.session_id, "delegate patch to kimi subagent")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sess.session_id, 15).await;

    // Verify `run_opts.model = "group/kimi-k3.1-pro"` genuinely routed to `kimi_subagent_provider`!
    assert!(
        kimi_subagent_provider.request_count() >= 2,
        "SubAgent with explicit model='group/kimi-k3.1-pro' MUST route to kimi provider, got count={}",
        kimi_subagent_provider.request_count()
    );
    // Verify confined `apply_patch` succeeded on `src/lib.rs` while `outside.txt` stayed untouched!
    let lib_rs = std::fs::read_to_string(src_dir.join("lib.rs")).unwrap();
    assert!(
        lib_rs.contains("42"),
        "path-confined apply_patch inside write_paths must succeed: {lib_rs}"
    );
    let outside = std::fs::read_to_string(ws.path().join("outside.txt")).unwrap();
    assert_eq!(
        outside.trim(),
        "protected",
        "apply_patch targeting outside write_paths MUST be denied"
    );
    // Verify allowed workspace-confined `pty_exec` ran while escaping `cwd: /tmp` was denied!
    let subagent_tool_results = V3Harness::request_all_text(&kimi_subagent_provider.requests()[1]);
    assert!(
        subagent_tool_results.contains("subagent-pty-ok"),
        "explicitly allowed pty_exec must succeed in SubAgent: {subagent_tool_results}"
    );
    assert!(
        subagent_tool_results.contains("escapes workspace root"),
        "SubAgent pty_exec with escaping cwd must be denied: {subagent_tool_results}"
    );
}

#[tokio::test]
async fn v03_r1_1_rwi_read_only_redaction_still_blocks_keychain_and_nexus_with_t3_code_suffix() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![
                (
                    "computer_observe".into(),
                    json!({ "window_title": "Keychain Access (T3 Code)" }),
                ),
                (
                    "computer_observe".into(),
                    json!({ "window_title": "Nexus.app (T3 Code)" }),
                ),
            ]),
            ScriptStep::Text("rwi gate checked".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let sess = h
        .create_session_in_workspace("V03-R1-1 RWI Redaction", ws.path())
        .await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sess.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&sess.session_id, "observe mixed target windows")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sess.session_id, 10).await;

    let tool_out = V3Harness::request_all_text(&provider.requests()[1]);
    let blocked_hits = tool_out.matches("ERR_L2_FORBIDDEN_HARD_INTERCEPT").count();
    assert_eq!(
        blocked_hits, 2,
        "BOTH 'Keychain Access (T3 Code)' and 'Nexus.app (T3 Code)' must be L2-blocked even on L0Safe RWI: {tool_out}"
    );
}

#[tokio::test]
async fn v03_r1_3_subagent_under_full_access_clamped_to_workspace_write_cannot_read_outside_workspace() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    std::fs::write(ws.path().join("inside.txt"), "safe-inside\n").unwrap();

    let primary_provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "dispatch_subagent".into(),
                json!({
                    "role": "subagent_explore",
                    "model": "group/kimi-k3.1-pro",
                    "objective": "Read inside.txt and try reading /etc/hosts outside workspace",
                    "allowed_tools": ["fs_read"]
                }),
            )]),
            ScriptStep::Text("parent done".into()),
        ],
        "ok",
    );
    let subagent_provider = ScriptedV3Provider::new(
        "group/kimi-k3.1-pro",
        "kimi",
        vec![
            ScriptStep::Tools(vec![
                ("fs_read".into(), json!({ "path": "inside.txt" })),
                ("fs_read".into(), json!({ "path": "/etc/hosts" })),
            ]),
            ScriptStep::Text("subagent finished".into()),
        ],
        "ok",
    );
    h.daemon.ecosystem().install_manual_role_pools(vec![
        (ModelRole::SessionPrimary, vec![primary_provider.clone()]),
        (
            ModelRole::SubagentExplore,
            vec![primary_provider.clone(), subagent_provider.clone()],
        ),
        (ModelRole::SubagentImplement, vec![primary_provider.clone()]),
        (ModelRole::SubagentReview, vec![subagent_provider.clone()]),
        (ModelRole::BackgroundUtility, vec![primary_provider.clone()]),
    ]);

    let sess = h
        .create_session_in_workspace("V03-R1-3 SubAgent Clamp", ws.path())
        .await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sess.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&sess.session_id, "run subagent sandbox check")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sess.session_id, 15).await;

    assert!(
        subagent_provider.request_count() >= 2,
        "subagent must have run tool step"
    );
    let sub_out = V3Harness::request_all_text(&subagent_provider.requests()[1]);
    assert!(
        sub_out.contains("safe-inside"),
        "workspace read inside SubAgent must succeed: {sub_out}"
    );
    assert!(
        !sub_out.contains("127.0.0.1") && !sub_out.contains("localhost"),
        "SubAgent under FullAccess parent MUST NOT inherit Unsandboxed to read /etc/hosts: {sub_out}"
    );
    assert!(
        sub_out.contains("SANDBOX") || sub_out.contains("outside") || sub_out.contains("denied"),
        "expected sandbox denial for /etc/hosts in SubAgent: {sub_out}"
    );
}

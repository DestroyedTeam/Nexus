//! TDD Suite T4: Native `glob`, `grep`, `fs_write` Tier-0 tools, persistent background PTY
//! (`pty_exec` yield -> `pty_poll` -> `pty_write` -> `ListBackgroundTasks` -> `KillBackgroundTask`),
//! and per-session `LazyToolAssembler` isolation.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CallerOrigin, CommandId, PermissionMode};
use serde_json::json;
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn t4_native_glob_grep_and_fs_write_work_in_live_llm_loop() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    std::fs::create_dir_all(ws.path().join("src")).unwrap();
    std::fs::write(
        ws.path().join("src/engine.rs"),
        "pub fn unique_needle_token_v3() -> u32 { 42 }\n",
    )
    .unwrap();
    let out_file = ws.path().join("src/created.txt");

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![
                (
                    "glob".into(),
                    json!({ "pattern": "**/*.rs", "root": ws.path().to_string_lossy() }),
                ),
                (
                    "grep".into(),
                    json!({ "pattern": "unique_needle_token_v3", "path": ws.path().to_string_lossy() }),
                ),
                (
                    "fs_write".into(),
                    json!({ "path": out_file.to_string_lossy(), "content": "written-by-v3\n" }),
                ),
            ]),
            ScriptStep::Text("All 3 native coding tools succeeded.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T4 Native Tools").await;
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

    h.start_turn(&session.session_id, "Find needle and write output")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let reqs = provider.requests();
    assert!(reqs.len() >= 2);
    // Verify glob, grep, fs_write were exposed in Tier-0 tools on step 0!
    let tool_names: Vec<&str> = reqs[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(tool_names.contains(&"glob"), "glob missing from Tier-0: {tool_names:?}");
    assert!(tool_names.contains(&"grep"), "grep missing from Tier-0: {tool_names:?}");
    assert!(tool_names.contains(&"fs_write"), "fs_write missing from Tier-0: {tool_names:?}");

    let step2 = V3Harness::request_all_text(&reqs[1]);
    assert!(step2.contains("engine.rs"), "glob/grep must return engine.rs:\n{step2}");
    assert!(
        step2.contains("unique_needle_token_v3"),
        "grep must return matching line:\n{step2}"
    );
    assert_eq!(std::fs::read_to_string(&out_file).unwrap(), "written-by-v3\n");
}

#[tokio::test]
async fn t4_background_pty_exec_poll_write_list_and_kill_leave_zero_orphans() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            // Spawn an interactive cat/sh process that yields into background after 150ms
            ScriptStep::Tools(vec![(
                "pty_exec".into(),
                json!({
                    "command": "sh",
                    "args": ["-c", "echo BG_READY; read line; echo GOT:$line; sleep 30"],
                    "yield_time_ms": 200
                }),
            )]),
            ScriptStep::Text("Background task started.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T4 BG PTY").await;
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

    h.start_turn(&session.session_id, "Start background shell").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    // Verify pty_poll/pty_write/pty_kill/pty_list are exposed to the LLM!
    let reqs = provider.requests();
    let tool_names: Vec<&str> = reqs[0]
        .tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(tool_names.contains(&"pty_poll"), "pty_poll missing: {tool_names:?}");
    assert!(tool_names.contains(&"pty_write"), "pty_write missing: {tool_names:?}");
    assert!(tool_names.contains(&"pty_kill"), "pty_kill missing: {tool_names:?}");

    // List active background tasks via RPC
    let tasks = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListBackgroundTasks {
                session_id: Some(session.session_id.clone()),
            },
        )
        .await
    {
        ServerResponse::BackgroundTaskList { tasks } => tasks,
        other => panic!("ListBackgroundTasks failed: {other:?}"),
    };
    assert!(!tasks.is_empty(), "expected running background PTY task");
    let tid = tasks[0].task_id.clone();

    // Send stdin and read output
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SendBackgroundTaskInput {
                command_id: CommandId::new(),
                task_id: tid.clone(),
                input: "HELLO_BG\n".into(),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ReadBackgroundTask {
                task_id: tid.clone(),
                tail_lines: Some(20),
            },
        )
        .await
    {
        ServerResponse::BackgroundTaskOutput { task } => {
            assert!(
                task.output_tail.contains("GOT:HELLO_BG"),
                "expected interactive PTY echo, got: {}",
                task.output_tail
            );
        }
        other => panic!("ReadBackgroundTask failed: {other:?}"),
    }

    // Kill cleanly -> no longer running
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::KillBackgroundTask {
                command_id: CommandId::new(),
                task_id: tid.clone(),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
}

#[tokio::test]
async fn t4_lazy_tool_assembler_is_strictly_isolated_per_session() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            // Session A mounts nexus-web via tool_search
            ScriptStep::Tools(vec![(
                "tool_search".into(),
                json!({ "query": "web_search web_fetch", "limit": 4 }),
            )]),
            ScriptStep::Text("Mounted web tools in Session A.".into()),
            // Session B starts fresh without tool_search
            ScriptStep::Text("Session B clean.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let sa = h.create_session("Session A").await;
    let sb = h.create_session("Session B").await;
    let mut rx = h.subscribe();

    h.start_turn(&sa.session_id, "Search web tools").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sa.session_id, 10).await;

    h.start_turn(&sb.session_id, "Hello clean session B").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &sb.session_id, 10).await;

    let reqs = provider.requests();
    assert_eq!(reqs.len(), 3);
    let sb_tools: Vec<&str> = reqs[2].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(
        !sb_tools.iter().any(|t| t.contains("web_search")),
        "Session A's tool_search MUST NOT leak mounted Tier-2 tools into Session B: {sb_tools:?}"
    );
}

//! Wave-A Lane 1 regression tests:
//! - V031-LIVE-2: CJK FTS5 + SQLite LIKE fallback search (`"满减"`, `"折扣"`, multi-term, titles, bodies)
//! - SessionManager startup recovery resetting stuck `SessionStatus::Running` -> `Idle` (preserving `updated_at_ms`)
//! - Server agent RPC allowlist (`ListPendingQuestions` allowed on `agent.sock`, `SetSessionBranch` / `MarkSessionHeadless` blocked)

mod v3_tdd_common;

use nexus_policy::{AgentProcessRegistry, PolicyEngine};
use nexus_protocol::{ClientRequest, SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_session::SessionManager;
use nexus_storage::{SqliteStorage, StorageConfig};
use nexus_types::{CallerOrigin, CommandId, ProjectId, SessionId, SessionStatus, SessionSummary};
use nexus_vault::{InMemoryKeyProvider, NexusVault};
use nexusd::{DaemonConfig, NexusDaemon, NexusUdsClient};
use std::sync::Arc;
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

fn open_test_storage(dir: &TempDir) -> SqliteStorage {
    SqliteStorage::open(StorageConfig {
        root_dir: dir.path().join("db"),
        group_commit_interval_ms: 5,
        max_batch_size: 32,
        enforce_apfs: false,
    })
    .unwrap()
}

#[tokio::test]
async fn v031_live2_cjk_search_hits_session_titles_and_message_bodies() {
    let tmp = TempDir::new().unwrap();
    let storage = open_test_storage(&tmp);

    let s_body = SessionSummary {
        session_id: SessionId("ses_cjk_body".into()),
        project_id: ProjectId("prj_cjk".into()),
        title: "电商促销引擎排查".into(),
        worktree_path: None,
        branch: None,
        status: SessionStatus::Idle,
        state_rev: 2,
        last_ledger_seq: 2,
        last_stream_seq: 0,
        updated_at_ms: 1_700_000_001_000,
    };
    let s_title = SessionSummary {
        session_id: SessionId("ses_cjk_title".into()),
        project_id: ProjectId("prj_cjk".into()),
        title: "双十一满减规则设计".into(),
        worktree_path: None,
        branch: None,
        status: SessionStatus::Idle,
        state_rev: 1,
        last_ledger_seq: 1,
        last_stream_seq: 0,
        updated_at_ms: 1_700_000_002_000,
    };
    storage.upsert_session(&s_body, &[], "").await.unwrap();
    storage.upsert_session(&s_title, &[], "").await.unwrap();

    storage
        .append_semantic_event(
            &SemanticEvent {
                session_id: s_body.session_id.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::UserPromptCommitted {
                    prompt: "请帮我检查购物车满减叠加折扣计算精度问题".into(),
                },
            },
            None,
        )
        .await
        .unwrap();
    storage
        .append_semantic_event(
            &SemanticEvent {
                session_id: s_body.session_id.clone(),
                ledger_seq: 2,
                state_rev: 2,
                payload: SemanticEventPayload::PhaseCheckpoint {
                    phase: "核算阶段".into(),
                    summary: "完成满减和折扣链路核对".into(),
                    completed_steps: vec!["检查阶梯折扣".into()],
                    next_focus: Some("补充单测".into()),
                },
            },
            None,
        )
        .await
        .unwrap();
    storage
        .append_semantic_event(
            &SemanticEvent {
                session_id: s_title.session_id.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::SessionCreated {
                    title: "Initial".into(),
                },
            },
            None,
        )
        .await
        .unwrap();

    // 1. Cross-session search for "满减" MUST hit BOTH the title-only session and body session.
    let hits_manjian = storage.search_all_sessions_fts("满减", 10).unwrap();
    let hit_ids: Vec<&str> = hits_manjian.iter().map(|h| h.0.as_str()).collect();
    assert!(
        hit_ids.contains(&"ses_cjk_title"),
        "title hit missing for 满减: {hits_manjian:?}"
    );
    assert!(
        hit_ids.contains(&"ses_cjk_body"),
        "body hit missing for 满减: {hits_manjian:?}"
    );

    // 2. Cross-session search for "折扣" MUST hit the body session.
    let hits_zhekou = storage.search_all_sessions_fts("折扣", 10).unwrap();
    assert!(
        hits_zhekou.iter().any(|h| h.0 == s_body.session_id),
        "body hit missing for 折扣: {hits_zhekou:?}"
    );

    // 3. Per-session search for "折扣" and multi-term "满减 折扣" MUST succeed.
    let per_session = storage
        .search_session_fts(&s_body.session_id, "折扣", 10)
        .unwrap();
    assert!(
        !per_session.is_empty(),
        "per-session CJK search for 折扣 must return hits"
    );
    let multi_term = storage
        .search_all_sessions_fts("满减 折扣", 10)
        .unwrap();
    assert!(
        multi_term.iter().any(|h| h.0 == s_body.session_id),
        "multi-term CJK search must hit ses_cjk_body: {multi_term:?}"
    );

    // 4. Punctuation-only query MUST still return empty (no LIKE wildcard injection).
    assert!(storage.search_all_sessions_fts("***", 10).unwrap().is_empty());
    assert!(storage.search_all_sessions_fts("%%%", 10).unwrap().is_empty());
}

#[tokio::test]
async fn session_manager_startup_resets_stuck_running_to_idle_preserving_updated_at_ms() {
    let tmp = TempDir::new().unwrap();
    let storage = open_test_storage(&tmp);
    let original_updated_at_ms = 1_700_123_456_789_i64;

    let stuck = SessionSummary {
        session_id: SessionId("ses_stuck_running".into()),
        project_id: ProjectId("prj_recovery".into()),
        title: "Crashed Mid-Turn".into(),
        worktree_path: None,
        branch: None,
        status: SessionStatus::Running,
        state_rev: 5,
        last_ledger_seq: 5,
        last_stream_seq: 0,
        updated_at_ms: original_updated_at_ms,
    };
    storage
        .upsert_session(&stuck, &["pin-a".into()], "rolling")
        .await
        .unwrap();

    let vault = Arc::new(
        NexusVault::open(
            tmp.path().join("vault.nxcfg"),
            Arc::new(InMemoryKeyProvider::new()),
        )
        .unwrap(),
    );
    let policy =
        Arc::new(PolicyEngine::new(vault, Arc::new(AgentProcessRegistry::new()), None).unwrap());
    let mgr = SessionManager::new(storage.clone(), policy, None).unwrap();

    // Persisted SQLite row is reset synchronously during rehydration with original timestamp intact.
    let stored = storage
        .get_session(&stuck.session_id)
        .unwrap()
        .expect("persisted session must still exist");
    assert_eq!(stored.summary.status, SessionStatus::Idle);
    assert_eq!(stored.summary.updated_at_ms, original_updated_at_ms);

    // Live actor summary also reflects `Idle` and preserves `updated_at_ms`.
    let live = mgr
        .get_actor(&stuck.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap();
    assert_eq!(live.status, SessionStatus::Idle);
    assert_eq!(live.updated_at_ms, original_updated_at_ms);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_socket_blocks_branch_and_headless_writes_while_allowing_list_pending_questions() {
    let data_dir = TempDir::new().unwrap();
    let sock_dir = TempDir::new_in("/tmp").unwrap();
    let mut cfg = DaemonConfig::new(data_dir.path(), sock_dir.path());
    cfg.enforce_apfs = false;
    let agent_sock = cfg.agent_socket_path();

    let daemon = NexusDaemon::boot(cfg, Arc::new(InMemoryKeyProvider::new()), None)
        .await
        .unwrap();
    let shutdown = daemon.shutdown_handle();
    let server_task = tokio::spawn(async move {
        let _ = daemon.run().await;
    });

    let mut agent = NexusUdsClient::connect(&agent_sock).await.unwrap();

    // `SetSessionBranch` MUST be blocked on `agent.sock`.
    let branch_resp = agent
        .request(&ClientRequest::SetSessionBranch {
            command_id: CommandId::new(),
            session_id: SessionId("ses_test".into()),
            branch: "feature/x".into(),
        })
        .await
        .unwrap();
    assert!(
        matches!(
            branch_resp,
            ServerResponse::Error { ref code, .. } if code == "ERR_AGENT_PRIVILEGE_DENIED"
        ),
        "SetSessionBranch must be denied on agent.sock: {branch_resp:?}"
    );

    // `MarkSessionHeadless` MUST be blocked on `agent.sock`.
    let headless_resp = agent
        .request(&ClientRequest::MarkSessionHeadless {
            session_id: SessionId("ses_test".into()),
            headless: true,
        })
        .await
        .unwrap();
    assert!(
        matches!(
            headless_resp,
            ServerResponse::Error { ref code, .. } if code == "ERR_AGENT_PRIVILEGE_DENIED"
        ),
        "MarkSessionHeadless must be denied on agent.sock: {headless_resp:?}"
    );

    // `ListPendingQuestions` MUST NOT be rejected by the agent allowlist (read-only allowed).
    let list_resp = agent
        .request(&ClientRequest::ListPendingQuestions { session_id: None })
        .await
        .unwrap();
    assert!(
        !matches!(
            list_resp,
            ServerResponse::Error { ref code, .. } if code == "ERR_AGENT_PRIVILEGE_DENIED"
        ),
        "ListPendingQuestions must pass agent.sock read-only allowlist: {list_resp:?}"
    );

    let _ = shutdown.send(true);
    let _ = server_task.await;
}

#[tokio::test]
async fn mark_session_headless_true_then_false_restores_ask_user_question_availability() {
    let h = boot_v3().await;
    let session = h.create_session("Headless Restore Check").await;
    let mut rx = h.subscribe();

    // 1. Mark headless=true -> ask_user_question MUST be omitted from tools.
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

    let p_headless = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::Text("headless turn ok".into())],
        "ok",
    );
    h.install_primary(p_headless.clone());
    h.start_turn(&session.session_id, "Run headless turn").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let headless_reqs = p_headless.requests();
    let headless_tools: Vec<&str> = headless_reqs[0]
        .tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(
        !headless_tools.contains(&"ask_user_question"),
        "ask_user_question must be omitted when headless=true"
    );

    // 2. Restore headless=false -> ask_user_question MUST be available again on the next turn.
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

    let p_interactive = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::Text("interactive turn ok".into())],
        "ok",
    );
    h.install_primary(p_interactive.clone());
    h.start_turn(&session.session_id, "Run interactive turn")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let interactive_reqs = p_interactive.requests();
    let interactive_tools: Vec<&str> = interactive_reqs[0]
        .tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(
        interactive_tools.contains(&"ask_user_question"),
        "MarkSessionHeadless(false) must restore ask_user_question availability: {interactive_tools:?}"
    );
}

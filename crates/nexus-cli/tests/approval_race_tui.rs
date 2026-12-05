//! Dual-surface (`nexus-cli` + `Nexus.app`) concurrent L1 approval auto-dismissal,
//! accidental-press guard, multi-approval queue integrity, and No-False-Success (`Deny`) tests.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nexus_cli::transport::{
    LoopbackUdsServer, NexusClient, SpawnOptions, UdsClientConfig, UdsTransportClient,
};
use nexus_cli::tui::{
    TranscriptEntry, TuiAction, TuiState, dispatch_tui_action, handle_key_event, render_tui,
};
use nexus_protocol::{
    AttachCursor, ClientKind, ClientRequest, LoopbackDaemon, SemanticEvent, SemanticEventPayload,
    ServerResponse,
};
use nexus_types::{ApprovalDecision, CommandId, ProjectId, SessionStatus};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::sync::Arc;
use std::time::Duration;

fn render_to_string(state: &TuiState, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| render_tui(f, state)).unwrap();
    nexus_cli::tui::text_width::buffer_to_text(terminal.backend().buffer())
}

#[tokio::test]
async fn desktop_resolution_auto_closes_cli_l1_modal_and_shows_approved_on_nexus_app() {
    let dir = tempfile::Builder::new()
        .prefix("nx-apr-")
        .tempdir_in("/tmp")
        .unwrap();
    let sock_path = dir.path().join("ui.sock");
    let daemon = Arc::new(LoopbackDaemon::new());
    let server = LoopbackUdsServer::bind(&sock_path, daemon.clone()).unwrap();

    let uds_client = UdsTransportClient::connect(UdsClientConfig {
        socket_path: sock_path,
        client_kind: ClientKind::CliTui,
        client_label: "nexus-cli".into(),
        spawn: SpawnOptions {
            auto_spawn: false,
            ..SpawnOptions::default()
        },
        ..UdsClientConfig::default()
    })
    .await
    .unwrap();
    let client = NexusClient::Uds(uds_client);
    let mut rx = client.subscribe();

    let mut state = TuiState::new();
    state.connection = client.connection_status();

    let created = client
        .request(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId("prj_dual".into()),
            title: "双端审批竞态核验".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    state.apply_server_response(created);
    let sid = state.active_session_id.clone().unwrap();

    let attached = client
        .request(ClientRequest::AttachSession {
            session_id: sid.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap();
    state.apply_server_response(attached);

    let approval = server
        .inject_approval(
            &sid,
            "挂载外部 SQLite MCP",
            "允许只读查询工作区数据库并更新 Seatbelt 白名单",
        )
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while state.active_approval().is_none() && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(item)) = tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
            state.apply_stream_item(item);
        }
    }
    assert!(state.active_approval().is_some());
    assert_eq!(state.unread_approval_count(&sid), 1);

    // UIOS Accidental-Press Guard: pressing `Enter` while typing MUST NOT blind-approve the modal!
    let enter_action = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(enter_action, TuiAction::None));
    assert!(state.active_approval().is_some());

    let modal_screen = render_to_string(&state, 112, 30);
    assert!(modal_screen.contains("L1 敏感变更审批"));
    assert!(modal_screen.contains("挂载外部 SQLite MCP"));
    assert!(modal_screen.contains("[!1]"));

    // User clicks Approve on macOS Desktop (`Nexus.app`)
    let desk_resp = server
        .resolve_from_desktop(
            &sid,
            &approval.approval_id,
            approval.expected_state_rev,
            ApprovalDecision::ApproveOnce,
        )
        .await
        .unwrap();
    assert!(matches!(desk_resp, ServerResponse::CommandApplied { .. }));

    let deadline2 = tokio::time::Instant::now() + Duration::from_secs(1);
    while state.active_approval().is_some() && tokio::time::Instant::now() < deadline2 {
        if let Ok(Ok(item)) = tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
            state.apply_stream_item(item);
        }
    }

    assert!(state.active_approval().is_none());
    assert_eq!(state.unread_approval_count(&sid), 0);

    // Verify `✓ Approved on Nexus.app` remains visible even on narrower 68-col terminal!
    for w in [112u16, 68u16] {
        let resolved_screen = render_to_string(&state, w, 26);
        assert!(
            resolved_screen.contains("✓ Approved on Nexus.app"),
            "Expected `✓ Approved on Nexus.app` at width {w}:\n{resolved_screen}"
        );
        assert!(!resolved_screen.contains("⚠ L1 敏感变更审批"));
    }

    client.shutdown().await;
}

#[tokio::test]
async fn stale_cli_keypress_after_desktop_deny_reconciles_to_denied_without_false_success() {
    let daemon = Arc::new(LoopbackDaemon::new());
    let client = NexusClient::from_loopback(daemon.clone(), ClientKind::CliTui)
        .await
        .unwrap();
    let mut rx = client.subscribe();
    let mut state = TuiState::new();

    let created = client
        .request(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId("prj_race".into()),
            title: "Deny Race Test".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    state.apply_server_response(created);
    let sid = state.active_session_id.clone().unwrap();

    let apr = daemon
        .inject_pending_approval(&sid, "Custom Proxy", "修改代理网关")
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
    while state.active_approval().is_none() && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(item)) = tokio::time::timeout(Duration::from_millis(20), rx.recv()).await {
            state.apply_stream_item(item);
        }
    }
    assert!(state.active_approval().is_some());

    // Desktop DENIES first on daemon!
    let _ = daemon
        .handle(
            "Nexus.app",
            ClientRequest::ResolveApproval {
                command_id: CommandId::new(),
                session_id: sid.clone(),
                approval_id: apr.approval_id.clone(),
                expected_state_rev: apr.expected_state_rev,
                decision: ApprovalDecision::Deny,
            },
        )
        .await
        .unwrap();

    // CLI user races with 'y' BEFORE processing broadcast stream
    let action = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    dispatch_tui_action(&client, &mut state, action)
        .await
        .unwrap();

    // Zero-frame No-False-Success check: BEFORE broadcast lands, provisional toast MUST NOT claim `✓ Approved`!
    let provisional = state.toast.as_ref().expect("provisional toast");
    assert!(!provisional.is_positive);
    assert!(!provisional.message.contains("✓ Approved"));

    // Now pump broadcast stream so authoritative `ApprovalResolved(Deny)` lands
    tokio::time::sleep(Duration::from_millis(15)).await;
    while let Ok(item) = rx.try_recv() {
        state.apply_stream_item(item);
    }

    assert!(state.active_approval().is_none());
    let toast = state.toast.as_ref().expect("toast present");
    assert!(!toast.is_positive);
    assert_eq!(toast.message, "✗ Denied on Nexus.app");

    // Ensure strictly ONE resolution notice in transcript (zero duplicate notices)
    let notices: Vec<_> = state
        .active_view()
        .unwrap()
        .messages
        .iter()
        .filter(|m| matches!(m, TranscriptEntry::ApprovalResolutionNotice { .. }))
        .collect();
    assert_eq!(notices.len(), 1);
}

#[test]
fn queued_second_approval_never_clobbers_open_modal_and_surfaces_in_order() {
    let mut state = TuiState::new();
    let sid = nexus_types::SessionId("ses_queue".into());
    state.upsert_session_summary(nexus_types::SessionSummary {
        session_id: sid.clone(),
        project_id: ProjectId("prj_q".into()),
        title: "Queue Integrity".into(),
        worktree_path: None,
        branch: Some("main".into()),
        status: SessionStatus::Running,
        state_rev: 1,
        last_ledger_seq: 1,
        last_stream_seq: 0,
        updated_at_ms: 0,
    });

    let a1 = nexus_types::ApprovalRequest {
        approval_id: nexus_types::ApprovalId("apr_01".into()),
        session_id: sid.clone(),
        expected_state_rev: 2,
        risk_level: nexus_types::ConfigRiskLevel::L1Sensitive,
        title: "First Gate".into(),
        summary: "第一个审批请求".into(),
        diff_preview: None,
        created_at_ms: 0,
        expires_at_ms: None,
    };
    let a2 = nexus_types::ApprovalRequest {
        approval_id: nexus_types::ApprovalId("apr_02".into()),
        session_id: sid.clone(),
        expected_state_rev: 3,
        risk_level: nexus_types::ConfigRiskLevel::L1Sensitive,
        title: "Second Gate".into(),
        summary: "第二个审批请求".into(),
        diff_preview: None,
        created_at_ms: 0,
        expires_at_ms: None,
    };

    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 2,
        state_rev: 2,
        payload: SemanticEventPayload::ApprovalPending { request: a1.clone() },
    });
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 3,
        state_rev: 3,
        payload: SemanticEventPayload::ApprovalPending { request: a2.clone() },
    });

    // Active modal MUST remain `a1` (no TOCTOU overwrite!) while badge shows 2
    assert_eq!(state.active_approval().unwrap().approval_id, a1.approval_id);
    assert_eq!(state.unread_approval_count(&sid), 2);

    // Resolving `a1` advances modal to `a2` and keeps session in InterruptedAwaitingApproval
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 4,
        state_rev: 4,
        payload: SemanticEventPayload::ApprovalResolved {
            approval_id: a1.approval_id,
            decision: ApprovalDecision::ApproveOnce,
            resolved_by: "Nexus.app".into(),
        },
    });
    assert_eq!(state.active_approval().unwrap().approval_id, a2.approval_id);
    assert_eq!(
        state.active_summary().unwrap().status,
        SessionStatus::InterruptedAwaitingApproval
    );
}

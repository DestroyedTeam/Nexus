//! TUI regression suite combining `ratatui::backend::TestBackend` CJK/resize/keypress
//! snapshot checks AND real macOS `portable-pty` + `vt100::Parser` pseudo-terminal E2E execution.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nexus_cli::transport::{
    ClientStreamItem, ConnectionStatus, LoopbackUdsServer, PtyStreamEvent, SubAgentCapsule,
    TelemetrySnapshot, TokenDeltaEvent, TokenLane,
};
use nexus_cli::tui::{PaneFocus, TuiState, handle_key_event, render_tui};
use nexus_protocol::{LoopbackDaemon, SemanticEvent, SemanticEventPayload};
use nexus_types::{
    ApprovalDecision, BenchmarkMetrics, CommandId, GraphNodeStatus, ModelRole, ProjectId,
    SessionId, SessionStatus, SessionSummary, SubAgentRunId,
};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn render_frame_text(state: &TuiState, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| render_tui(f, state)).unwrap();
    nexus_cli::tui::text_width::buffer_to_text(terminal.backend().buffer())
}

#[test]
fn test_backend_cjk_wide_chars_collapsible_reasoning_diff_pty_and_extreme_resize() {
    let mut state = TuiState::new();
    let sid = SessionId("ses_01JTESTCJK0001".into());
    state.connection = ConnectionStatus::Connected {
        mode: "uds".into(),
        daemon_boot_id: "boot_01".into(),
        daemon_version: "0.1.0-alpha.0".into(),
        catchup_events: 2,
    };

    state.upsert_session_summary(SessionSummary {
        session_id: sid.clone(),
        project_id: ProjectId("prj_nexus".into()),
        title: "中文宽字符与状态图压测 🚀".into(),
        worktree_path: Some("/tmp/worktree".into()),
        branch: Some("feat/nexus-cli".into()),
        status: SessionStatus::Running,
        state_rev: 5,
        last_ledger_seq: 7,
        last_stream_seq: 12,
        updated_at_ms: 0,
    });

    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 1,
        state_rev: 2,
        payload: SemanticEventPayload::UserPromptCommitted {
            prompt: "请检查宽字符（中文/全角标点/Emoji）在窄窗口下的折行与截断边界！".into(),
        },
    });

    state.apply_stream_item(ClientStreamItem::TokenDelta(TokenDeltaEvent {
        session_id: Some(sid.clone()),
        stream_seq: 1,
        lane: TokenLane::Reasoning,
        delta: "第一步：验证 UnicodeWidthStr 宽度计算不会切碎双列汉字。".into(),
    }));
    state.apply_stream_item(ClientStreamItem::TokenDelta(TokenDeltaEvent {
        session_id: Some(sid.clone()),
        stream_seq: 2,
        lane: TokenLane::Assistant,
        delta: "所有双宽 CJK 字符均按字素簇安全折行，零越界！".into(),
    }));
    state.apply_stream_item(ClientStreamItem::PtyOutput(PtyStreamEvent {
        session_id: Some(sid.clone()),
        channel_id: 1,
        stream_seq: 3,
        data: "\x1b[1;32mPASS\x1b[0m cargo test -p nexus-cli\r\n中文PTY输出正常\r\n"
            .as_bytes()
            .to_vec(),
    }));
    state.apply_stream_item(ClientStreamItem::Telemetry(TelemetrySnapshot {
        session_id: Some(sid.clone()),
        graph_mode: "DynamicSubgraph".into(),
        current_node: "ParallelFanOut".into(),
        node_status: GraphNodeStatus::Running,
        subagents: vec![SubAgentCapsule {
            run_id: SubAgentRunId("sub_01".into()),
            role: ModelRole::SubagentReview,
            label: "CJK边界审查".into(),
            progress_pct: 85,
            used_tokens: 1600,
            budget_tokens: 4000,
            finished: false,
        }],
        metrics: BenchmarkMetrics {
            input_tokens: 10_000,
            output_tokens: 1_250,
            cache_read_tokens: 8_500,
            checkpoint_restore_us: 310,
            idempotency_hit_count: 2,
            policy_intercept_l1_count: 1,
            policy_intercept_l2_count: 0,
            ipc_catchup_ms: 1,
        },
    }));

    // 1. Desktop-wide 120x34 snapshot verification
    let wide = render_frame_text(&state, 120, 34);
    assert!(wide.contains("NEXUS"));
    assert!(wide.contains("feat/nexus-cli"));
    assert!(wide.contains("▾ Reasoning"));
    assert!(wide.contains("所有双宽 CJK 字符均按字素簇安全折行"));
    assert!(wide.contains("PASS cargo test -p nexus-cli"));
    assert!(wide.contains("DynamicSubgraph [ParallelFanOut]"));
    assert!(wide.contains("Cache Hit: 85.0%"));

    // 2. Toggle collapsible reasoning block ('r' outside Input focus)
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(state.focus, PaneFocus::Sidebar);
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    let collapsed = render_frame_text(&state, 120, 34);
    assert!(collapsed.contains("▸ Reasoning (已折叠"));
    assert!(!collapsed.contains("第一步：验证 UnicodeWidthStr"));

    // 3. Verify UIOS non-color focus marker (`◆`), `?` Keymap Help overlay, and `NO_COLOR` profile
    assert!(collapsed.contains("◆ 1·会话 Sessions"));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    let help_screen = render_frame_text(&state, 120, 34);
    assert!(help_screen.contains("Nexus 键盘导航与快捷键"));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    // Sidebar `/` filter + prev/next navigation must never panic on narrowed list
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('中'), KeyModifiers::NONE));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    state.selected_sidebar_idx = 99;
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));

    // Verify `NO_COLOR` accessible palette emits strictly `Color::Reset` across ALL cells!
    {
        state.seed_demo_diff_and_branch(
            &sid,
            "feat/nexus-cli",
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-pub fn old() {}\n+pub fn new() {} // ok\n",
        );
        let backend = TestBackend::new(100, 28);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                nexus_cli::tui::render_tui_with_palette(
                    f,
                    &state,
                    nexus_cli::tui::TuiPalette::for_mode(true),
                )
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        for y in 0..28 {
            for x in 0..100 {
                let cell = &buf[(x, y)];
                assert_eq!(
                    cell.fg,
                    ratatui::style::Color::Reset,
                    "leaked fg color at ({x},{y}) in NO_COLOR mode: {:?}",
                    cell
                );
                assert_eq!(
                    cell.bg,
                    ratatui::style::Color::Reset,
                    "leaked bg color at ({x},{y}) in NO_COLOR mode: {:?}",
                    cell
                );
            }
        }
    }

    // Verify narrow viewport (< 62 cols) swaps active pane so focus (`◆`) NEVER vanishes!
    for (focus, expected_marker) in [
        (PaneFocus::Sidebar, "◆ 1·会话"),
        (PaneFocus::DiffPane, "◆ 3·"),
        (PaneFocus::PtyPane, "◆ 4·终端"),
    ] {
        state.focus = focus;
        let narrow = render_frame_text(&state, 50, 18);
        assert!(
            narrow.contains(expected_marker),
            "expected visible focus `{expected_marker}` at 50x18:\n{narrow}"
        );
    }

    // 4. Resize stress matrix across medium, narrow, and tiny viewports (must NEVER panic)
    for (w, h) in [(94u16, 28u16), (76, 22), (50, 16), (32, 10), (14, 6), (8, 3)] {
        state.resize_pty_grid(h.saturating_div(3).max(2), w.saturating_div(2).max(8));
        let rendered = render_frame_text(&state, w, h);
        assert!(!rendered.is_empty());
    }
}

#[tokio::test]
async fn real_portable_pty_and_vt100_virtual_screen_drives_compiled_nexus_tui_binary() {
    let nexus_bin = env!("CARGO_BIN_EXE_nexus");
    let dir = tempfile::Builder::new()
        .prefix("nx-pty-")
        .tempdir_in("/tmp")
        .unwrap();
    let sock_path = dir.path().join("ui.sock");

    let daemon = Arc::new(LoopbackDaemon::new());
    let created = daemon
        .handle(
            "seed",
            nexus_protocol::ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId("prj_pty".into()),
                title: "真实伪终端E2E会话".into(),
            },
        )
        .await
        .unwrap();
    let sid = match created {
        nexus_protocol::ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("unexpected: {other:?}"),
    };
    let server = LoopbackUdsServer::bind(&sock_path, daemon.clone()).unwrap();

    // Open real macOS pseudo-terminal via `portable-pty`!
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 32,
            cols: 116,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("openpty");

    let mut cmd = CommandBuilder::new(nexus_bin);
    cmd.arg("--socket");
    cmd.arg(sock_path.as_os_str());
    cmd.arg("--no-auto-spawn");
    cmd.env("TERM", "xterm-256color");

    let mut child = pair.slave.spawn_command(cmd).expect("spawn nexus in PTY");
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader().expect("clone PTY reader");
    let mut writer = pair.master.take_writer().expect("take PTY writer");

    let (chunk_tx, chunk_rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            if chunk_tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut parser = vt100::Parser::new(32, 116, 0);

    // 1. Wait for initial TUI frame rendered on vt100 virtual screen
    let start = Instant::now();
    let mut initial_ready = false;
    while start.elapsed() < Duration::from_secs(4) {
        while let Ok(bytes) = chunk_rx.try_recv() {
            parser.process(&bytes);
        }
        let screen_txt = parser.screen().contents();
        if screen_txt.contains("NEXUS") && screen_txt.contains("真实伪终端E2E会话") {
            initial_ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        initial_ready,
        "TUI did not render initial screen in PTY:\n{}",
        parser.screen().contents()
    );

    // 2. Inject L1 approval over UDS and verify modal appears in real PTY screen
    let apr = server
        .inject_approval(
            &sid,
            "修改代理网关",
            "切换自定义网关需人类确认",
        )
        .await
        .unwrap();

    let t_modal = Instant::now();
    let mut modal_seen = false;
    while t_modal.elapsed() < Duration::from_secs(3) {
        while let Ok(bytes) = chunk_rx.try_recv() {
            parser.process(&bytes);
        }
        let txt = parser.screen().contents();
        if txt.contains("L1 敏感变更审批") && txt.contains("修改代理网关") {
            modal_seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        modal_seen,
        "L1 modal did not appear in PTY screen:\n{}",
        parser.screen().contents()
    );

    // 3. Resolve from `Nexus.app` -> modal auto-closes & `✓ Approved on Nexus.app` renders in PTY!
    let _ = server
        .resolve_from_desktop(
            &sid,
            &apr.approval_id,
            apr.expected_state_rev,
            ApprovalDecision::ApproveOnce,
        )
        .await
        .unwrap();

    let t_resolved = Instant::now();
    let mut banner_seen = false;
    while t_resolved.elapsed() < Duration::from_secs(3) {
        while let Ok(bytes) = chunk_rx.try_recv() {
            parser.process(&bytes);
        }
        let txt = parser.screen().contents();
        if txt.contains("✓ Approved on Nexus.app") && !txt.contains("⚠ L1 敏感变更审批") {
            banner_seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        banner_seen,
        "Expected `✓ Approved on Nexus.app` & auto-closed modal in PTY:\n{}",
        parser.screen().contents()
    );

    // 4. Live PTY window resize (`SIGWINCH`) + clean Ctrl+C exit
    pair.master
        .resize(PtySize {
            rows: 24,
            cols: 84,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("PTY resize");
    parser.screen_mut().set_size(24, 84);
    tokio::time::sleep(Duration::from_millis(60)).await;

    writer.write_all(b"\x03").expect("send Ctrl+C");
    writer.flush().expect("flush Ctrl+C");

    let exit_status = tokio::task::spawn_blocking(move || child.wait())
        .await
        .unwrap()
        .expect("wait PTY child");
    assert!(exit_status.success(), "PTY child exited cleanly: {exit_status:?}");
}

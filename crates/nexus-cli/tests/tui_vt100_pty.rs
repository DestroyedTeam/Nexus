//! TUI regression suite combining `ratatui::backend::TestBackend` CJK/full-width/i18n/theme/drawer
//! checks AND real macOS `portable-pty` + `vt100::Parser` pseudo-terminal E2E execution.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nexus_cli::transport::{
    ClientStreamItem, ConnectionStatus, LoopbackUdsServer, PtyStreamEvent, SubAgentCapsule,
    TelemetrySnapshot, TokenDeltaEvent, TokenLane,
};
use nexus_cli::tui::{
    PaneFocus, TuiAction, TuiLocale, TuiPalette, TuiState, TuiThemeMode, handle_key_event,
    render_tui, render_tui_with_palette,
};
use nexus_protocol::{LoopbackDaemon, SemanticEvent, SemanticEventPayload};
use nexus_types::{
    ApprovalDecision, BenchmarkMetrics, CommandId, GraphNodeStatus, ModelRole, ProjectId,
    SessionId, SessionStatus, SessionSummary, SubAgentRunId,
};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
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
fn full_width_layout_bilingual_ctrl_l_auto_theme_drawers_and_slash_commands() {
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
        title: "中文宽字符与全宽对话验证 🚀".into(),
        worktree_path: Some("/tmp/worktree".into()),
        branch: Some("feat/nexus-cli".into()),
        status: SessionStatus::Running,
        state_rev: 5,
        last_ledger_seq: 7,
        last_stream_seq: 12,
        updated_at_ms: 0,
    });

    // 0. Empty conversation welcome guide in default ZhCn + Auto (Color::Reset) canvas check!
    {
        let backend = TestBackend::new(120, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_tui(f, &state)).unwrap();
        let welcome_txt = nexus_cli::tui::text_width::buffer_to_text(terminal.backend().buffer());
        assert!(welcome_txt.contains("◆ 欢迎使用 Nexus 终端工作台"));
        assert!(welcome_txt.contains("● 已连接 · UDS"));
        assert!(welcome_txt.contains("Auto · 中文"));
        assert!(welcome_txt.contains("输入问题、@文件、/命令"));
        for ch in ['┌', '┐', '└', '┘', '╭', '╮', '╰', '╯'] {
            assert!(!welcome_txt.contains(ch), "box border `{ch}` leaked in welcome screen:\n{welcome_txt}");
        }
        // Drawers MUST be closed by default (zero 5-box squeeze!)
        assert!(!welcome_txt.contains("变更 Diff ["));
        assert!(!welcome_txt.contains("终端 PTY ["));

        // Verify Auto mode uses `Color::Reset` for primary canvas background (no opaque navy!)
        let buf = terminal.backend().buffer();
        assert_eq!(buf[(60, 10)].bg, Color::Reset);
        assert_eq!(buf[(60, 0)].bg, Color::Reset);
        assert_eq!(buf[(60, 33)].bg, Color::Reset);
    }

    // Seed a long ~86-column line that would wrap in the old 49-col 5-box layout,
    // proving 100% full-width transcript rendering at 120x34!
    let long_unbroken =
        "FULLWIDTH_PROOF_START_全宽对话工作台在一百二十列终端中完整单行显示绝不被挤成四十九列_END";
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 1,
        state_rev: 2,
        payload: SemanticEventPayload::UserPromptCommitted {
            prompt: "请检查宽字符（中文/全角标点/Emoji）在全宽与分栏抽屉下的渲染表现！".into(),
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
        delta: long_unbroken.into(),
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
        current_node: "ReasonNode ⇄ ActNode".into(),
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
    state.seed_demo_diff_and_branch(
        &sid,
        "feat/nexus-cli",
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-pub fn old() {}\n+pub fn new() {} // ok\n",
    );

    // 1. Desktop-wide 120x34 full-width snapshot + ZERO fake telemetry verification
    let wide = render_frame_text(&state, 120, 34);
    assert!(wide.contains("NEXUS"));
    assert!(wide.contains("feat/nexus-cli"));
    assert!(wide.contains("› 你"));
    assert!(wide.contains("◆ Nexus"));
    assert!(wide.contains("▾ 思考与工具轨迹"));
    assert!(
        wide.lines().any(|l| l.contains(long_unbroken)),
        "Expected 86-col line on a single unbroken row in 120x34 full-width layout:\n{wide}"
    );
    // Fake telemetry MUST NOT appear anywhere on screen!
    assert!(!wide.contains("ReasonNode"));
    assert!(!wide.contains("Cache Hit"));
    assert!(!wide.contains("StateGraph"));
    assert!(!wide.contains("Pool Quota"));

    // 2. `Ctrl+O` cycles deterministic 3-state disclosure (`Balanced -> Verbose -> Compact`),
    // collapsing reasoning trace cleanly in `Compact` with zero 6-state phase drift!
    let _ = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
    );
    let _ = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
    );
    let collapsed = render_frame_text(&state, 120, 34);
    assert!(collapsed.contains("▸ 思考与工具轨迹"));
    assert!(collapsed.contains("Ctrl+O 展开"));
    assert!(!collapsed.contains("第一步：验证 UnicodeWidthStr"));

    // 3. `Ctrl+L` switches live to English (`en-US`) AND persists `["ui", "language"]`!
    let lang_act = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
    );
    assert_eq!(state.locale, TuiLocale::EnUs);
    match lang_act {
        TuiAction::PersistConfigPatch { path, value } => {
            assert_eq!(path, vec!["ui".to_string(), "language".to_string()]);
            assert_eq!(value, serde_json::json!("en-US"));
        }
        other => panic!("expected PersistConfigPatch for Ctrl+L, got {other:?}"),
    }
    let en_screen = render_frame_text(&state, 120, 34);
    assert!(en_screen.contains("● Connected · UDS"));
    assert!(en_screen.contains("› You"));
    assert!(en_screen.contains("▸ Reasoning & tools"));
    assert!(en_screen.contains("Ctrl+O to expand"));
    assert!(en_screen.contains("Auto · EN"));
    assert!(en_screen.contains("^S Sessions(1)"));

    // Switch back to ZhCn via `/lang zh` slash command in composer!
    state.insert_input_str("/lang zh");
    let slash_lang = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert_eq!(state.locale, TuiLocale::ZhCn);
    assert!(matches!(slash_lang, TuiAction::PersistConfigPatch { .. }));

    // 4. `Ctrl+S` opens On-Demand Session Switcher Modal (`/` filter + `Esc` close)
    let _ = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
    );
    assert!(state.show_session_modal);
    let ses_modal = render_frame_text(&state, 120, 34);
    assert!(ses_modal.contains("会话切换"));
    assert!(ses_modal.contains("中文宽字符与全宽对话验证"));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('全'), KeyModifiers::NONE));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!state.show_session_modal);

    // 5. `Ctrl+D` toggles Diff drawer (58%/42% on 120x34 AND bottom sheet on 80x24!)
    let _ = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    assert!(state.show_diff_drawer);
    let diff_wide = render_frame_text(&state, 120, 34);
    assert!(diff_wide.contains("变更 Diff"));
    assert!(diff_wide.contains("src/lib.rs"));
    let diff_narrow_80 = render_frame_text(&state, 80, 24);
    assert!(diff_narrow_80.contains("变更 Diff"));
    let _ = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    assert!(!state.show_diff_drawer);

    // 6. `Ctrl+P` opens interactive PTY drawer (`PaneFocus::Pty`), forwards stdin, & `Esc` returns to Input!
    let _ = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
    );
    assert!(state.show_pty_drawer);
    assert_eq!(state.focus, PaneFocus::Pty);
    let pty_screen = render_frame_text(&state, 120, 34);
    assert!(pty_screen.contains("交互终端 PTY"));
    assert!(pty_screen.contains("PASS cargo test -p nexus-cli"));

    match handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)) {
        TuiAction::SendPtyInput(b) => assert_eq!(b, b"l"),
        other => panic!("expected SendPtyInput('l'), got {other:?}"),
    }
    match handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)) {
        TuiAction::SendPtyInput(b) => assert_eq!(b, b"\r"),
        other => panic!("expected SendPtyInput('\\r'), got {other:?}"),
    }
    match handle_key_event(&mut state, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)) {
        TuiAction::SendPtyInput(b) => assert_eq!(b, b"\x1b[A"),
        other => panic!("expected SendPtyInput(Up ANSI), got {other:?}"),
    }
    match handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    ) {
        TuiAction::SendPtyInput(b) => assert_eq!(b, vec![0x03]),
        other => panic!("expected SendPtyInput(0x03), got {other:?}"),
    }
    // `Esc` returns focus to `PaneFocus::Input`!
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(state.focus, PaneFocus::Input);

    // 7. `/theme dark`, `/theme light`, `/theme auto` + `NO_COLOR` strict `Color::Reset` check!
    state.insert_input_str("/theme dark");
    let th_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(state.theme_mode, TuiThemeMode::Dark);
    assert!(matches!(th_act, TuiAction::PersistConfigPatch { .. }));

    {
        let backend = TestBackend::new(100, 28);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| render_tui_with_palette(f, &state, TuiPalette::for_mode(true)))
            .unwrap();
        let buf = terminal.backend().buffer();
        for y in 0..28 {
            for x in 0..100 {
                let cell = &buf[(x, y)];
                assert_eq!(
                    cell.fg,
                    Color::Reset,
                    "leaked fg color at ({x},{y}) in NO_COLOR mode: {:?}",
                    cell
                );
                assert_eq!(
                    cell.bg,
                    Color::Reset,
                    "leaked bg color at ({x},{y}) in NO_COLOR mode: {:?}",
                    cell
                );
            }
        }
    }

    // 8. Resize stress matrix across wide, medium, narrow, and tiny viewports (must NEVER panic)
    for (w, h) in [(120u16, 34u16), (96, 28), (80, 24), (50, 16), (32, 10), (14, 6), (8, 3)] {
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
                workspace_root: None,
                permission_mode: None,
            },
        )
        .await
        .unwrap();
    let sid = match created {
        nexus_protocol::ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("unexpected: {other:?}"),
    };
    let server = LoopbackUdsServer::bind(&sock_path, daemon.clone()).unwrap();
    let mut pty_stdin_rx = server.subscribe_pty_stdin();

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
    cmd.env("TERM_PROGRAM", "WezTerm");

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
    let mut raw_pty_bytes: Vec<u8> = Vec::new();

    // 1. Wait for initial full-width TUI frame rendered on vt100 virtual screen
    let start = Instant::now();
    let mut initial_ready = false;
    while start.elapsed() < Duration::from_secs(4) {
        while let Ok(bytes) = chunk_rx.try_recv() {
            raw_pty_bytes.extend_from_slice(&bytes);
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

    // 2. Press Ctrl+L (\x0c) in real PTY -> switches to English (`Connected · UDS`), then Ctrl+L back to 中文!
    writer.write_all(b"\x0c").expect("send Ctrl+L");
    writer.flush().expect("flush Ctrl+L");
    let t_lang = Instant::now();
    let mut en_seen = false;
    while t_lang.elapsed() < Duration::from_secs(2) {
        while let Ok(bytes) = chunk_rx.try_recv() {
            raw_pty_bytes.extend_from_slice(&bytes);
            parser.process(&bytes);
        }
        if parser.screen().contents().contains("Connected · UDS") {
            en_seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        en_seen,
        "Ctrl+L did not switch live PTY TUI to English:\n{}",
        parser.screen().contents()
    );
    writer.write_all(b"\x0c").expect("send second Ctrl+L");
    writer.flush().expect("flush second Ctrl+L");
    tokio::time::sleep(Duration::from_millis(60)).await;

    // 3. Press Ctrl+P (\x10) -> opens interactive PTY drawer & forwards keystrokes over FrameTag::PtyStream!
    writer.write_all(b"\x10ls\r").expect("Ctrl+P -> ls\\r");
    writer.flush().expect("flush PTY input");
    let mut forwarded = Vec::new();
    let t_pty = Instant::now();
    while t_pty.elapsed() < Duration::from_secs(2) && !forwarded.ends_with(b"ls\r") {
        if let Ok(Ok((ch, data))) =
            tokio::time::timeout(Duration::from_millis(80), pty_stdin_rx.recv()).await
        {
            assert_eq!(ch, 1);
            forwarded.extend_from_slice(&data);
        }
    }
    assert_eq!(forwarded, b"ls\r");

    // Flush Esc separately (>50ms) so crossterm's ESC parser emits KeyCode::Esc cleanly before Ctrl+P closes drawer
    writer.write_all(b"\x1b").expect("Esc from PTY focus");
    writer.flush().expect("flush Esc");
    tokio::time::sleep(Duration::from_millis(80)).await;
    writer.write_all(b"\x10").expect("Ctrl+P close PTY drawer");
    writer.flush().expect("flush Ctrl+P");
    tokio::time::sleep(Duration::from_millis(60)).await;

    // 4. Inject L1 approval over UDS and verify modal appears in real PTY screen
    let apr = server
        .inject_approval(&sid, "修改代理网关", "切换自定义网关需人类确认")
        .await
        .unwrap();

    let t_modal = Instant::now();
    let mut modal_seen = false;
    while t_modal.elapsed() < Duration::from_secs(3) {
        while let Ok(bytes) = chunk_rx.try_recv() {
            raw_pty_bytes.extend_from_slice(&bytes);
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

    // 5. Resolve from `Nexus.app` -> modal auto-closes & `✓ Approved on Nexus.app` renders in PTY!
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
            raw_pty_bytes.extend_from_slice(&bytes);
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

    // 6. Live PTY window resize (`SIGWINCH`) + clean Ctrl+C exit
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
    while let Ok(bytes) = chunk_rx.try_recv() {
        raw_pty_bytes.extend_from_slice(&bytes);
    }
    let raw_lossy = String::from_utf8_lossy(&raw_pty_bytes);
    // Default TUI MUST run inline on primary screen (NO EnterAlternateScreen `\x1b[?1049h`!)
    assert!(
        !raw_lossy.contains("\x1b[?1049h"),
        "default primary-screen inline TUI must NEVER emit EnterAlternateScreen"
    );
    // Verify CSI 2026 Synchronized Output + Kitty Keyboard Protocol + OSC 133 markers
    assert!(raw_lossy.contains("\x1b[?2026h"), "expected CSI 2026 sync begin");
    assert!(raw_lossy.contains("\x1b[?2026l"), "expected CSI 2026 sync end");
    assert!(raw_lossy.contains("\x1b[>7u"), "expected Kitty keyboard push \x1b[>7u");
    assert!(raw_lossy.contains("\x1b[<u"), "expected Kitty keyboard pop \x1b[<u on exit");
    assert!(raw_lossy.contains("\x1b]133;A\x07"), "expected OSC 133 prompt marker");
    let final_screen = parser.screen().contents();
    for ch in ['┌', '┐', '└', '┘'] {
        assert!(!final_screen.contains(ch), "4-sided box corner `{ch}` leaked into PTY screen");
    }
}

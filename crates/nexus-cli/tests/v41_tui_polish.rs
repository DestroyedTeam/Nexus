use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nexus_cli::tui::{TuiState, handle_key_event, render_tui};
use nexus_types::{
    ApprovalId, ApprovalRequest, ConfigRiskLevel, ContextWindowBreakdown,
    OutputDisclosureLevel, SessionId, ToolCallStatus, ToolCallTrace,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn draw_text(state: &TuiState) -> String {
    draw_text_at(state, 120, 32)
}

fn draw_text_at(state: &TuiState, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| render_tui(frame, state)).unwrap();
    nexus_cli::tui::text_width::buffer_to_text(terminal.backend().buffer())
}

fn state_with_multiline_tool() -> TuiState {
    let mut state = TuiState::new();
    let sid = SessionId("tui-polish".into());
    state.active_session_id = Some(sid);
    let view = state.active_view_mut().unwrap();
    view.messages
        .push(nexus_cli::tui::TranscriptEntry::UserPrompt(
            "show tool output".into(),
        ));
    view.messages
        .push(nexus_cli::tui::TranscriptEntry::ToolCall(ToolCallTrace {
            call_id: "call-polish".into(),
            tool_name: "fs_read".into(),
            summary: "src/example.rs".into(),
            arguments_preview: Some(r#"{"path":"src/example.rs"}"#.into()),
            output_preview: Some("one\ntwo\nthree\nfour\nfive".into()),
            status: ToolCallStatus::Succeeded,
            duration_ms: Some(12),
            superstep: None,
        }));
    state
}

#[test]
fn ctrl_o_toast_and_footer_name_the_active_disclosure_level() {
    let mut state = TuiState::new();
    state.output_disclosure = OutputDisclosureLevel::Compact;
    let action = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
    );
    assert!(matches!(action, nexus_cli::tui::TuiAction::None));
    assert_eq!(state.output_disclosure, OutputDisclosureLevel::Balanced);
    assert_eq!(state.toast.as_ref().unwrap().message, "输出披露：标准");
    assert!(draw_text(&state).contains("Ctrl+O 披露：标准"));
}

#[test]
fn compact_balanced_and_verbose_tool_views_have_distinct_visible_detail() {
    let mut state = state_with_multiline_tool();

    state.output_disclosure = OutputDisclosureLevel::Compact;
    let compact = draw_text(&state);
    assert!(compact.contains("[工具] 读取文件"));
    assert!(compact.contains("按 Ctrl+O 展开"));
    assert!(!compact.contains("args:"));
    assert!(!compact.contains("one"));

    state.output_disclosure = OutputDisclosureLevel::Balanced;
    let balanced = draw_text(&state);
    assert!(balanced.contains("args:"));
    assert!(balanced.contains("one"));
    assert!(balanced.contains("three"));
    assert!(balanced.contains("+2 lines"));
    assert!(!balanced.contains("five"));

    state.output_disclosure = OutputDisclosureLevel::Verbose;
    let verbose = draw_text(&state);
    assert!(verbose.contains("args:"));
    assert!(verbose.contains("five"));
    assert!(!verbose.contains("+2 lines"));
}

#[test]
fn approval_overlay_leaves_the_composer_visible() {
    let mut state = TuiState::new();
    let sid = SessionId("approval-overlay".into());
    state.input = "composer remains usable".into();
    state.active_approval = Some(ApprovalRequest {
        approval_id: ApprovalId("approval-overlay-id".into()),
        session_id: sid,
        expected_state_rev: 1,
        risk_level: ConfigRiskLevel::L1Sensitive,
        title: "Review request".into(),
        summary: "Approve the requested operation".into(),
        diff_preview: None,
        created_at_ms: 0,
        expires_at_ms: None,
    });

    let screen = draw_text(&state);
    assert!(screen.contains("Review request"));
    assert!(screen.contains("composer remains usable"));
}

#[test]
fn diff_split_keeps_context_rows_and_composer_width_bound_to_left_pane() {
    let mut state = TuiState::new();
    let sid = SessionId("diff-split-width".into());
    state.active_session_id = Some(sid);
    state.show_diff_drawer = true;
    let view = state.active_view_mut().unwrap();
    view.messages
        .push(nexus_cli::tui::TranscriptEntry::UserPrompt("inspect context".into()));
    view.messages
        .push(nexus_cli::tui::TranscriptEntry::ContextBudgetCard(
            ContextWindowBreakdown {
                model_id: "fixture".into(),
                max_context_tokens: 100_000,
                total_used_tokens: 50_000,
                utilization_pct: 50.0,
                ..ContextWindowBreakdown::default()
            },
        ));

    let screen = draw_text_at(&state, 150, 36);
    assert!(screen.contains("7. 预留输出安全区"));
    assert!(screen.contains(&"─".repeat(87)));
}

//! Interactive Ratatui TUI lifecycle, Crossterm raw-mode RAII guard, and keystroke dispatcher.

pub mod diff_highlight;
pub mod render;
pub mod state;
pub mod text_width;
pub mod theme;

use crossterm::cursor::Show as ShowCursor;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use nexus_protocol::{AttachCursor, ClientRequest};
use nexus_types::{ApprovalDecision, CommandId, ProjectId, SessionId};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use std::io::{self, Stdout};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::transport::{NexusClient, TransportError, seed_loopback_showcase};
pub use render::{compute_pty_inner_size, render_tui, render_tui_with_palette};
pub use state::{PaneFocus, ToastBanner, ToastTone, TranscriptEntry, TuiState};
pub use theme::TuiPalette;

static PANIC_HOOK_INIT: Once = Once::new();
static TERMINAL_RAW_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone)]
pub enum TuiAction {
    None,
    Quit,
    SubmitPrompt(String),
    CreateSession(String),
    AttachSession(SessionId),
    ResolveApproval {
        session_id: SessionId,
        approval_id: nexus_types::ApprovalId,
        expected_state_rev: u64,
        decision: ApprovalDecision,
    },
    SimulateLoopbackL1,
    SimulateDesktopApprove,
}

/// Pure key-event handler returning `TuiAction` so both `TestBackend` unit tests and live
/// Crossterm sessions share 100% identical interaction semantics.
pub fn handle_key_event(state: &mut TuiState, key: KeyEvent) -> TuiAction {
    if key.kind == KeyEventKind::Release {
        return TuiAction::None;
    }

    // Strict CONTROL chord handling: NEVER fall through to insert control chars into text!
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('c') | KeyCode::Char('q') => {
                state.should_quit = true;
                return TuiAction::Quit;
            }
            KeyCode::Char('n') if state.active_approval.is_none() => {
                return TuiAction::CreateSession("New Interactive Session".to_string());
            }
            KeyCode::Char('a') => {
                if state.focus == PaneFocus::Input && !state.input.is_empty() {
                    state.move_cursor_home();
                    return TuiAction::None;
                }
                return TuiAction::SimulateLoopbackL1;
            }
            KeyCode::Char('e') if state.focus == PaneFocus::Input => {
                state.move_cursor_end();
                return TuiAction::None;
            }
            KeyCode::Char('u') if state.focus == PaneFocus::Input => {
                state.clear_input_to_start();
                return TuiAction::None;
            }
            KeyCode::Char('w') if state.focus == PaneFocus::Input => {
                state.delete_prev_word_input();
                return TuiAction::None;
            }
            KeyCode::Char('d') => {
                if state.active_approval.is_some() {
                    return TuiAction::SimulateDesktopApprove;
                }
                if state.focus == PaneFocus::Input && !state.input.is_empty() {
                    state.delete_forward_input();
                    return TuiAction::None;
                }
                return TuiAction::SimulateDesktopApprove;
            }
            _ => return TuiAction::None,
        }
    }

    // Strict ALT chord handling: Alt+1..5 jump directly to panes; never leak Alt+char into inputs!
    if key.modifiers.contains(KeyModifiers::ALT) {
        if state.active_approval.is_none() {
            match key.code {
                KeyCode::Char('1') => state.focus = PaneFocus::Sidebar,
                KeyCode::Char('2') => state.focus = PaneFocus::Transcript,
                KeyCode::Char('3') => state.focus = PaneFocus::DiffPane,
                KeyCode::Char('4') => state.focus = PaneFocus::PtyPane,
                KeyCode::Char('5') => state.focus = PaneFocus::Input,
                _ => {}
            }
        }
        return TuiAction::None;
    }

    // Modal priority: require explicit `y` / `a` / `n` / `Esc` (`Enter` unbound to prevent blind approve!).
    if let Some(req) = state.active_approval.clone() {
        if state.modal_guard_ticks > 0 {
            return TuiAction::None;
        }
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                return TuiAction::ResolveApproval {
                    session_id: req.session_id,
                    approval_id: req.approval_id,
                    expected_state_rev: req.expected_state_rev,
                    decision: ApprovalDecision::ApproveOnce,
                };
            }
            KeyCode::Char('a') | KeyCode::Char('A') => {
                return TuiAction::ResolveApproval {
                    session_id: req.session_id,
                    approval_id: req.approval_id,
                    expected_state_rev: req.expected_state_rev,
                    decision: ApprovalDecision::ApproveForSession,
                };
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                return TuiAction::ResolveApproval {
                    session_id: req.session_id,
                    approval_id: req.approval_id,
                    expected_state_rev: req.expected_state_rev,
                    decision: ApprovalDecision::Deny,
                };
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let max_s = state.max_modal_diff_scroll.get();
                state.modal_diff_scroll = state.modal_diff_scroll.min(max_s).saturating_add(1).min(max_s);
                return TuiAction::None;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let max_s = state.max_modal_diff_scroll.get();
                state.modal_diff_scroll = state.modal_diff_scroll.min(max_s).saturating_sub(1);
                return TuiAction::None;
            }
            KeyCode::Char('g') => {
                state.modal_diff_scroll = 0;
                return TuiAction::None;
            }
            KeyCode::Char('G') => {
                state.modal_diff_scroll = state.max_modal_diff_scroll.get();
                return TuiAction::None;
            }
            _ => return TuiAction::None,
        }
    }

    if state.show_help {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')) {
            state.show_help = false;
        }
        return TuiAction::None;
    }

    if state.filtering_sidebar {
        match key.code {
            KeyCode::Enter => {
                state.filtering_sidebar = false;
                return TuiAction::None;
            }
            KeyCode::Esc => {
                state.sidebar_filter.clear();
                state.filtering_sidebar = false;
                return TuiAction::None;
            }
            KeyCode::Backspace => {
                state.backspace_sidebar_filter();
                return TuiAction::None;
            }
            KeyCode::Char(c) => {
                state.sidebar_filter.push(c);
                return TuiAction::None;
            }
            _ => return TuiAction::None,
        }
    }

    match key.code {
        KeyCode::Tab => {
            state.focus = state.focus.next();
            return TuiAction::None;
        }
        KeyCode::BackTab => {
            state.focus = state.focus.prev();
            return TuiAction::None;
        }
        _ => {}
    }

    if state.focus == PaneFocus::Input {
        match key.code {
            KeyCode::Enter => {
                if let Some(prompt) = state.take_submitted_input() {
                    return TuiAction::SubmitPrompt(prompt);
                }
            }
            KeyCode::Backspace => state.backspace_input(),
            KeyCode::Delete => state.delete_forward_input(),
            KeyCode::Left => state.move_cursor_left(),
            KeyCode::Right => state.move_cursor_right(),
            KeyCode::Home => state.move_cursor_home(),
            KeyCode::End => state.move_cursor_end(),
            KeyCode::Esc => state.focus = PaneFocus::Transcript,
            KeyCode::Char(c) => state.insert_input_str(&c.to_string()),
            _ => {}
        }
        return TuiAction::None;
    }

    // Non-input pane navigation & discoverable global shortcuts
    match key.code {
        KeyCode::Char('q') => {
            state.should_quit = true;
            TuiAction::Quit
        }
        KeyCode::Char('?') => {
            state.show_help = !state.show_help;
            TuiAction::None
        }
        KeyCode::Esc if state.focus == PaneFocus::Sidebar && !state.sidebar_filter.is_empty() => {
            state.sidebar_filter.clear();
            TuiAction::None
        }
        KeyCode::Char('1') => {
            state.focus = PaneFocus::Sidebar;
            TuiAction::None
        }
        KeyCode::Char('2') => {
            state.focus = PaneFocus::Transcript;
            TuiAction::None
        }
        KeyCode::Char('3') => {
            state.focus = PaneFocus::DiffPane;
            TuiAction::None
        }
        KeyCode::Char('4') => {
            state.focus = PaneFocus::PtyPane;
            TuiAction::None
        }
        KeyCode::Char('5') | KeyCode::Char('i') => {
            state.focus = PaneFocus::Input;
            TuiAction::None
        }
        KeyCode::Char('r') => {
            state.toggle_reasoning_collapsed();
            TuiAction::None
        }
        // Consistent `g` (Top) and `G` (Bottom) across Transcript & DiffPane!
        KeyCode::Char('g') => {
            let cur_focus = state.focus;
            if let Some(v) = state.active_view_mut() {
                match cur_focus {
                    PaneFocus::DiffPane => v.diff_scroll = 0,
                    _ => v.transcript_scroll = v.max_transcript_scroll.get(),
                }
            }
            TuiAction::None
        }
        KeyCode::Char('G') => {
            let cur_focus = state.focus;
            if let Some(v) = state.active_view_mut() {
                match cur_focus {
                    PaneFocus::DiffPane => v.diff_scroll = v.max_diff_scroll.get(),
                    _ => v.transcript_scroll = 0,
                }
            }
            TuiAction::None
        }
        // Scope single-key `n` (Create Session) to Sidebar (with post-modal guard) so an auto-closed
        // modal never turns a trailing `'n'` Deny press into an accidental session switch!
        KeyCode::Char('n') if state.focus == PaneFocus::Sidebar && state.post_modal_guard_ticks == 0 => {
            TuiAction::CreateSession("New Interactive Session".to_string())
        }
        KeyCode::Char('/') if state.focus == PaneFocus::Sidebar => {
            state.filtering_sidebar = true;
            TuiAction::None
        }
        KeyCode::Down | KeyCode::Char('j') => match state.focus {
            PaneFocus::Sidebar => {
                state.select_next_session();
                state
                    .active_session_id
                    .clone()
                    .map(TuiAction::AttachSession)
                    .unwrap_or(TuiAction::None)
            }
            PaneFocus::DiffPane => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_diff_scroll.get();
                    v.diff_scroll = v.diff_scroll.min(max_s).saturating_add(1).min(max_s);
                }
                TuiAction::None
            }
            PaneFocus::Transcript => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_transcript_scroll.get();
                    v.transcript_scroll = v.transcript_scroll.min(max_s).saturating_sub(1);
                }
                TuiAction::None
            }
            _ => TuiAction::None,
        },
        KeyCode::Up | KeyCode::Char('k') => match state.focus {
            PaneFocus::Sidebar => {
                state.select_prev_session();
                state
                    .active_session_id
                    .clone()
                    .map(TuiAction::AttachSession)
                    .unwrap_or(TuiAction::None)
            }
            PaneFocus::DiffPane => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_diff_scroll.get();
                    v.diff_scroll = v.diff_scroll.min(max_s).saturating_sub(1);
                }
                TuiAction::None
            }
            PaneFocus::Transcript => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_transcript_scroll.get();
                    v.transcript_scroll = v.transcript_scroll.min(max_s).saturating_add(1).min(max_s);
                }
                TuiAction::None
            }
            _ => TuiAction::None,
        },
        _ => TuiAction::None,
    }
}

pub async fn dispatch_tui_action(
    client: &NexusClient,
    state: &mut TuiState,
    action: TuiAction,
) -> Result<(), TransportError> {
    match action {
        TuiAction::None | TuiAction::Quit => {}
        TuiAction::CreateSession(title) => {
            let resp = client
                .request(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: ProjectId("prj_nexus_workspace".into()),
                    title,
                })
                .await?;
            state.apply_server_response(resp);
            if let Some(sid) = state.active_session_id.clone() {
                let att = client
                    .request(ClientRequest::AttachSession {
                        session_id: sid,
                        cursor: AttachCursor::default(),
                    })
                    .await?;
                state.apply_server_response(att);
            }
        }
        TuiAction::AttachSession(sid) => {
            let cursor = state
                .sessions
                .iter()
                .find(|s| s.session_id == sid)
                .map(|s| AttachCursor {
                    last_ledger_seq: s.last_ledger_seq,
                    last_stream_seq: s.last_stream_seq,
                })
                .unwrap_or_default();
            let resp = client
                .request(ClientRequest::AttachSession {
                    session_id: sid,
                    cursor,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::SubmitPrompt(prompt) => {
            let sid = if let Some(existing) = state.active_session_id.clone() {
                existing
            } else {
                let clean_title = text_width::truncate_to_cols(
                    &text_width::sanitize_single_line(&prompt),
                    36,
                    "…",
                );
                let resp = client
                    .request(ClientRequest::CreateSession {
                        command_id: CommandId::new(),
                        project_id: ProjectId("prj_nexus_workspace".into()),
                        title: clean_title,
                    })
                    .await?;
                state.apply_server_response(resp);
                let created_sid = state
                    .active_session_id
                    .clone()
                    .expect("session created above");
                let att = client
                    .request(ClientRequest::AttachSession {
                        session_id: created_sid.clone(),
                        cursor: AttachCursor::default(),
                    })
                    .await?;
                state.apply_server_response(att);
                created_sid
            };
            let expected_rev = state
                .sessions
                .iter()
                .find(|s| s.session_id == sid)
                .map(|s| s.state_rev)
                .unwrap_or(1);
            let resp = client
                .request(ClientRequest::SubmitPrompt {
                    command_id: CommandId::new(),
                    session_id: sid,
                    expected_state_rev: expected_rev,
                    prompt,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::ResolveApproval {
            session_id,
            approval_id,
            expected_state_rev,
            decision,
        } => {
            state.record_dispatched_approval(session_id.clone(), approval_id.clone());
            let resp = client
                .request(ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id,
                    approval_id,
                    expected_state_rev,
                    decision,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::SimulateLoopbackL1 => {
            if let (Some(lb), Some(sid)) = (client.as_loopback(), state.active_session_id.clone()) {
                let _ = lb
                    .daemon()
                    .inject_pending_approval(
                        &sid,
                        "挂载外部 SQLite MCP 服务",
                        "授予工作区只读 SQL 查询权限并扩展 Seatbelt 文件白名单（L1 敏感变更）",
                    )
                    .await;
            }
        }
        TuiAction::SimulateDesktopApprove => {
            if let (Some(lb), Some(apr)) = (client.as_loopback(), state.active_approval.clone()) {
                let _ = lb
                    .daemon()
                    .handle(
                        "Nexus.app",
                        ClientRequest::ResolveApproval {
                            command_id: CommandId::new(),
                            session_id: apr.session_id,
                            approval_id: apr.approval_id,
                            expected_state_rev: apr.expected_state_rev,
                            decision: ApprovalDecision::ApproveOnce,
                        },
                    )
                    .await;
            }
        }
    }
    Ok(())
}

fn restore_terminal_surface() {
    if TERMINAL_RAW_ACTIVE.swap(false, Ordering::AcqRel) {
        let mut stdout = io::stdout();
        let _ = execute!(stdout, ShowCursor, LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

fn install_panic_hook_once() {
    PANIC_HOOK_INIT.call_once(|| {
        let orig_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal_surface();
            orig_hook(info);
        }));
    });
}

struct TerminalSessionGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalSessionGuard {
    fn enter() -> io::Result<Self> {
        install_panic_hook_once();
        enable_raw_mode()?;
        TERMINAL_RAW_ACTIVE.store(true, Ordering::Release);
        let mut stdout = io::stdout();
        if let Err(e) = execute!(stdout, EnterAlternateScreen) {
            restore_terminal_surface();
            return Err(e);
        }
        let backend = CrosstermBackend::new(stdout);
        match Terminal::new(backend) {
            Ok(terminal) => Ok(Self { terminal }),
            Err(e) => {
                restore_terminal_surface();
                Err(e)
            }
        }
    }
}

impl Drop for TerminalSessionGuard {
    fn drop(&mut self) {
        let _ = self.terminal.show_cursor();
        restore_terminal_surface();
    }
}

pub async fn run_interactive_tui(
    client: &NexusClient,
    initial_session: Option<SessionId>,
) -> Result<(), TransportError> {
    let mut state = TuiState::new();
    state.connection = client.connection_status();
    let mut stream_rx = client.subscribe();

    if client.is_loopback() && initial_session.is_none() {
        if let Some(lb) = client.as_loopback() {
            let seeded_sid = seed_loopback_showcase(lb).await?;
            let list = client.request(ClientRequest::ListSessions).await?;
            state.apply_server_response(list);
            let att = client
                .request(ClientRequest::AttachSession {
                    session_id: seeded_sid.clone(),
                    cursor: AttachCursor::default(),
                })
                .await?;
            state.apply_server_response(att);
            state.seed_demo_diff_and_branch(
                &seeded_sid,
                "feat/nexus-cli",
                concat!(
                    "--- a/crates/nexus-cli/src/transport/uds.rs\n",
                    "+++ b/crates/nexus-cli/src/transport/uds.rs\n",
                    "@@ -18,4 +18,6 @@\n",
                    " pub struct AttachCursor {\n",
                    "-    pub last_ledger_seq: u64,\n",
                    "+    pub last_ledger_seq: u64, // WAL durable seq\n",
                    "+    pub last_stream_seq: u64, // RingBuffer hot seq\n",
                    " }\n",
                ),
            );
        }
    } else {
        let list = client.request(ClientRequest::ListSessions).await?;
        state.apply_server_response(list);
        let target =
            initial_session.or_else(|| state.sessions.first().map(|s| s.session_id.clone()));
        if let Some(sid) = target {
            let att = client
                .request(ClientRequest::AttachSession {
                    session_id: sid,
                    cursor: AttachCursor::default(),
                })
                .await?;
            state.apply_server_response(att);
        }
    }

    while let Ok(item) = stream_rx.try_recv() {
        state.apply_stream_item(item);
    }

    let mut guard = TerminalSessionGuard::enter()?;

    if let Ok(sz) = guard.terminal.size() {
        let (pty_r, pty_c) = compute_pty_inner_size(Rect::new(0, 0, sz.width, sz.height));
        state.resize_pty_grid(pty_r, pty_c);
    }

    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(50));

    loop {
        guard.terminal.draw(|f| render_tui(f, &state))?;
        if state.should_quit {
            break;
        }

        tokio::select! {
            maybe_ev = events.next() => {
                match maybe_ev {
                    Some(Ok(Event::Key(key))) => {
                        let action = handle_key_event(&mut state, key);
                        if matches!(action, TuiAction::Quit) {
                            break;
                        }
                        dispatch_tui_action(client, &mut state, action).await?;
                        // Drain any immediately ready broadcast items before redraw!
                        while let Ok(item) = stream_rx.try_recv() {
                            state.apply_stream_item(item);
                        }
                    }
                    Some(Ok(Event::Resize(w, h))) => {
                        let (pty_r, pty_c) = compute_pty_inner_size(Rect::new(0, 0, w, h));
                        state.resize_pty_grid(pty_r, pty_c);
                    }
                    Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            stream_item = stream_rx.recv() => {
                if let Ok(item) = stream_item {
                    state.apply_stream_item(item);
                }
            }
            _ = tick.tick() => {
                state.tick();
            }
        }
    }

    Ok(())
}

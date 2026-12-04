//! Interactive Ratatui TUI lifecycle, Crossterm raw-mode RAII guard, slash-command router,
//! and bilingual/3-theme keystroke dispatcher.

pub mod diff_highlight;
pub mod i18n;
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
use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::{ApprovalDecision, CommandId, ConfigPatchOp, ProjectId, SessionId};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use std::io::{self, Stdout};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::transport::{NexusClient, TransportError, seed_loopback_showcase};
pub use i18n::TuiLocale;
pub use render::{
    compute_pty_inner_size, compute_pty_inner_size_with_drawers, render_tui,
    render_tui_with_palette,
};
pub use state::{
    DrawerSlot, PaneFocus, SemanticMilestone, ToastBanner, ToastTone, TranscriptEntry, TuiState,
};
pub use theme::{TuiPalette, TuiThemeMode};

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
    PersistConfigPatch {
        path: Vec<String>,
        value: serde_json::Value,
    },
    SendPtyInput(Vec<u8>),
    SimulateLoopbackL1,
    SimulateDesktopApprove,
}

/// Evaluates local slash commands (`/help`, `/clear`, `/sessions`, `/diff`, `/pty`,
/// `/lang [zh|en]`, `/theme [auto|dark|light]`) with instant localized feedback.
/// Returns `None` for normal prompts (or non-local commands like `/read`) so they submit via `SubmitPrompt`.
fn try_handle_local_slash_command(state: &mut TuiState, trimmed: &str) -> Option<TuiAction> {
    if !trimmed.starts_with('/') {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let cmd = parts.next()?.to_ascii_lowercase();
    let arg = parts.next();

    match cmd.as_str() {
        "/help" | "/?" => {
            state.show_help = true;
            state.show_session_modal = false;
            Some(TuiAction::None)
        }
        "/clear" => {
            state.clear_active_transcript();
            state.set_toast(state.locale.toast_cleared(), ToastTone::Neutral);
            Some(TuiAction::None)
        }
        "/sessions" | "/session" => {
            state.show_help = false;
            state.show_session_modal = true;
            state.filtering_sidebar = false;
            state.sync_session_modal_cursor();
            Some(TuiAction::None)
        }
        "/diff" => {
            let open = state.toggle_diff_drawer();
            state.set_toast(state.locale.toast_diff_toggled(open), ToastTone::Neutral);
            Some(TuiAction::None)
        }
        "/pty" | "/term" | "/terminal" => {
            let open = state.toggle_pty_drawer();
            state.set_toast(state.locale.toast_pty_toggled(open), ToastTone::Neutral);
            Some(TuiAction::None)
        }
        "/lang" | "/language" => {
            let next_locale = match arg {
                None => Some(state.locale.toggle()),
                Some(raw) => TuiLocale::from_config_str(raw),
            };
            let Some(loc) = next_locale else {
                state.set_toast(state.locale.toast_lang_usage(), ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            state.locale = loc;
            state.set_toast(state.locale.toast_locale_switched(), ToastTone::Positive);
            Some(TuiAction::PersistConfigPatch {
                path: vec!["ui".into(), "language".into()],
                value: serde_json::json!(state.locale.as_config_str()),
            })
        }
        "/theme" => {
            let next_theme = match arg {
                None => Some(state.theme_mode.cycle_next()),
                Some(raw) => TuiThemeMode::from_config_str(raw),
            };
            let Some(tm) = next_theme else {
                state.set_toast(state.locale.toast_theme_usage(), ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            state.theme_mode = tm;
            let msg = state.locale.toast_theme_switched(tm.status_tag());
            state.set_toast(msg, ToastTone::Positive);
            Some(TuiAction::PersistConfigPatch {
                path: vec!["ui".into(), "theme".into()],
                value: serde_json::json!(tm.as_config_str()),
            })
        }
        _ => None,
    }
}

/// Pure key-event handler returning `TuiAction` so both `TestBackend` unit tests and live
/// Crossterm sessions share 100% identical interaction semantics.
pub fn handle_key_event(state: &mut TuiState, key: KeyEvent) -> TuiAction {
    if key.kind == KeyEventKind::Release {
        return TuiAction::None;
    }

    let in_live_pty = state.show_pty_drawer
        && state.focus == PaneFocus::Pty
        && state.active_approval.is_none()
        && !state.show_session_modal
        && !state.show_help;

    // Strict CONTROL chord handling: NEVER fall through to insert control chars into text!
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('c') if in_live_pty => {
                return TuiAction::SendPtyInput(vec![0x03]);
            }
            KeyCode::Char('c') | KeyCode::Char('q') => {
                state.should_quit = true;
                return TuiAction::Quit;
            }
            KeyCode::Char('l') => {
                state.locale = state.locale.toggle();
                state.set_toast(state.locale.toast_locale_switched(), ToastTone::Positive);
                return TuiAction::PersistConfigPatch {
                    path: vec!["ui".into(), "language".into()],
                    value: serde_json::json!(state.locale.as_config_str()),
                };
            }
            KeyCode::Char('s') if state.active_approval.is_none() => {
                state.show_help = false;
                state.toggle_session_modal();
                return TuiAction::None;
            }
            KeyCode::Char('d') => {
                if state.active_approval.is_some() {
                    return TuiAction::SimulateDesktopApprove;
                }
                state.show_session_modal = false;
                let open = state.toggle_diff_drawer();
                state.set_toast(state.locale.toast_diff_toggled(open), ToastTone::Neutral);
                return TuiAction::None;
            }
            KeyCode::Char('p') if state.active_approval.is_none() => {
                state.show_session_modal = false;
                state.show_help = false;
                let open = state.toggle_pty_drawer();
                state.set_toast(state.locale.toast_pty_toggled(open), ToastTone::Neutral);
                return TuiAction::None;
            }
            KeyCode::Char('o') if state.active_approval.is_none() => {
                state.toggle_reasoning_collapsed();
                return TuiAction::None;
            }
            KeyCode::Char('n') if state.active_approval.is_none() => {
                state.show_session_modal = false;
                return TuiAction::CreateSession(
                    state.locale.new_session_default_title().to_string(),
                );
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
            _ => return TuiAction::None,
        }
    }

    // Strict ALT chord handling: Alt+Enter composer newline & Alt+T 3-mode theme cycle!
    if key.modifiers.contains(KeyModifiers::ALT) {
        if state.active_approval.is_none() {
            match key.code {
                KeyCode::Enter
                    if state.focus == PaneFocus::Input
                        && !state.show_session_modal
                        && !state.show_help =>
                {
                    state.insert_input_str("\n");
                }
                KeyCode::Char('t') | KeyCode::Char('T') => {
                    let tm = state.theme_mode.cycle_next();
                    state.theme_mode = tm;
                    let msg = state.locale.toast_theme_switched(tm.status_tag());
                    state.set_toast(msg, ToastTone::Positive);
                    return TuiAction::PersistConfigPatch {
                        path: vec!["ui".into(), "theme".into()],
                        value: serde_json::json!(tm.as_config_str()),
                    };
                }
                _ => {}
            }
        }
        return TuiAction::None;
    }

    // Modal Priority 1: L1 Approval Modal (`y` / `a` / `n` / `Esc`; `Enter` unbound against blind approve!)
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
                state.modal_diff_scroll = state
                    .modal_diff_scroll
                    .min(max_s)
                    .saturating_add(1)
                    .min(max_s);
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

    // Modal Priority 2: Keymap & Slash Commands Help Modal
    if state.show_help {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')) {
            state.show_help = false;
        }
        return TuiAction::None;
    }

    // Modal Priority 3: On-Demand Session Switcher Modal (`Ctrl+S` / `/sessions`)
    if state.show_session_modal {
        if state.filtering_sidebar {
            match key.code {
                KeyCode::Enter => {
                    state.filtering_sidebar = false;
                }
                KeyCode::Esc => {
                    state.sidebar_filter.clear();
                    state.filtering_sidebar = false;
                    state.sync_session_modal_cursor();
                }
                KeyCode::Backspace => {
                    state.backspace_sidebar_filter();
                    state.sync_session_modal_cursor();
                }
                KeyCode::Char(c) => {
                    state.sidebar_filter.push(c);
                    state.sync_session_modal_cursor();
                }
                _ => {}
            }
            return TuiAction::None;
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                state.show_session_modal = false;
            }
            KeyCode::Char('/') => {
                state.filtering_sidebar = true;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                state.modal_next_session();
            }
            KeyCode::Up | KeyCode::Char('k') => {
                state.modal_prev_session();
            }
            KeyCode::Enter => {
                if let Some(sid) = state.confirm_session_modal_selection() {
                    return TuiAction::AttachSession(sid);
                }
            }
            KeyCode::Char('n') if state.post_modal_guard_ticks == 0 => {
                state.show_session_modal = false;
                state.focus = PaneFocus::Input;
                return TuiAction::CreateSession(
                    state.locale.new_session_default_title().to_string(),
                );
            }
            _ => {}
        }
        return TuiAction::None;
    }

    // Interactive PTY drawer input forwarding (`Esc` returns focus to `PaneFocus::Input`!)
    if in_live_pty {
        return match key.code {
            KeyCode::Esc => {
                state.focus = PaneFocus::Input;
                TuiAction::None
            }
            KeyCode::Enter => TuiAction::SendPtyInput(b"\r".to_vec()),
            KeyCode::Backspace => TuiAction::SendPtyInput(vec![0x7f]),
            KeyCode::Tab => TuiAction::SendPtyInput(b"\t".to_vec()),
            KeyCode::Up => TuiAction::SendPtyInput(b"\x1b[A".to_vec()),
            KeyCode::Down => TuiAction::SendPtyInput(b"\x1b[B".to_vec()),
            KeyCode::Right => TuiAction::SendPtyInput(b"\x1b[C".to_vec()),
            KeyCode::Left => TuiAction::SendPtyInput(b"\x1b[D".to_vec()),
            KeyCode::Home => TuiAction::SendPtyInput(b"\x1b[H".to_vec()),
            KeyCode::End => TuiAction::SendPtyInput(b"\x1b[F".to_vec()),
            KeyCode::Delete => TuiAction::SendPtyInput(b"\x1b[3~".to_vec()),
            KeyCode::Char(c) => TuiAction::SendPtyInput(c.to_string().into_bytes()),
            _ => TuiAction::None,
        };
    }

    match key.code {
        KeyCode::Tab => {
            state.cycle_focus_next();
            return TuiAction::None;
        }
        KeyCode::BackTab => {
            state.cycle_focus_prev();
            return TuiAction::None;
        }
        _ => {}
    }

    if state.focus == PaneFocus::Input {
        match key.code {
            KeyCode::Enter => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    state.insert_input_str("\n");
                } else if let Some(prompt) = state.take_submitted_input() {
                    if let Some(local_act) = try_handle_local_slash_command(state, &prompt) {
                        return local_act;
                    }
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

    // Browse mode (`PaneFocus::Transcript` / `PaneFocus::Diff`)
    match key.code {
        KeyCode::Char('q') => {
            state.should_quit = true;
            TuiAction::Quit
        }
        KeyCode::Char('?') => {
            state.show_help = !state.show_help;
            TuiAction::None
        }
        KeyCode::Char('i') | KeyCode::Esc => {
            state.focus = PaneFocus::Input;
            TuiAction::None
        }
        KeyCode::Char('r') => {
            state.toggle_reasoning_collapsed();
            TuiAction::None
        }
        KeyCode::Char('g') => {
            let cur_focus = state.focus;
            if let Some(v) = state.active_view_mut() {
                match cur_focus {
                    PaneFocus::Diff => v.diff_scroll = 0,
                    _ => v.transcript_scroll = v.max_transcript_scroll.get(),
                }
            }
            TuiAction::None
        }
        KeyCode::Char('G') => {
            let cur_focus = state.focus;
            if let Some(v) = state.active_view_mut() {
                match cur_focus {
                    PaneFocus::Diff => v.diff_scroll = v.max_diff_scroll.get(),
                    _ => v.transcript_scroll = 0,
                }
            }
            TuiAction::None
        }
        KeyCode::Down | KeyCode::Char('j') => match state.focus {
            PaneFocus::Diff => {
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
            PaneFocus::Diff => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_diff_scroll.get();
                    v.diff_scroll = v.diff_scroll.min(max_s).saturating_sub(1);
                }
                TuiAction::None
            }
            PaneFocus::Transcript => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_transcript_scroll.get();
                    v.transcript_scroll =
                        v.transcript_scroll.min(max_s).saturating_add(1).min(max_s);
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
        TuiAction::PersistConfigPatch { path, value } => {
            let ops = vec![ConfigPatchOp::Set {
                path: path.clone(),
                value,
            }];
            let resp = client
                .request(ClientRequest::ProposeConfigPatch {
                    command_id: CommandId::new(),
                    expected_revision: state.config_revision.max(1),
                    ops: ops.clone(),
                })
                .await?;
            match resp {
                ServerResponse::CommandApplied { new_state_rev, .. } => {
                    state.config_revision = new_state_rev.max(1);
                }
                ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {
                    // Loopback mode has no encrypted vault file; keep local toggle + positive toast intact.
                }
                ServerResponse::Error { code, .. }
                    if code.to_ascii_uppercase().contains("CONFLICT")
                        || code.to_ascii_uppercase().contains("REVISION") =>
                {
                    // Refresh `current_revision` once via GetConfig and retry CAS patch cleanly
                    if let Ok(ServerResponse::ConfigValue {
                        current_revision, ..
                    }) = client
                        .request(ClientRequest::GetConfig {
                            key: path.join("."),
                        })
                        .await
                    {
                        state.config_revision = current_revision.max(1);
                        if let Ok(ServerResponse::CommandApplied { new_state_rev, .. }) = client
                            .request(ClientRequest::ProposeConfigPatch {
                                command_id: CommandId::new(),
                                expected_revision: state.config_revision,
                                ops,
                            })
                            .await
                        {
                            state.config_revision = new_state_rev.max(1);
                        }
                    }
                }
                ServerResponse::Error { code, message } => {
                    state.apply_server_response(ServerResponse::Error { code, message });
                }
                _ => {}
            }
        }
        TuiAction::SendPtyInput(bytes) => {
            client.send_pty_stdin(1, bytes).await?;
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

/// Synchronizes `ui.language`, `ui.theme`, `routing.role.session_primary`, and RWI substrate
/// status from `nexusd` on TUI startup without failing if running against `--loopback`.
pub async fn sync_initial_preferences(client: &NexusClient, state: &mut TuiState) {
    for key in [
        "ui.language",
        "ui.theme",
        "routing.session_primary",
        "routing.role.session_primary",
    ] {
        if let Ok(resp @ ServerResponse::ConfigValue { .. }) = client
            .request(ClientRequest::GetConfig {
                key: key.to_string(),
            })
            .await
        {
            state.apply_server_response(resp);
        }
    }
    if let Ok(resp @ ServerResponse::ComputerUseStatusReport { .. }) =
        client.request(ClientRequest::ComputerUseStatus).await
    {
        state.apply_server_response(resp);
    }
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

    // Query `ui.language`, `ui.theme`, primary model slot, and RWI status on boot!
    sync_initial_preferences(client, &mut state).await;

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
        let (pty_r, pty_c) = compute_pty_inner_size_with_drawers(
            Rect::new(0, 0, sz.width, sz.height),
            state.show_diff_drawer && state.show_pty_drawer,
        );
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
                        let prev_drawers = (state.show_diff_drawer, state.show_pty_drawer);
                        let action = handle_key_event(&mut state, key);
                        if matches!(action, TuiAction::Quit) {
                            break;
                        }
                        if (state.show_diff_drawer, state.show_pty_drawer) != prev_drawers
                            && let Ok(sz) = guard.terminal.size()
                        {
                            let (pty_r, pty_c) = compute_pty_inner_size_with_drawers(
                                Rect::new(0, 0, sz.width, sz.height),
                                state.show_diff_drawer && state.show_pty_drawer,
                            );
                            state.resize_pty_grid(pty_r, pty_c);
                        }
                        dispatch_tui_action(client, &mut state, action).await?;
                        while let Ok(item) = stream_rx.try_recv() {
                            state.apply_stream_item(item);
                        }
                    }
                    Some(Ok(Event::Resize(w, h))) => {
                        let (pty_r, pty_c) = compute_pty_inner_size_with_drawers(
                            Rect::new(0, 0, w, h),
                            state.show_diff_drawer && state.show_pty_drawer,
                        );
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

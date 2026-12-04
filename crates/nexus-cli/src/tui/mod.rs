//! Interactive `pi`/`omp`-grade Primary-Screen Inline TUI lifecycle (`Viewport::Inline` +
//! `terminal.insert_before(...)` + CSI 2026 Synchronized Output + OSC 133 semantic markers +
//! Kitty Keyboard Protocol `\x1b[>7u` + Bracketed Paste), slash-command router, and keystroke dispatcher.

pub mod autocomplete;
pub mod diff_highlight;
pub mod i18n;
pub mod markdown;
pub mod render;
pub mod state;
pub mod syntax;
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
use nexus_types::{
    ApprovalDecision, CommandId, ConfigPatchOp, DiffBatchId, PermissionMode, ProjectId, QuestionId,
    SessionId, UserQuestionAnswer,
};
use ratatui::backend::{Backend, ClearType, CrosstermBackend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Rect, Size};
use ratatui::widgets::Widget;
use ratatui::{Terminal, TerminalOptions, Viewport};
use std::io::{self, Stdout, Write};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::transport::{NexusClient, TransportError, seed_loopback_showcase};
pub use autocomplete::{AutocompleteItem, AutocompleteKind, AutocompletePopup};
pub use i18n::TuiLocale;
pub use render::{
    compute_pty_inner_size, compute_pty_inner_size_with_drawers, render_transcript_entry_lines,
    render_tui, render_tui_with_palette,
};
pub use state::{
    ActiveQuestionCard, DrawerSlot, GraphStepItem, PaneFocus, SemanticMilestone, SubAgentCardData,
    ToastBanner, ToastTone, TranscriptEntry, TuiState, next_permission_mode,
    parse_permission_mode_str, permission_mode_to_config_str,
};
pub use theme::{TuiPalette, TuiThemeMode};

/// CSI 2026 Synchronized Output begin/end sequences (eliminates tearing on Ghostty/iTerm2/Kitty/WezTerm).
pub const CSI_SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
pub const CSI_SYNC_END: &[u8] = b"\x1b[?2026l";

/// Kitty Keyboard Protocol push (`1|2|4 = 7`) and pop sequences.
pub const KITTY_KBD_PUSH: &[u8] = b"\x1b[>7u";
pub const KITTY_KBD_POP: &[u8] = b"\x1b[<u";

/// Bracketed paste mode enable/disable sequences.
pub const BRACKETED_PASTE_ENABLE: &[u8] = b"\x1b[?2004h";
pub const BRACKETED_PASTE_DISABLE: &[u8] = b"\x1b[?2004l";

/// OSC 133 shell-integration semantic prompt markers (`Cmd+Up` / `Cmd+Down` navigation).
pub const OSC_133_PROMPT_READY: &[u8] = b"\x1b]133;A\x07\x1b]133;B\x07";
pub const OSC_133_COMMAND_START: &[u8] = b"\x1b]133;C\x07";
pub const OSC_133_COMMAND_DONE: &[u8] = b"\x1b]133;D;0\x07\x1b]133;A\x07\x1b]133;B\x07";

static PANIC_HOOK_INIT: Once = Once::new();
static TERMINAL_RAW_ACTIVE: AtomicBool = AtomicBool::new(false);
static TERMINAL_ALT_SCREEN_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone)]
pub enum TuiAction {
    None,
    Quit,
    SubmitPrompt(String),
    CreateSession(String),
    AttachSession(SessionId),
    ForkActiveSession {
        title: Option<String>,
    },
    SetPermissionMode(PermissionMode),
    AnswerUserQuestion {
        session_id: SessionId,
        question_id: QuestionId,
        answers: Vec<UserQuestionAnswer>,
    },
    ResolveApproval {
        session_id: SessionId,
        approval_id: nexus_types::ApprovalId,
        expected_state_rev: u64,
        decision: ApprovalDecision,
    },
    RollbackDiffBatch {
        batch_id: Option<DiffBatchId>,
    },
    PersistConfigPatch {
        path: Vec<String>,
        value: serde_json::Value,
    },
    PersistConfigPatches(Vec<ConfigPatchOp>),
    QueryProviderHealth,
    QueryRag(String),
    QueryWeb(String),
    QueryArtifacts,
    QueryPermissionRules,
    SendPtyInput(Vec<u8>),
    SimulateLoopbackL1,
    SimulateDesktopApprove,
}

/// Evaluates slash commands (`/mode`, `/theme`, `/lang`, `/fork`, `/sessions`, `/model`,
/// `/health`, `/rag`, `/web`, `/artifacts`, `/rules`, `/rollback`, `/diff`, `/pty`, `/clear`, `/help`).
pub fn try_handle_local_slash_command(state: &mut TuiState, trimmed: &str) -> Option<TuiAction> {
    if !trimmed.starts_with('/') {
        return None;
    }
    let (cmd_raw, rest_raw) = match trimmed.split_once(char::is_whitespace) {
        Some((c, r)) => (c, r.trim()),
        None => (trimmed, ""),
    };
    let cmd = cmd_raw.to_ascii_lowercase();
    let arg = if rest_raw.is_empty() {
        None
    } else {
        Some(rest_raw)
    };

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
        "/mode" => {
            let next_mode = match arg {
                None => Some(state.cycle_permission_mode()),
                Some(raw) => {
                    let parsed = parse_permission_mode_str(raw);
                    if let Some(pm) = parsed {
                        state.set_permission_mode_local(pm);
                    }
                    parsed
                }
            };
            let Some(pm) = next_mode else {
                state.set_toast(state.locale.toast_mode_usage(), ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            state.set_toast(state.locale.toast_mode_switched(pm), ToastTone::Positive);
            Some(TuiAction::SetPermissionMode(pm))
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
            let Some(raw) = arg else {
                let tm = state.theme_mode.cycle_next();
                state.theme_mode = tm;
                state.custom_theme = None;
                let msg = state.locale.toast_theme_switched(tm.status_tag());
                state.set_toast(msg, ToastTone::Positive);
                return Some(TuiAction::PersistConfigPatches(tm.to_vault_patch_ops(None)));
            };

            if let Some(tm) = TuiThemeMode::from_config_str(raw) {
                state.theme_mode = tm;
                state.custom_theme = None;
                let msg = state.locale.toast_theme_switched(tm.status_tag());
                state.set_toast(msg, ToastTone::Positive);
                // Preserve backwards-compatible single `PersistConfigPatch` when switching `auto|dark|light`
                if matches!(raw.to_ascii_lowercase().as_str(), "auto" | "dark" | "light") {
                    return Some(TuiAction::PersistConfigPatch {
                        path: vec!["ui".into(), "theme".into()],
                        value: serde_json::json!(tm.as_config_str()),
                    });
                }
                return Some(TuiAction::PersistConfigPatches(tm.to_vault_patch_ops(None)));
            }

            if let Some(custom_pal) = TuiPalette::load_custom_named(raw) {
                let is_light = custom_pal.is_light;
                let label = raw.trim_end_matches(".json").to_string();
                state.theme_mode = TuiThemeMode::Custom;
                state.custom_theme = Some((label.clone(), custom_pal));
                let msg = state.locale.toast_theme_switched(&label);
                state.set_toast(msg, ToastTone::Positive);
                return Some(TuiAction::PersistConfigPatches(
                    TuiThemeMode::Custom.to_vault_patch_ops(Some(is_light)),
                ));
            }

            state.set_toast(state.locale.toast_theme_usage(), ToastTone::Neutral);
            Some(TuiAction::None)
        }
        "/model" => {
            let next_slot = match arg {
                None => {
                    let slots = autocomplete::COMPLIANT_MODEL_SLOTS;
                    let cur_pos = slots
                        .iter()
                        .position(|(s, _, _)| *s == state.model_slot)
                        .unwrap_or(0);
                    slots[(cur_pos + 1) % slots.len()].0.to_string()
                }
                Some(raw) => raw.trim().to_string(),
            };
            state.model_slot = next_slot.clone();
            let toast = match state.locale {
                TuiLocale::ZhCn => format!("主会话模型已切换为 {next_slot}"),
                TuiLocale::EnUs => format!("Primary session model set to {next_slot}"),
            };
            state.set_toast(toast, ToastTone::Positive);
            Some(TuiAction::PersistConfigPatch {
                path: vec!["routing".into(), "session_primary".into()],
                value: serde_json::json!(next_slot),
            })
        }
        "/fork" => Some(TuiAction::ForkActiveSession {
            title: arg.map(str::to_string),
        }),
        "/health" => Some(TuiAction::QueryProviderHealth),
        "/rag" => {
            let Some(q) = arg else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "用法：/rag <检索词>",
                    TuiLocale::EnUs => "Usage: /rag <query>",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            Some(TuiAction::QueryRag(q.to_string()))
        }
        "/web" => {
            let Some(q) = arg else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "用法：/web <检索词>",
                    TuiLocale::EnUs => "Usage: /web <query>",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            Some(TuiAction::QueryWeb(q.to_string()))
        }
        "/artifacts" => Some(TuiAction::QueryArtifacts),
        "/rules" => Some(TuiAction::QueryPermissionRules),
        "/rollback" => {
            let bid = arg
                .map(|s| DiffBatchId(s.to_string()))
                .or_else(|| state.active_view().and_then(|v| v.latest_diff_batch_id.clone()));
            Some(TuiAction::RollbackDiffBatch { batch_id: bid })
        }
        _ => None,
    }
}

/// Handles bracketed paste events (`Event::Paste`): pastes > 6 lines collapse into `[paste #1 +N lines]`.
pub fn handle_paste_event(state: &mut TuiState, text: &str) -> TuiAction {
    if state.show_pty_drawer
        && state.focus == PaneFocus::Pty
        && state.active_approval.is_none()
        && state.active_question.is_none()
    {
        return TuiAction::SendPtyInput(text.as_bytes().to_vec());
    }
    if let Some(qcard) = &mut state.active_question {
        for ch in text.chars().filter(|c| !c.is_control()) {
            qcard.push_freeform_char(ch);
        }
        return TuiAction::None;
    }
    state.insert_pasted_text(text);
    TuiAction::None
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
        && state.active_question.is_none()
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
            KeyCode::Char('s') | KeyCode::Char('k')
                if state.active_approval.is_none() && state.active_question.is_none() =>
            {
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
            KeyCode::Char('r') if state.active_approval.is_none() => {
                let bid = state
                    .active_view()
                    .and_then(|v| v.latest_diff_batch_id.clone());
                return TuiAction::RollbackDiffBatch { batch_id: bid };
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

    // Strict ALT chord handling: Alt+Enter composer newline & Alt+T 5-preset theme cycle!
    if key.modifiers.contains(KeyModifiers::ALT) {
        if state.active_approval.is_none() {
            match key.code {
                KeyCode::Enter
                    if state.focus == PaneFocus::Input
                        && state.active_question.is_none()
                        && !state.show_session_modal
                        && !state.show_help =>
                {
                    state.insert_input_str("\n");
                }
                KeyCode::Char('t') | KeyCode::Char('T') => {
                    let tm = state.theme_mode.cycle_next();
                    state.theme_mode = tm;
                    state.custom_theme = None;
                    let msg = state.locale.toast_theme_switched(tm.status_tag());
                    state.set_toast(msg, ToastTone::Positive);
                    return TuiAction::PersistConfigPatches(tm.to_vault_patch_ops(None));
                }
                _ => {}
            }
        }
        return TuiAction::None;
    }

    // Modal Priority 1: Borderless L1 Approval Card (`a`/`y` approve once, `s` session, `d`/`n`/`Esc` deny; `Enter` unbound!)
    if let Some(req) = state.active_approval.clone() {
        if state.modal_guard_ticks > 0 {
            return TuiAction::None;
        }
        match key.code {
            KeyCode::Char('a') | KeyCode::Char('A') | KeyCode::Char('y') | KeyCode::Char('Y') => {
                return TuiAction::ResolveApproval {
                    session_id: req.session_id,
                    approval_id: req.approval_id,
                    expected_state_rev: req.expected_state_rev,
                    decision: ApprovalDecision::ApproveOnce,
                };
            }
            KeyCode::Char('s') | KeyCode::Char('S') => {
                return TuiAction::ResolveApproval {
                    session_id: req.session_id,
                    approval_id: req.approval_id,
                    expected_state_rev: req.expected_state_rev,
                    decision: ApprovalDecision::ApproveForSession,
                };
            }
            KeyCode::Char('d') | KeyCode::Char('D') | KeyCode::Char('n') | KeyCode::Char('N')
            | KeyCode::Esc => {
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

    // Modal Priority 2: Interactive `AskUserQuestion` Card
    if state.active_question.is_some() {
        let mut submit_payload = None;
        if let Some(qcard) = &mut state.active_question {
            match key.code {
                KeyCode::Up => qcard.move_up(),
                KeyCode::Down => qcard.move_down(),
                KeyCode::Tab | KeyCode::Right => qcard.next_tab(),
                KeyCode::BackTab | KeyCode::Left => qcard.prev_tab(),
                KeyCode::Char(' ') if !qcard.is_on_other_row() => {
                    qcard.toggle_current();
                }
                KeyCode::Backspace => {
                    qcard.backspace_freeform();
                }
                KeyCode::Enter => {
                    if let Some(answers) = qcard.confirm_or_advance() {
                        submit_payload = Some((
                            qcard.request.session_id.clone(),
                            qcard.request.question_id.clone(),
                            answers,
                        ));
                    }
                }
                KeyCode::Char(c) => {
                    qcard.push_freeform_char(c);
                }
                _ => {}
            }
        }
        if let Some((session_id, question_id, answers)) = submit_payload {
            state.record_local_question_submission(&session_id, &question_id, &answers);
            return TuiAction::AnswerUserQuestion {
                session_id,
                question_id,
                answers,
            };
        }
        return TuiAction::None;
    }

    // Modal Priority 3: Help Card
    if state.show_help {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')) {
            state.show_help = false;
        }
        return TuiAction::None;
    }

    // Modal Priority 4: Session Switcher Card (`Ctrl+K` / `Ctrl+S` / `/sessions`)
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

    // `Shift+Tab` (`KeyCode::BackTab`) cycles `PermissionMode` immediately (`Plan -> Ask -> AutoEdit -> FullAccess`)!
    if key.code == KeyCode::BackTab {
        let next_mode = state.cycle_permission_mode();
        state.set_toast(state.locale.toast_mode_switched(next_mode), ToastTone::Positive);
        return TuiAction::SetPermissionMode(next_mode);
    }

    if state.focus == PaneFocus::Input {
        // Handle `@file` & `/` autocomplete menu navigation when visible!
        if let Some(pop) = state.current_autocomplete() {
            let item_len = pop.items.len().max(1);
            match key.code {
                KeyCode::Down => {
                    state.autocomplete_idx = (state.autocomplete_idx + 1) % item_len;
                    return TuiAction::None;
                }
                KeyCode::Up => {
                    state.autocomplete_idx = if state.autocomplete_idx == 0 {
                        item_len - 1
                    } else {
                        state.autocomplete_idx - 1
                    };
                    return TuiAction::None;
                }
                KeyCode::Tab => {
                    let _ = state.accept_autocomplete_selection();
                    return TuiAction::None;
                }
                KeyCode::Esc => {
                    state.autocomplete_dismissed_query = Some(pop.query);
                    return TuiAction::None;
                }
                KeyCode::Enter if !key.modifiers.contains(KeyModifiers::SHIFT) => {
                    if pop.kind == AutocompleteKind::AtFile {
                        let _ = state.accept_autocomplete_selection();
                        return TuiAction::None;
                    }
                    // For `/slash`: if exact command/arg is already typed, run it; else accept selection!
                    let trimmed_now = state.input.trim().to_string();
                    if let Some(direct_act) =
                        try_handle_local_slash_command(state, &trimmed_now)
                    {
                        let _ = state.take_submitted_input();
                        return direct_act;
                    }
                    if let Some((_, exec_now)) = state.accept_autocomplete_selection()
                        && exec_now
                        && let Some(prompt) = state.take_submitted_input()
                        && let Some(act) = try_handle_local_slash_command(state, &prompt)
                    {
                        return act;
                    }
                    return TuiAction::None;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Tab => {
                state.cycle_focus_next();
            }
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

    if key.code == KeyCode::Tab {
        state.cycle_focus_next();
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

async fn ensure_active_session(
    client: &NexusClient,
    state: &mut TuiState,
    default_title: &str,
) -> Result<SessionId, TransportError> {
    if let Some(existing) = state.active_session_id.clone() {
        return Ok(existing);
    }
    let clean_title = text_width::truncate_to_cols(
        &text_width::sanitize_single_line(default_title),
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
    Ok(created_sid)
}

async fn persist_config_ops(
    client: &NexusClient,
    state: &mut TuiState,
    ops: Vec<ConfigPatchOp>,
) -> Result<(), TransportError> {
    if ops.is_empty() {
        return Ok(());
    }
    let first_key = match &ops[0] {
        ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } => path.join("."),
    };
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
        ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {}
        ServerResponse::Error { code, .. }
            if code.to_ascii_uppercase().contains("CONFLICT")
                || code.to_ascii_uppercase().contains("REVISION") =>
        {
            if let Ok(ServerResponse::ConfigValue {
                current_revision, ..
            }) = client
                .request(ClientRequest::GetConfig { key: first_key })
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
    Ok(())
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
        TuiAction::ForkActiveSession { title } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::ForkSession {
                    command_id: CommandId::new(),
                    parent_session_id: sid,
                    at_ledger_seq: None,
                    title,
                })
                .await?;
            state.apply_server_response(resp);
            if let Some(new_sid) = state.active_session_id.clone() {
                let att = client
                    .request(ClientRequest::AttachSession {
                        session_id: new_sid,
                        cursor: AttachCursor::default(),
                    })
                    .await?;
                state.apply_server_response(att);
            }
        }
        TuiAction::SetPermissionMode(mode) => {
            if let Some(sid) = state.active_session_id.clone() {
                let resp = client
                    .request(ClientRequest::SetSessionPermissionMode {
                        command_id: CommandId::new(),
                        session_id: sid,
                        mode,
                    })
                    .await?;
                state.apply_server_response(resp);
            }
            persist_config_ops(
                client,
                state,
                vec![ConfigPatchOp::Set {
                    path: vec!["permissions".into(), "default_mode".into()],
                    value: serde_json::json!(permission_mode_to_config_str(mode)),
                }],
            )
            .await?;
        }
        TuiAction::AnswerUserQuestion {
            session_id,
            question_id,
            answers,
        } => {
            let resp = client
                .request(ClientRequest::AnswerUserQuestion {
                    command_id: CommandId::new(),
                    session_id,
                    question_id,
                    answers,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::SubmitPrompt(prompt) => {
            let sid = ensure_active_session(client, state, &prompt).await?;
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
        TuiAction::RollbackDiffBatch { batch_id } => {
            let Some(bid) = batch_id else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "当前会话暂无可回滚的 2PC 暂存补丁批次",
                    TuiLocale::EnUs => "No 2PC staged diff batch to roll back",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Ok(());
            };
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::RollbackDiffBatch {
                    command_id: CommandId::new(),
                    session_id: sid,
                    batch_id: bid,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::PersistConfigPatch { path, value } => {
            persist_config_ops(client, state, vec![ConfigPatchOp::Set { path, value }]).await?;
        }
        TuiAction::PersistConfigPatches(ops) => {
            persist_config_ops(client, state, ops).await?;
        }
        TuiAction::QueryProviderHealth => {
            let resp = client.request(ClientRequest::ProviderHealthStatus).await?;
            state.apply_server_response(resp);
        }
        TuiAction::QueryRag(query) => {
            let resp = client
                .request(ClientRequest::RagQuery {
                    query,
                    top_k: 5,
                    project_id: None,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::QueryWeb(query) => {
            let resp = client
                .request(ClientRequest::WebSearch { query, limit: 5 })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::QueryArtifacts => {
            let resp = client
                .request(ClientRequest::ListArtifacts {
                    session_id: state.active_session_id.clone(),
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::QueryPermissionRules => {
            let resp = client.request(ClientRequest::ListPermissionRules).await?;
            state.apply_server_response(resp);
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

/// Synchronizes `ui.language`, `ui.theme`, `ui.theme_preset`, `permissions.default_mode`,
/// `routing.session_primary`, and RWI substrate status from `nexusd` on TUI startup.
pub async fn sync_initial_preferences(client: &NexusClient, state: &mut TuiState) {
    for key in [
        "ui.language",
        "ui.theme",
        "ui.theme_preset",
        "permissions.default_mode",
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

/// Primary-screen inline wrapper around `CrosstermBackend<Stdout>`:
/// Queries cursor position (`\x1b[6n`) with a fast 25ms `libc::poll` guard so real terminals
/// anchor `Viewport::Inline` at the exact prompt row while headless `portable-pty` tests
/// never hang waiting for an unanswered DSR escape sequence!
struct PrimaryInlineBackend {
    inner: CrosstermBackend<Stdout>,
}

impl PrimaryInlineBackend {
    fn new(stdout: Stdout) -> Self {
        Self {
            inner: CrosstermBackend::new(stdout),
        }
    }

    fn fast_cursor_position(&mut self) -> io::Result<Position> {
        let mut out = io::stdout();
        out.write_all(b"\x1b[6n")?;
        out.flush()?;

        #[cfg(unix)]
        {
            let mut pfd = libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pfd, 1, 25) };
            if ready <= 0 || (pfd.revents & libc::POLLIN) == 0 {
                return Ok(Position::new(0, 0));
            }
            let mut buf = [0u8; 32];
            let mut len = 0usize;
            while len < buf.len() {
                let mut byte = [0u8; 1];
                let n = unsafe {
                    libc::read(
                        libc::STDIN_FILENO,
                        byte.as_mut_ptr().cast::<libc::c_void>(),
                        1,
                    )
                };
                if n <= 0 {
                    break;
                }
                buf[len] = byte[0];
                len += 1;
                if byte[0] == b'R' {
                    break;
                }
                let next_ready = unsafe { libc::poll(&mut pfd, 1, 5) };
                if next_ready <= 0 {
                    break;
                }
            }
            if let Some(pos) = parse_dsr_reply(&buf[..len]) {
                return Ok(pos);
            }
        }

        Ok(Position::new(0, 0))
    }
}

fn parse_dsr_reply(bytes: &[u8]) -> Option<Position> {
    let s = std::str::from_utf8(bytes).ok()?;
    let esc_pos = s.rfind("\x1b[")?;
    let body = &s[esc_pos + 2..];
    let r_pos = body.find('R')?;
    let coords = &body[..r_pos];
    let (row_s, col_s) = coords.split_once(';')?;
    let row_1: u16 = row_s.parse().ok()?;
    let col_1: u16 = col_s.parse().ok()?;
    Some(Position::new(col_1.saturating_sub(1), row_1.saturating_sub(1)))
}

impl Backend for PrimaryInlineBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        self.inner.draw(content)
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        self.inner.append_lines(n)
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.inner.show_cursor()
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.fast_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> io::Result<()> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.inner.clear_region(clear_type)
    }

    fn size(&self) -> io::Result<Size> {
        self.inner.size()
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> io::Result<()> {
        Backend::flush(&mut self.inner)
    }
}

fn restore_terminal_surface() {
    if TERMINAL_RAW_ACTIVE.swap(false, Ordering::AcqRel) {
        let mut stdout = io::stdout();
        let _ = stdout.write_all(CSI_SYNC_END);
        let _ = stdout.write_all(KITTY_KBD_POP);
        let _ = stdout.write_all(BRACKETED_PASTE_DISABLE);
        if TERMINAL_ALT_SCREEN_ACTIVE.swap(false, Ordering::AcqRel) {
            let _ = execute!(stdout, ShowCursor, LeaveAlternateScreen);
        } else {
            let _ = execute!(stdout, ShowCursor);
            let _ = stdout.write_all(b"\r\n");
        }
        let _ = stdout.flush();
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
    terminal: Terminal<PrimaryInlineBackend>,
    inline_mode: bool,
}

impl TerminalSessionGuard {
    fn enter(fullscreen: bool) -> io::Result<Self> {
        install_panic_hook_once();
        enable_raw_mode()?;
        TERMINAL_RAW_ACTIVE.store(true, Ordering::Release);

        let mut stdout = io::stdout();
        if fullscreen {
            if let Err(e) = execute!(stdout, EnterAlternateScreen) {
                restore_terminal_surface();
                return Err(e);
            }
            TERMINAL_ALT_SCREEN_ACTIVE.store(true, Ordering::Release);
        } else {
            TERMINAL_ALT_SCREEN_ACTIVE.store(false, Ordering::Release);
        }

        // Enable Kitty Keyboard Protocol (`\x1b[>7u`), Bracketed Paste (`\x1b[?2004h`), and OSC 133!
        let _ = stdout.write_all(KITTY_KBD_PUSH);
        let _ = stdout.write_all(BRACKETED_PASTE_ENABLE);
        let _ = stdout.write_all(OSC_133_PROMPT_READY);
        let _ = stdout.flush();

        let backend = PrimaryInlineBackend::new(stdout);
        let options = if fullscreen {
            TerminalOptions {
                viewport: Viewport::Fullscreen,
            }
        } else {
            let sz = backend.size().unwrap_or(Size::new(100, 28));
            let inline_h = sz.height.saturating_sub(1).clamp(8, 28).min(sz.height.max(1));
            TerminalOptions {
                viewport: Viewport::Inline(inline_h),
            }
        };

        match Terminal::with_options(backend, options) {
            Ok(terminal) => Ok(Self {
                terminal,
                inline_mode: !fullscreen,
            }),
            Err(e) => {
                restore_terminal_surface();
                Err(e)
            }
        }
    }

    /// Streams finalized older transcript entries into native terminal scrollback via
    /// `terminal.insert_before(...)`, keeping the live inline viewport clean while preserving
    /// native mouse text selection, scrollback, and `Cmd+F` search!
    fn flush_completed_scrollback(&mut self, state: &mut TuiState) -> io::Result<()> {
        if !self.inline_mode {
            return Ok(());
        }
        let Ok(sz) = self.terminal.size() else {
            return Ok(());
        };
        if sz.width < 12 {
            return Ok(());
        }
        let max_w = sz.width.saturating_sub(2) as usize;
        let pal = state.active_palette();

        // Keep the most recent 6 entries inside the live viewport so context + Ctrl+O stay immediate,
        // and push older finalized entries above into primary-screen scrollback!
        const KEEP_LIVE_TAIL: usize = 6;
        let mut batches_to_insert: Vec<Vec<ratatui::text::Line<'static>>> = Vec::new();

        if let Some(sid) = state.active_session_id.clone()
            && let Some(view) = state.views.get(&sid)
        {
            let target_end = view.messages.len().saturating_sub(KEEP_LIVE_TAIL);
            let mut cursor = view.flushed_scrollback_count;
            while cursor < target_end {
                if !view.messages[cursor].is_finalized_for_scrollback() {
                    break;
                }
                let mut rendered = render_transcript_entry_lines(state, view, cursor, max_w, pal);
                rendered.push(ratatui::text::Line::from(""));
                batches_to_insert.push(rendered);
                cursor += 1;
            }
            let new_flushed = cursor;
            if new_flushed > view.flushed_scrollback_count
                && let Some(v_mut) = state.views.get_mut(&sid)
            {
                v_mut.flushed_scrollback_count = new_flushed;
            }
        }

        for lines in batches_to_insert {
            let h = (lines.len() as u16).max(1);
            self.terminal.insert_before(h, |buf| {
                let area = Rect::new(
                    buf.area.x + 1,
                    buf.area.y,
                    buf.area.width.saturating_sub(2),
                    buf.area.height,
                );
                ratatui::widgets::Paragraph::new(lines).render(area, buf);
            })?;
        }

        Ok(())
    }

    fn synchronized_draw(&mut self, state: &mut TuiState) -> io::Result<()> {
        let mut stdout = io::stdout();
        let _ = stdout.write_all(CSI_SYNC_BEGIN);
        let _ = stdout.flush();

        let _ = self.flush_completed_scrollback(state);
        let res = self.terminal.draw(|f| render_tui(f, state)).map(|_| ());

        let _ = stdout.write_all(CSI_SYNC_END);
        let _ = stdout.flush();
        res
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
    run_interactive_tui_with_mode(client, initial_session, false).await
}

pub async fn run_interactive_tui_with_mode(
    client: &NexusClient,
    initial_session: Option<SessionId>,
    fullscreen: bool,
) -> Result<(), TransportError> {
    let mut state = TuiState::new();
    state.ensure_workspace_files_loaded();
    state.connection = client.connection_status();
    let mut stream_rx = client.subscribe();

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

    let mut guard = TerminalSessionGuard::enter(fullscreen)?;

    if let Ok(sz) = guard.terminal.size() {
        let (pty_r, pty_c) = compute_pty_inner_size_with_drawers(
            Rect::new(0, 0, sz.width, sz.height),
            state.show_diff_drawer && state.show_pty_drawer,
        );
        state.resize_pty_grid(pty_r, pty_c);
    }

    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(80));

    loop {
        guard.synchronized_draw(&mut state)?;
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
                        if matches!(action, TuiAction::SubmitPrompt(_)) {
                            let mut out = io::stdout();
                            let _ = out.write_all(OSC_133_COMMAND_START);
                            let _ = out.flush();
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
                    Some(Ok(Event::Paste(pasted))) => {
                        let action = handle_paste_event(&mut state, &pasted);
                        dispatch_tui_action(client, &mut state, action).await?;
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
                    let is_turn_done = matches!(
                        &item,
                        crate::transport::ClientStreamItem::Semantic(ev)
                            if matches!(ev.payload, nexus_protocol::SemanticEventPayload::TurnCompleted { .. })
                    );
                    state.apply_stream_item(item);
                    if is_turn_done {
                        let mut out = io::stdout();
                        let _ = out.write_all(OSC_133_COMMAND_DONE);
                        let _ = out.flush();
                    }
                }
            }
            _ = tick.tick() => {
                state.tick();
            }
        }
    }

    Ok(())
}

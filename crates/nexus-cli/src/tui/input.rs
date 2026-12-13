//! Interactive TUI keybinding & bracketed-paste dispatcher (`Esc` mid-turn interrupt,
//! `Ctrl+C` turn-cancel vs idle-quit, `Ctrl+X` RWI emergency stop, and `Enter` / `Alt+Enter`
//! mid-turn prompt queueing & live steering).

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use nexus_types::{ApprovalDecision, PermissionMode};

use super::TuiAction;
use super::autocomplete::AutocompleteKind;
use super::state::{PaneFocus, ToastTone, TuiState};
use super::try_handle_local_slash_command;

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
            // `Ctrl+X` ALWAYS triggers RWI Computer Use Emergency Stop immediately!
            KeyCode::Char('x') | KeyCode::Char('X') => {
                state.rwi_active = false;
                state.rwi_hud_active = false;
                state.rwi_active_leases.clear();
                state.set_toast(state.locale.toast_rwi_emergency_stop(), ToastTone::Danger);
                return TuiAction::RwiEmergencyStop;
            }
            KeyCode::Char('c') if in_live_pty => {
                return TuiAction::SendPtyInput(vec![0x03]);
            }
            KeyCode::Char('c') => {
                if state.is_active_session_running() && !state.ctrl_c_interrupt_pending {
                    state.ctrl_c_interrupt_pending = true;
                    state.set_toast(state.locale.toast_ctrl_c_interrupt(), ToastTone::Neutral);
                    return TuiAction::CancelTurn {
                        session_id: state.active_session_id.clone(),
                        reason: Some("tui_ctrl_c_interrupt".to_string()),
                    };
                }
                state.should_quit = true;
                return TuiAction::Quit;
            }
            KeyCode::Char('q') => {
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
                return TuiAction::TogglePtyDrawer;
            }
            KeyCode::Char('o') if state.active_approval.is_none() => {
                state.cycle_output_disclosure();
                let label = state.locale.disclosure_label(state.output_disclosure);
                let toast = match state.locale {
                    super::i18n::TuiLocale::ZhCn => format!("输出披露：{label}"),
                    super::i18n::TuiLocale::EnUs => format!("Output disclosure: {label}"),
                };
                state.set_toast(toast, ToastTone::Neutral);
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

    // Full Access is the only permission mode with an explicit secondary
    // confirmation when entered by slash command. Shift+Tab intentionally keeps
    // its established immediate cycle semantics for backwards compatibility.
    if state.pending_full_access_confirm {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                state.pending_full_access_confirm = false;
                state.set_permission_mode_local(PermissionMode::FullAccess);
                state.set_toast(
                    state.locale.toast_mode_switched(PermissionMode::FullAccess),
                    ToastTone::Positive,
                );
                return TuiAction::SetPermissionMode(PermissionMode::FullAccess);
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                state.pending_full_access_confirm = false;
                state.set_toast(state.locale.full_access_cancelled(), ToastTone::Neutral);
                return TuiAction::None;
            }
            // Let the operator choose the explicit slash form from the composer.
            // The leading slash dismisses this transient prompt and is then handled
            // by the normal input path below.
            KeyCode::Char('/') if state.focus == PaneFocus::Input => {
                state.pending_full_access_confirm = false;
            }
            _ => return TuiAction::None,
        }
    }

    // Strict ALT chord handling:
    // - When session is Running & composer has text: `Alt+Enter` injects live mid-turn Steer!
    // - Otherwise: `Alt+Enter` inserts composer newline & `Alt+T` cycles 5-preset TrueColor themes!
    if key.modifiers.contains(KeyModifiers::ALT) {
        if state.active_approval.is_none() {
            match key.code {
                KeyCode::Enter
                    if state.focus == PaneFocus::Input
                        && state.active_question.is_none()
                        && !state.show_session_modal
                        && !state.show_help =>
                {
                    if state.is_active_session_running() && !state.input.trim().is_empty() {
                        if let Some(guidance) = state.take_submitted_input() {
                            if let Some(local_act) =
                                try_handle_local_slash_command(state, &guidance)
                            {
                                return local_act;
                            }
                            state.set_toast(
                                state.locale.toast_steered_mid_turn(),
                                ToastTone::Positive,
                            );
                            return TuiAction::SteerTurn {
                                session_id: state.active_session_id.clone(),
                                guidance,
                                weight: None,
                            };
                        }
                    } else {
                        state.insert_input_str("\n");
                    }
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
        if key.code == KeyCode::Esc {
            state.active_question = None;
            return TuiAction::None;
        }
        let mut submit_payload = None;
        if let Some(qcard) = &mut state.active_question {
            let option_shortcut_ready = !qcard.is_on_other_row();
            match key.code {
                KeyCode::Up => qcard.move_up(),
                KeyCode::Down => qcard.move_down(),
                KeyCode::Tab => qcard.next_tab(),
                KeyCode::Right if option_shortcut_ready => qcard.next_tab(),
                KeyCode::BackTab => qcard.prev_tab(),
                KeyCode::Left if option_shortcut_ready => qcard.prev_tab(),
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
                KeyCode::Char(c) if option_shortcut_ready && ('1'..='9').contains(&c) => {
                    let _ = qcard.select_option_shortcut(c.to_digit(10).unwrap_or_default() as usize);
                }
                KeyCode::Char('s') | KeyCode::Char('S') if option_shortcut_ready => {
                    submit_payload = Some((
                        qcard.request.session_id.clone(),
                        qcard.request.question_id.clone(),
                        qcard.auto_decide_answers_for_locale(state.locale),
                    ));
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

    // `Shift+Tab` (`KeyCode::BackTab`) cycles `PermissionMode`, requiring secondary confirmation
    // before entering `PermissionMode::FullAccess` (parity with Desktop & `/mode full-access`).
    if key.code == KeyCode::BackTab {
        let candidate = super::state::next_permission_mode(state.permission_mode);
        if candidate == PermissionMode::FullAccess {
            state.pending_full_access_confirm = true;
            state.set_toast(state.locale.full_access_confirmation(), ToastTone::Danger);
            return TuiAction::None;
        }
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
                    if let Some(direct_act) = try_handle_local_slash_command(state, &trimmed_now) {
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
                    if state.is_active_session_running() {
                        state.set_toast(state.locale.toast_queued_mid_turn(), ToastTone::Neutral);
                        return TuiAction::QueuePrompt {
                            session_id: state.active_session_id.clone(),
                            prompt,
                        };
                    }
                    return TuiAction::SubmitPrompt(prompt);
                }
            }
            KeyCode::Backspace => state.backspace_input(),
            KeyCode::Delete => state.delete_forward_input(),
            KeyCode::Up => state.history_prev(),
            KeyCode::Down => state.history_next(),
            KeyCode::Left => state.move_cursor_left(),
            KeyCode::Right => state.move_cursor_right(),
            KeyCode::Home => state.move_cursor_home(),
            KeyCode::End => state.move_cursor_end(),
            KeyCode::Esc => {
                // While active session is Running, `Esc` MUST emit CancelTurn and NEVER quit TUI!
                if state.is_active_session_running() {
                    state.set_toast(state.locale.toast_interrupting_turn(), ToastTone::Neutral);
                    return TuiAction::CancelTurn {
                        session_id: state.active_session_id.clone(),
                        reason: Some("tui_esc_interrupt".to_string()),
                    };
                }
                state.focus = PaneFocus::Transcript;
            }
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
        KeyCode::Esc => {
            if state.is_active_session_running() {
                state.focus = PaneFocus::Input;
                state.set_toast(state.locale.toast_interrupting_turn(), ToastTone::Neutral);
                return TuiAction::CancelTurn {
                    session_id: state.active_session_id.clone(),
                    reason: Some("tui_esc_interrupt".to_string()),
                };
            }
            state.focus = PaneFocus::Input;
            TuiAction::None
        }
        KeyCode::Char('q') => {
            state.should_quit = true;
            TuiAction::Quit
        }
        KeyCode::Char('?') => {
            state.show_help = !state.show_help;
            TuiAction::None
        }
        KeyCode::Char('i') => {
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
        KeyCode::PageDown => match state.focus {
            PaneFocus::Diff => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_diff_scroll.get();
                    v.diff_scroll = v.diff_scroll.min(max_s).saturating_add(10).min(max_s);
                }
                TuiAction::None
            }
            PaneFocus::Transcript => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_transcript_scroll.get();
                    v.transcript_scroll = v.transcript_scroll.min(max_s).saturating_sub(10);
                }
                TuiAction::None
            }
            _ => TuiAction::None,
        },
        KeyCode::PageUp => match state.focus {
            PaneFocus::Diff => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_diff_scroll.get();
                    v.diff_scroll = v.diff_scroll.min(max_s).saturating_sub(10);
                }
                TuiAction::None
            }
            PaneFocus::Transcript => {
                if let Some(v) = state.active_view_mut() {
                    let max_s = v.max_transcript_scroll.get();
                    v.transcript_scroll =
                        v.transcript_scroll.min(max_s).saturating_add(10).min(max_s);
                }
                TuiAction::None
            }
            _ => TuiAction::None,
        },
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

#[cfg(test)]
mod tests {
    use super::handle_key_event;
    use crate::tui::state::ActiveQuestionCard;
    use crate::tui::{TuiAction, TuiState, try_handle_local_slash_command};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use nexus_types::{
        QuestionId, SessionId, UserQuestionItem, UserQuestionOption, UserQuestionRequest,
    };

    fn question_card() -> ActiveQuestionCard {
        ActiveQuestionCard::new(UserQuestionRequest {
            question_id: QuestionId("q_input_shortcuts".into()),
            session_id: SessionId("ses_input_shortcuts".into()),
            title: "Shortcuts".into(),
            questions: vec![UserQuestionItem {
                id: "item".into(),
                header: "Choice".into(),
                question: "Pick".into(),
                options: vec![
                    UserQuestionOption {
                        label: "One".into(),
                        description: String::new(),
                    },
                    UserQuestionOption {
                        label: "Two".into(),
                        description: String::new(),
                    },
                ],
                multi_select: false,
            }],
            created_at_ms: 0,
        })
    }

    #[test]
    fn number_key_and_s_submit_question_without_entering_freeform() {
        let mut state = TuiState::new();
        state.active_question = Some(question_card());
        let action = handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
        );
        assert!(matches!(action, TuiAction::None));
        assert_eq!(state.active_question.as_ref().unwrap().drafts[0].cursor, 1);

        let action = handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
        );
        match action {
            TuiAction::AnswerUserQuestion { answers, .. } => {
                assert_eq!(answers[0].selected_labels, vec!["Two"]);
            }
            other => panic!("expected shortcut answer, got {other:?}"),
        }
    }

    #[test]
    fn full_access_slash_and_shift_tab_both_require_confirmation() {
        let mut state = TuiState::new();
        let action = try_handle_local_slash_command(&mut state, "/mode full-access");
        assert!(matches!(action, Some(TuiAction::None)));
        assert!(state.pending_full_access_confirm);

        let action = handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
        );
        assert!(matches!(
            action,
            TuiAction::SetPermissionMode(nexus_types::PermissionMode::FullAccess)
        ));
        assert!(!state.pending_full_access_confirm);

        state.permission_mode = nexus_types::PermissionMode::AutoEdit;
        let action = handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        );
        assert!(matches!(action, TuiAction::None));
        assert!(state.pending_full_access_confirm);

        let confirm = handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
        );
        assert!(matches!(
            confirm,
            TuiAction::SetPermissionMode(nexus_types::PermissionMode::FullAccess)
        ));
        assert!(!state.pending_full_access_confirm);
    }
}

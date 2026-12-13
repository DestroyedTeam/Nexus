//! Interactive `pi`/`omp`-grade Primary-Screen Inline TUI lifecycle (`Viewport::Inline` +
//! `terminal.insert_before(...)` + CSI 2026 Synchronized Output + OSC 133 semantic markers +
//! Kitty Keyboard Protocol `\x1b[>7u` + Bracketed Paste), V3 slash-command router, and RPC dispatcher.

pub mod autocomplete;
pub mod diff_highlight;
pub mod i18n;
pub mod input;
pub mod markdown;
pub mod render;
pub mod render_v3;
pub mod state;
pub mod syntax;
pub mod text_width;
pub mod theme;

use crossterm::cursor::Show as ShowCursor;
use crossterm::event::{Event, EventStream};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::{
    AnnotationId, ApprovalDecision, CommandId, ConfigPatchOp, DiffBatchId, PermissionMode,
    ProjectId, QuestionId, QueuedPromptId, RewindScope, SessionId, SubAgentRunId,
    UserQuestionAnswer,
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
pub use input::{handle_key_event, handle_paste_event};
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

/// Build an OSC 52 clipboard write sequence for terminals that explicitly support it.
pub fn osc52_clipboard_sequence(text: &str) -> Vec<u8> {
    format!("\x1b]52;c;{}\x07", encode_base64(text.as_bytes())).into_bytes()
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let a = chunk[0]; let b = *chunk.get(1).unwrap_or(&0); let c = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(a >> 2) as usize] as char);
        out.push(TABLE[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[(((b & 15) << 2) | (c >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(c & 63) as usize] as char } else { '=' });
    }
    out
}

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
static KITTY_KBD_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone)]
pub enum TuiAction {
    None,
    Quit,
    SubmitPrompt(String),
    CancelTurn {
        session_id: Option<SessionId>,
        reason: Option<String>,
    },
    SteerTurn {
        session_id: Option<SessionId>,
        guidance: String,
        weight: Option<f32>,
    },
    QueuePrompt {
        session_id: Option<SessionId>,
        prompt: String,
    },
    ListQueuedPrompts,
    EditQueuedPrompt {
        queue_id: QueuedPromptId,
        prompt: String,
    },
    CancelQueuedPrompt {
        queue_id: QueuedPromptId,
    },
    PromoteQueuedToSteer {
        queue_id: QueuedPromptId,
    },
    AskSideQuestion {
        question: String,
    },
    CompactSession {
        focus_instructions: Option<String>,
    },
    GetContextBudget,
    GetSessionCost,
    ListAvailableModels { force_refresh: bool },
    SwitchSessionModel {
        model_id: String,
        reasoning_effort: Option<String>,
    },
    EnterOrInspectPlan,
    GetSessionPlan,
    ApprovePlan {
        target_mode: Option<PermissionMode>,
    },
    RejectPlan {
        feedback: String,
    },
    StartGoalLoop {
        objective: String,
        verification_command: Option<String>,
        max_iterations: u32,
    },
    StopGoalLoop,
    ListSkills,
    InvokeSkill {
        skill_id: String,
        arguments: Option<String>,
    },
    ListTasksAndSubAgents,
    ReadBackgroundTask {
        task_id: String,
    },
    SendTaskOrSubAgentInput {
        id: String,
        input: String,
    },
    KillTaskOrSubAgent {
        id: String,
    },
    UndoLastTurn {
        scope: RewindScope,
    },
    UpsertAnnotation {
        text: String,
        weight: f32,
        pinned: bool,
        scope: String,
    },
    DeleteAnnotation {
        annotation_id: AnnotationId,
    },
    ListAnnotations,
    RwiEmergencyStop,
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
    TogglePtyDrawer,
    ResizeSessionPty {
        rows: u16,
        cols: u16,
    },
    SendPtyInput(Vec<u8>),
    SimulateLoopbackL1,
    SimulateDesktopApprove,
}

/// Tokenizes shell-like quoted words (`"cargo test -p x"` or `'...'`) without pulling external deps.
pub fn split_shell_words(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
        } else if in_double {
            if ch == '"' {
                in_double = false;
            } else if ch == '\\'
                && let Some(&next) = chars.peek()
                && matches!(next, '"' | '\\')
            {
                cur.push(next);
                chars.next();
            } else {
                cur.push(ch);
            }
        } else {
            match ch {
                '\'' => in_single = true,
                '"' => in_double = true,
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(ch),
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Parses `/goal <objective> [--verify "<cmd>"] [--max-iter N]`.
pub fn parse_goal_slash_args(raw: &str) -> Option<(String, Option<String>, u32)> {
    let tokens = split_shell_words(raw);
    if tokens.is_empty() {
        return None;
    }
    let mut obj_parts = Vec::new();
    let mut verify_cmd = None;
    let mut max_iter: u32 = 12;
    let mut idx = 0;

    while idx < tokens.len() {
        match tokens[idx].as_str() {
            "--verify" | "-v" => {
                if let Some(cmd) = tokens.get(idx + 1) {
                    verify_cmd = Some(cmd.clone());
                    idx += 2;
                    continue;
                }
            }
            "--max-iter" | "--max-iterations" => {
                if let Some(n_raw) = tokens.get(idx + 1)
                    && let Ok(n) = n_raw.parse::<u32>()
                {
                    max_iter = n.clamp(1, 64);
                    idx += 2;
                    continue;
                }
            }
            other if other.starts_with("--verify=") => {
                verify_cmd = Some(other["--verify=".len()..].to_string());
                idx += 1;
                continue;
            }
            _ => {}
        }
        obj_parts.push(tokens[idx].clone());
        idx += 1;
    }

    let objective = obj_parts.join(" ").trim().to_string();
    if objective.is_empty() {
        None
    } else {
        Some((objective, verify_cmd, max_iter))
    }
}

fn parse_annotation_weight_and_text(raw: &str) -> Option<(f32, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((first, rest)) = trimmed.split_once(char::is_whitespace) {
        let rest_clean = rest.trim();
        if !rest_clean.is_empty() {
            if let Ok(w) = first.parse::<f32>() {
                return Some((w.clamp(0.1, 5.0), rest_clean.to_string()));
            }
            let named = match first.to_ascii_lowercase().as_str() {
                "critical" | "p0" | "max" => Some(4.0),
                "high" | "p1" => Some(2.5),
                "medium" | "normal" | "p2" => Some(1.5),
                "low" | "p3" | "min" => Some(0.5),
                _ => None,
            };
            if let Some(w) = named {
                return Some((w, rest_clean.to_string()));
            }
        }
    }
    Some((1.5, trimmed.to_string()))
}

/// Evaluates all V2 + V3 slash commands (`/btw`, `/compact`, `/context`, `/cost`, `/plan`,
/// `/goal`, `/skill`, `/tasks`, `/undo`, `/steer`, `/queue`, `/pin`, `/annotate`, `/model`,
/// `/mode`, `/theme`, `/lang`, `/fork`, `/sessions`, `/health`, `/rag`, `/web`, `/artifacts`,
/// `/rules`, `/rollback`, `/diff`, `/pty`, `/clear`, `/help`).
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
        "/status" => {
            let conn_label = match &state.connection {
                crate::transport::ConnectionStatus::Connected {
                    mode,
                    daemon_boot_id,
                    daemon_version,
                    ..
                } => format!("connected ({mode}, v{daemon_version}, boot={daemon_boot_id})"),
                crate::transport::ConnectionStatus::Connecting => "connecting".to_string(),
                crate::transport::ConnectionStatus::Reconnecting { attempt, reason } => {
                    format!("reconnecting (#{attempt}: {reason})")
                }
                crate::transport::ConnectionStatus::Disconnected { reason } => {
                    format!("disconnected ({reason})")
                }
            };
            let uds_path = crate::transport::default_ui_socket_path()
                .display()
                .to_string();
            let active_session = state
                .active_session_id
                .as_ref()
                .map(|id| id.as_str().to_string())
                .unwrap_or_else(|| "none".to_string());
            let perm_mode = permission_mode_to_config_str(state.permission_mode);
            let disclosure = state.locale.disclosure_label(state.output_disclosure);
            let summary = match state.locale {
                TuiLocale::ZhCn => format!(
                    "状态 · 连接: {conn_label} | UDS: {uds_path} | 会话: {active_session} | 模型: {} | 权限: {perm_mode} | 披露: {disclosure}",
                    state.model_slot
                ),
                TuiLocale::EnUs => format!(
                    "Status · Conn: {conn_label} | UDS: {uds_path} | Session: {active_session} | Model: {} | Mode: {perm_mode} | Disclosure: {disclosure}",
                    state.model_slot
                ),
            };
            if let Some(view) = state.active_view_mut() {
                view.messages.push(TranscriptEntry::Milestone(summary.clone()));
            }
            state.set_toast(summary, ToastTone::Positive);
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
            Some(TuiAction::TogglePtyDrawer)
        }
        "/mode" => {
            let next_mode = match arg {
                None => {
                    let candidate = state::next_permission_mode(state.permission_mode);
                    if candidate == PermissionMode::FullAccess {
                        state.pending_full_access_confirm = true;
                        state.set_toast(
                            state.locale.full_access_confirmation(),
                            ToastTone::Danger,
                        );
                        return Some(TuiAction::None);
                    }
                    Some(state.cycle_permission_mode())
                }
                Some(raw) => {
                    let mut parts = raw.split_whitespace();
                    let mode_raw = parts.next().unwrap_or_default();
                    let confirmed = parts.any(|part| {
                        part.eq_ignore_ascii_case("confirm")
                            || part.eq_ignore_ascii_case("--confirm")
                    });
                    let parsed = parse_permission_mode_str(mode_raw);
                    if parsed == Some(PermissionMode::FullAccess) && !confirmed {
                        state.pending_full_access_confirm = true;
                        state.set_toast(
                            state.locale.full_access_confirmation(),
                            ToastTone::Danger,
                        );
                        return Some(TuiAction::None);
                    }
                    if let Some(pm) = parsed {
                        state.pending_full_access_confirm = false;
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
            let Some(raw_arg) = arg else {
                return Some(TuiAction::ListAvailableModels { force_refresh: false });
            };
            let raw_arg = raw_arg.trim();
            if raw_arg.eq_ignore_ascii_case("list") {
                return Some(TuiAction::ListAvailableModels { force_refresh: false });
            }
            if raw_arg.eq_ignore_ascii_case("refresh") {
                return Some(TuiAction::ListAvailableModels { force_refresh: true });
            }
            let (next_slot, effort) = match raw_arg.split_once(char::is_whitespace) {
                    Some((m, e)) if !e.trim().is_empty() => {
                        (m.trim().to_string(), Some(e.trim().to_string()))
                    }
                    _ => (raw_arg.to_string(), None),
            };
            state.model_slot = next_slot.clone();
            let toast = match state.locale {
                TuiLocale::ZhCn => format!("主会话模型已切换为 {next_slot}"),
                TuiLocale::EnUs => format!("Primary session model set to {next_slot}"),
            };
            state.set_toast(toast, ToastTone::Positive);
            Some(TuiAction::SwitchSessionModel {
                model_id: next_slot,
                reasoning_effort: effort,
            })
        }
        "/btw" => {
            let Some(q) = arg else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "用法：/btw <问题> · 旁路问答，不打断当前回合",
                    TuiLocale::EnUs => "Usage: /btw <question> · ask a side question without interrupting",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            Some(TuiAction::AskSideQuestion {
                question: q.to_string(),
            })
        }
        "/note" => {
            let Some(annotation) = arg else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "用法：/note <批注> · 非打断式加权批注（权重 1.8）",
                    TuiLocale::EnUs => "Usage: /note <annotation> · non-interrupting weighted note (weight 1.8)",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            let guidance = match state.locale {
                TuiLocale::ZhCn => format!("[用户划词批注] 针对当前会话的批注：{annotation}"),
                TuiLocale::EnUs => format!("[User Annotation] Session note: {annotation}"),
            };
            Some(TuiAction::SteerTurn {
                session_id: state.active_session_id.clone(),
                guidance,
                weight: Some(1.8),
            })
        }
        "/compact" => Some(TuiAction::CompactSession {
            focus_instructions: arg.map(str::to_string),
        }),
        "/context" | "/ctx" => Some(TuiAction::GetContextBudget),
        "/cost" => Some(TuiAction::GetSessionCost),
        "/plan" => match arg {
            None => {
                state.set_permission_mode_local(PermissionMode::Plan);
                state.set_toast(
                    state.locale.toast_mode_switched(PermissionMode::Plan),
                    ToastTone::Positive,
                );
                Some(TuiAction::EnterOrInspectPlan)
            }
            Some(sub) => {
                let (verb, tail) = match sub.split_once(char::is_whitespace) {
                    Some((v, t)) => (v.to_ascii_lowercase(), t.trim()),
                    None => (sub.to_ascii_lowercase(), ""),
                };
                match verb.as_str() {
                    "approve" | "accept" | "ok" => {
                        let target_mode = if tail.is_empty() {
                            None
                        } else {
                            parse_permission_mode_str(tail)
                        };
                        Some(TuiAction::ApprovePlan { target_mode })
                    }
                    "reject" | "deny" => {
                        let feedback = if tail.is_empty() {
                            "Please revise the plan before executing edits.".to_string()
                        } else {
                            tail.to_string()
                        };
                        Some(TuiAction::RejectPlan { feedback })
                    }
                    "show" | "status" | "get" => Some(TuiAction::GetSessionPlan),
                    _ => {
                        let msg = match state.locale {
                            TuiLocale::ZhCn => "用法：/plan [approve [mode] | reject <意见> | show]",
                            TuiLocale::EnUs => "Usage: /plan [approve [mode] | reject <feedback> | show]",
                        };
                        state.set_toast(msg, ToastTone::Neutral);
                        Some(TuiAction::None)
                    }
                }
            }
        },
        "/goal" => {
            let Some(raw_goal) = arg else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "用法：/goal <目标> --verify \"<验证命令>\" 或 /goal stop",
                    TuiLocale::EnUs => "Usage: /goal <objective> --verify \"<cmd>\" or /goal stop",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            if matches!(
                raw_goal.to_ascii_lowercase().as_str(),
                "stop" | "cancel" | "off" | "abort"
            ) {
                return Some(TuiAction::StopGoalLoop);
            }
            if let Some((objective, verification_command, max_iterations)) =
                parse_goal_slash_args(raw_goal)
            {
                Some(TuiAction::StartGoalLoop {
                    objective,
                    verification_command,
                    max_iterations,
                })
            } else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "用法：/goal <目标> --verify \"<验证命令>\"",
                    TuiLocale::EnUs => "Usage: /goal <objective> --verify \"<cmd>\"",
                };
                state.set_toast(msg, ToastTone::Neutral);
                Some(TuiAction::None)
            }
        }
        "/skill" | "/skills" => match arg {
            None => Some(TuiAction::ListSkills),
            Some(raw) if raw.eq_ignore_ascii_case("list") => Some(TuiAction::ListSkills),
            Some(raw) => {
                let (skill_id, skill_args) = match raw.split_once(char::is_whitespace) {
                    Some((id, rest)) if !rest.trim().is_empty() => {
                        (id.trim().to_string(), Some(rest.trim().to_string()))
                    }
                    _ => (raw.trim().to_string(), None),
                };
                Some(TuiAction::InvokeSkill {
                    skill_id,
                    arguments: skill_args,
                })
            }
        },
        "/tasks" | "/task" => match arg {
            None => Some(TuiAction::ListTasksAndSubAgents),
            Some(raw) => {
                let (sub, rest) = match raw.split_once(char::is_whitespace) {
                    Some((s, r)) => (s.to_ascii_lowercase(), r.trim()),
                    None => (raw.to_ascii_lowercase(), ""),
                };
                match sub.as_str() {
                    "list" | "ls" => Some(TuiAction::ListTasksAndSubAgents),
                    "kill" | "stop" if !rest.is_empty() => Some(TuiAction::KillTaskOrSubAgent {
                        id: rest.to_string(),
                    }),
                    "read" | "tail" | "logs" if !rest.is_empty() => {
                        Some(TuiAction::ReadBackgroundTask {
                            task_id: rest.to_string(),
                        })
                    }
                    "send" | "msg" | "write" => {
                        if let Some((id, msg)) = rest.split_once(char::is_whitespace)
                            && !msg.trim().is_empty()
                        {
                            Some(TuiAction::SendTaskOrSubAgentInput {
                                id: id.trim().to_string(),
                                input: msg.trim().to_string(),
                            })
                        } else {
                            let usage = match state.locale {
                                TuiLocale::ZhCn => "用法：/tasks send <id> <内容>",
                                TuiLocale::EnUs => "Usage: /tasks send <id> <input>",
                            };
                            state.set_toast(usage, ToastTone::Neutral);
                            Some(TuiAction::None)
                        }
                    }
                    _ => {
                        let usage = match state.locale {
                            TuiLocale::ZhCn => "用法：/tasks [list | read <id> | send <id> <文本> | kill <id>]",
                            TuiLocale::EnUs => "Usage: /tasks [list | read <id> | send <id> <text> | kill <id>]",
                        };
                        state.set_toast(usage, ToastTone::Neutral);
                        Some(TuiAction::None)
                    }
                }
            }
        },
        "/undo" => {
            let scope = match arg.map(|s| s.to_ascii_lowercase()).as_deref() {
                None | Some("all") | Some("both") => RewindScope::CodeAndConversation,
                Some("code") | Some("files") => RewindScope::CodeOnly,
                Some("chat") | Some("conversation") => RewindScope::ConversationOnly,
                _ => RewindScope::CodeAndConversation,
            };
            Some(TuiAction::UndoLastTurn { scope })
        }
        "/steer" => {
            let Some(guidance) = arg else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "用法：/steer <实时纠偏指令>",
                    TuiLocale::EnUs => "Usage: /steer <guidance>",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Some(TuiAction::None);
            };
            state.set_toast(state.locale.toast_steered_mid_turn(), ToastTone::Positive);
            Some(TuiAction::SteerTurn {
                session_id: state.active_session_id.clone(),
                guidance: guidance.to_string(),
                weight: None,
            })
        }
        "/queue" => match arg {
            None => Some(TuiAction::ListQueuedPrompts),
            Some(raw) => {
                let (sub, rest) = match raw.split_once(char::is_whitespace) {
                    Some((s, r)) => (s.to_ascii_lowercase(), r.trim()),
                    None => (raw.to_ascii_lowercase(), ""),
                };
                match sub.as_str() {
                    "list" | "ls" => Some(TuiAction::ListQueuedPrompts),
                    "cancel" | "rm" | "delete" if !rest.is_empty() => {
                        Some(TuiAction::CancelQueuedPrompt {
                            queue_id: QueuedPromptId(rest.to_string()),
                        })
                    }
                    "promote" | "steer" if !rest.is_empty() => {
                        Some(TuiAction::PromoteQueuedToSteer {
                            queue_id: QueuedPromptId(rest.to_string()),
                        })
                    }
                    "edit" => {
                        if let Some((qid, new_txt)) = rest.split_once(char::is_whitespace)
                            && !new_txt.trim().is_empty()
                        {
                            Some(TuiAction::EditQueuedPrompt {
                                queue_id: QueuedPromptId(qid.trim().to_string()),
                                prompt: new_txt.trim().to_string(),
                            })
                        } else {
                            let usage = match state.locale {
                                TuiLocale::ZhCn => "用法：/queue edit <queue_id> <新内容>",
                                TuiLocale::EnUs => "Usage: /queue edit <queue_id> <prompt>",
                            };
                            state.set_toast(usage, ToastTone::Neutral);
                            Some(TuiAction::None)
                        }
                    }
                    "add" if !rest.is_empty() => Some(TuiAction::QueuePrompt {
                        session_id: state.active_session_id.clone(),
                        prompt: rest.to_string(),
                    }),
                    _ => Some(TuiAction::QueuePrompt {
                        session_id: state.active_session_id.clone(),
                        prompt: raw.to_string(),
                    }),
                }
            }
        },
        "/pin" => match arg {
            None => Some(TuiAction::ListAnnotations),
            Some(text) => Some(TuiAction::UpsertAnnotation {
                text: text.to_string(),
                weight: 2.5,
                pinned: true,
                scope: "session".to_string(),
            }),
        },
        "/annotate" | "/ann" => match arg {
            None => Some(TuiAction::ListAnnotations),
            Some(raw) if raw.eq_ignore_ascii_case("list") => Some(TuiAction::ListAnnotations),
            Some(raw) => {
                if let Some((sub, rest)) = raw.split_once(char::is_whitespace)
                    && matches!(sub.to_ascii_lowercase().as_str(), "delete" | "rm" | "unpin")
                    && !rest.trim().is_empty()
                {
                    return Some(TuiAction::DeleteAnnotation {
                        annotation_id: AnnotationId(rest.trim().to_string()),
                    });
                }
                if let Some((weight, text)) = parse_annotation_weight_and_text(raw) {
                    Some(TuiAction::UpsertAnnotation {
                        text,
                        weight,
                        pinned: weight >= 2.0,
                        scope: "session".to_string(),
                    })
                } else {
                    Some(TuiAction::ListAnnotations)
                }
            }
        },
        "/cancel" | "/interrupt" | "/stop" => {
            state.set_toast(state.locale.toast_interrupting_turn(), ToastTone::Neutral);
            Some(TuiAction::CancelTurn {
                session_id: state.active_session_id.clone(),
                reason: Some("slash_cancel_command".to_string()),
            })
        }
        "/rwi-stop" => {
            state.rwi_active = false;
            state.rwi_hud_active = false;
            state.rwi_active_leases.clear();
            state.set_toast(state.locale.toast_rwi_emergency_stop(), ToastTone::Danger);
            Some(TuiAction::RwiEmergencyStop)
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

fn derive_tui_project_and_workspace(state: &TuiState) -> (ProjectId, Option<std::path::PathBuf>) {
    let (pid, display) = crate::commands::run::derive_project_id(Some(&state.workspace_root));
    (pid, Some(std::path::PathBuf::from(display)))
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
    let (project_id, workspace_root) = derive_tui_project_and_workspace(state);
    let resp = client
        .request(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id,
            title: clean_title,
            workspace_root,
            permission_mode: None,
        })
        .await?;
    let created_sid = match &resp {
        ServerResponse::SessionCreated { summary } => summary.session_id.clone(),
        ServerResponse::Error { code, message } => {
            let err = TransportError::ServerError {
                code: code.clone(),
                message: message.clone(),
            };
            state.apply_server_response(resp);
            return Err(err);
        }
        other => {
            return Err(TransportError::UnexpectedResponse(format!(
                "expected SessionCreated, got {other:?}"
            )));
        }
    };
    state.apply_server_response(resp);
    let att = client
        .request(ClientRequest::AttachSession {
            session_id: created_sid.clone(),
            cursor: AttachCursor::default(),
        })
        .await?;
    state.apply_server_response(att);
    refresh_timeline_meta(client, state, &created_sid).await?;
    Ok(created_sid)
}

async fn refresh_timeline_meta(
    client: &NexusClient,
    state: &mut TuiState,
    session_id: &SessionId,
) -> Result<(), TransportError> {
    let response = client
        .request(ClientRequest::GetSessionTimelineMeta {
            session_id: session_id.clone(),
            after_ledger_seq: 0,
        })
        .await?;
    state.apply_server_response(response);
    Ok(())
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
            let (project_id, workspace_root) = derive_tui_project_and_workspace(state);
            let resp = client
                .request(ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id,
                    title,
                    workspace_root,
                    permission_mode: None,
                })
                .await?;
            state.apply_server_response(resp);
            if let Some(sid) = state.active_session_id.clone() {
                let att = client
                    .request(ClientRequest::AttachSession {
                        session_id: sid.clone(),
                        cursor: AttachCursor::default(),
                    })
                    .await?;
                state.apply_server_response(att);
                refresh_timeline_meta(client, state, &sid).await?;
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
                    session_id: sid.clone(),
                    cursor,
                })
                .await?;
            state.apply_server_response(resp);
            refresh_timeline_meta(client, state, &sid).await?;
        }
        TuiAction::ForkActiveSession { title } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::ForkSession {
                    command_id: CommandId::new(),
                    parent_session_id: sid,
                    at_ledger_seq: None,
                    title,
                    target_project_id: None,
                    target_section_id: None,
                })
                .await?;
            state.apply_server_response(resp);
            if let Some(new_sid) = state.active_session_id.clone() {
                let att = client
                    .request(ClientRequest::AttachSession {
                        session_id: new_sid.clone(),
                        cursor: AttachCursor::default(),
                    })
                    .await?;
                state.apply_server_response(att);
                refresh_timeline_meta(client, state, &new_sid).await?;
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
            state.ctrl_c_interrupt_pending = false;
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
        TuiAction::CancelTurn { session_id, reason } => {
            let Some(sid) = session_id.or_else(|| state.active_session_id.clone()) else {
                return Ok(());
            };
            let resp = client
                .request(ClientRequest::CancelTurn {
                    command_id: CommandId::new(),
                    session_id: sid,
                    reason,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::SteerTurn {
            session_id,
            guidance,
            weight,
        } => {
            let sid = match session_id {
                Some(s) => s,
                None => ensure_active_session(client, state, &guidance).await?,
            };
            let resp = client
                .request(ClientRequest::SteerTurn {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    guidance: guidance.clone(),
                    weight,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::QueuePrompt { session_id, prompt } => {
            let sid = match session_id {
                Some(s) => s,
                None => ensure_active_session(client, state, &prompt).await?,
            };
            let resp = client
                .request(ClientRequest::QueuePrompt {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    prompt,
                    attachments: Vec::new(),
                })
                .await?;
            state.apply_server_response(resp);
            if let Ok(qlist @ ServerResponse::QueuedPromptList { .. }) = client
                .request(ClientRequest::ListQueuedPrompts { session_id: sid })
                .await
            {
                state.apply_server_response(qlist);
            }
        }
        TuiAction::ListQueuedPrompts => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::ListQueuedPrompts { session_id: sid })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::EditQueuedPrompt { queue_id, prompt } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::EditQueuedPrompt {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    queue_id,
                    prompt,
                })
                .await?;
            state.apply_server_response(resp);
            if let Ok(qlist @ ServerResponse::QueuedPromptList { .. }) = client
                .request(ClientRequest::ListQueuedPrompts { session_id: sid })
                .await
            {
                state.apply_server_response(qlist);
            }
        }
        TuiAction::CancelQueuedPrompt { queue_id } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::CancelQueuedPrompt {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    queue_id,
                })
                .await?;
            state.apply_server_response(resp);
            if let Ok(qlist @ ServerResponse::QueuedPromptList { .. }) = client
                .request(ClientRequest::ListQueuedPrompts { session_id: sid })
                .await
            {
                state.apply_server_response(qlist);
            }
        }
        TuiAction::PromoteQueuedToSteer { queue_id } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::PromoteQueuedToSteer {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    queue_id,
                })
                .await?;
            state.apply_server_response(resp);
            if let Ok(qlist @ ServerResponse::QueuedPromptList { .. }) = client
                .request(ClientRequest::ListQueuedPrompts { session_id: sid })
                .await
            {
                state.apply_server_response(qlist);
            }
        }
        TuiAction::AskSideQuestion { question } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::AskSideQuestion {
                    command_id: CommandId::new(),
                    session_id: sid,
                    question,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::CompactSession { focus_instructions } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::CompactSession {
                    command_id: CommandId::new(),
                    session_id: sid,
                    focus_instructions,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::GetContextBudget => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::GetContextBudget { session_id: sid })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::GetSessionCost => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::GetSessionCost { session_id: sid })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::ListAvailableModels { force_refresh } => {
            let resp = client.request(ClientRequest::ListAvailableModels { force_refresh }).await?;
            state.apply_server_response(resp);
        }
        TuiAction::SwitchSessionModel {
            model_id,
            reasoning_effort,
        } => {
            if let Some(sid) = state.active_session_id.clone() {
                let resp = client
                    .request(ClientRequest::SwitchSessionModel {
                        command_id: CommandId::new(),
                        session_id: sid,
                        model_id: model_id.clone(),
                        reasoning_effort,
                    })
                    .await?;
                if !matches!(&resp, ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK")
                {
                    state.apply_server_response(resp);
                }
            }
            persist_config_ops(
                client,
                state,
                vec![ConfigPatchOp::Set {
                    path: vec!["routing".into(), "session_primary".into()],
                    value: serde_json::json!(model_id),
                }],
            )
            .await?;
        }
        TuiAction::EnterOrInspectPlan => {
            let sid = ensure_active_session(client, state, "Plan Session").await?;
            let mode_resp = client
                .request(ClientRequest::SetSessionPermissionMode {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    mode: PermissionMode::Plan,
                })
                .await?;
            state.apply_server_response(mode_resp);
            let plan_resp = client
                .request(ClientRequest::GetSessionPlan { session_id: sid })
                .await?;
            state.apply_server_response(plan_resp);
        }
        TuiAction::GetSessionPlan => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::GetSessionPlan { session_id: sid })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::ApprovePlan { target_mode } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let mut plan_id = state
                .active_view()
                .and_then(|v| v.active_plan.as_ref().map(|p| p.plan_id.clone()));
            if plan_id.is_none()
                && let Ok(resp @ ServerResponse::SessionPlanReport { .. }) = client
                    .request(ClientRequest::GetSessionPlan {
                        session_id: sid.clone(),
                    })
                    .await
            {
                if let ServerResponse::SessionPlanReport {
                    plan: Some(ref p), ..
                } = resp
                {
                    plan_id = Some(p.plan_id.clone());
                }
                state.apply_server_response(resp);
            }
            let Some(pid) = plan_id else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "当前会话暂无待审批的结构化方案",
                    TuiLocale::EnUs => "No pending plan draft to approve in current session",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Ok(());
            };
            let resp = client
                .request(ClientRequest::ApprovePlan {
                    command_id: CommandId::new(),
                    session_id: sid,
                    plan_id: pid,
                    target_mode,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::RejectPlan { feedback } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let mut plan_id = state
                .active_view()
                .and_then(|v| v.active_plan.as_ref().map(|p| p.plan_id.clone()));
            if plan_id.is_none()
                && let Ok(ServerResponse::SessionPlanReport {
                    plan: Some(p), ..
                }) = client
                    .request(ClientRequest::GetSessionPlan {
                        session_id: sid.clone(),
                    })
                    .await
            {
                plan_id = Some(p.plan_id);
            }
            let Some(pid) = plan_id else {
                let msg = match state.locale {
                    TuiLocale::ZhCn => "当前会话暂无可退回的方案草案",
                    TuiLocale::EnUs => "No plan draft to reject in current session",
                };
                state.set_toast(msg, ToastTone::Neutral);
                return Ok(());
            };
            let resp = client
                .request(ClientRequest::RejectPlan {
                    command_id: CommandId::new(),
                    session_id: sid,
                    plan_id: pid,
                    feedback,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::StartGoalLoop {
            objective,
            verification_command,
            max_iterations,
        } => {
            let sid = ensure_active_session(client, state, &objective).await?;
            let resp = client
                .request(ClientRequest::SetSessionGoal {
                    command_id: CommandId::new(),
                    session_id: sid,
                    objective,
                    verification_command,
                    max_iterations,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::StopGoalLoop => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::StopSessionGoal {
                    command_id: CommandId::new(),
                    session_id: sid,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::ListSkills => {
            let resp = client.request(ClientRequest::ListSkills).await?;
            state.apply_server_response(resp);
        }
        TuiAction::InvokeSkill {
            skill_id,
            arguments,
        } => {
            let sid = ensure_active_session(client, state, &format!("Skill: {skill_id}")).await?;
            let resp = client
                .request(ClientRequest::InvokeSkill {
                    command_id: CommandId::new(),
                    session_id: sid,
                    skill_id,
                    arguments,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::ListTasksAndSubAgents => {
            let active_sid = state.active_session_id.clone();
            let bg_resp = client
                .request(ClientRequest::ListBackgroundTasks {
                    session_id: active_sid.clone(),
                })
                .await?;
            let sub_resp = client
                .request(ClientRequest::ListSubAgents {
                    parent_session_id: active_sid,
                })
                .await?;
            state.apply_tasks_and_subagents_responses(bg_resp, sub_resp);
        }
        TuiAction::ReadBackgroundTask { task_id } => {
            let resp = client
                .request(ClientRequest::ReadBackgroundTask {
                    task_id,
                    tail_lines: Some(40),
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::SendTaskOrSubAgentInput { id, input } => {
            let resp = if id.starts_with("sub_") {
                client
                    .request(ClientRequest::MessageSubAgent {
                        command_id: CommandId::new(),
                        run_id: SubAgentRunId(id),
                        message: input,
                    })
                    .await?
            } else {
                client
                    .request(ClientRequest::SendBackgroundTaskInput {
                        command_id: CommandId::new(),
                        task_id: id,
                        input,
                    })
                    .await?
            };
            state.apply_server_response(resp);
        }
        TuiAction::KillTaskOrSubAgent { id } => {
            let resp = if id.starts_with("sub_") {
                client
                    .request(ClientRequest::KillSubAgent {
                        command_id: CommandId::new(),
                        run_id: SubAgentRunId(id.clone()),
                    })
                    .await?
            } else {
                client
                    .request(ClientRequest::KillBackgroundTask {
                        command_id: CommandId::new(),
                        task_id: id.clone(),
                    })
                    .await?
            };
            if matches!(resp, ServerResponse::CommandApplied { .. }) {
                let msg = match state.locale {
                    TuiLocale::ZhCn => format!("✓ 已终止后台任务 `{id}`"),
                    TuiLocale::EnUs => format!("✓ Terminated task `{id}`"),
                };
                state.set_toast(msg, ToastTone::Positive);
            }
            state.apply_server_response(resp);
        }
        TuiAction::UndoLastTurn { scope } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::UndoLastTurn {
                    command_id: CommandId::new(),
                    session_id: sid,
                    target_ledger_seq: None,
                    scope,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::UpsertAnnotation {
            text,
            weight,
            pinned,
            scope,
        } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::UpsertAnnotation {
                    command_id: CommandId::new(),
                    session_id: sid,
                    annotation_id: None,
                    text,
                    weight,
                    pinned,
                    scope,
                })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::DeleteAnnotation { annotation_id } => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::DeleteAnnotation {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    annotation_id,
                })
                .await?;
            state.apply_server_response(resp);
            if let Ok(alist @ ServerResponse::AnnotationList { .. }) = client
                .request(ClientRequest::ListAnnotations { session_id: sid })
                .await
            {
                state.apply_server_response(alist);
            }
        }
        TuiAction::ListAnnotations => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let resp = client
                .request(ClientRequest::ListAnnotations { session_id: sid })
                .await?;
            state.apply_server_response(resp);
        }
        TuiAction::RwiEmergencyStop => {
            let resp = client
                .request(ClientRequest::ComputerUseEmergencyStop {
                    command_id: CommandId::new(),
                    reason: "tui_ctrl_x_emergency_stop".to_string(),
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
        TuiAction::TogglePtyDrawer => {
            if state.show_pty_drawer && state.active_pty_id().is_none() && !client.is_loopback() {
                let sid = ensure_active_session(client, state, "Session").await?;
                match client.spawn_session_pty(sid.clone()).await {
                    Ok(pty_id) => {
                        state.set_active_pty_id(&sid, Some(pty_id));
                        let (rows, cols) = state.pty_dims;
                        let _ = client.resize_session_pty(sid, pty_id, rows, cols).await;
                    }
                    Err(err) => {
                        state.set_toast(format!("PTY spawn failed: {err}"), ToastTone::Danger);
                    }
                }
            }
        }
        TuiAction::ResizeSessionPty { rows, cols } => {
            if !client.is_loopback()
                && let (Some(sid), Some(pty_id)) =
                    (state.active_session_id.clone(), state.active_pty_id())
            {
                let _ = client.resize_session_pty(sid, pty_id, rows, cols).await;
            }
        }
        TuiAction::SendPtyInput(bytes) => {
            let sid = ensure_active_session(client, state, "Session").await?;
            let pty_id = match state.active_pty_id() {
                Some(id) => id,
                None if !client.is_loopback() => {
                    let spawned = client.spawn_session_pty(sid.clone()).await?;
                    state.set_active_pty_id(&sid, Some(spawned));
                    let (rows, cols) = state.pty_dims;
                    let _ = client
                        .resize_session_pty(sid.clone(), spawned, rows, cols)
                        .await;
                    spawned
                }
                None => 1,
            };
            client.write_session_pty(sid, pty_id, bytes).await?;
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
/// Queries cursor position (`\x1b[6n`) ONCE during construction BEFORE `crossterm::EventStream`
/// starts, and serves cached/tracked cursor position afterwards so it NEVER races `EventStream`
/// on `STDIN_FILENO`!
struct PrimaryInlineBackend {
    inner: CrosstermBackend<Stdout>,
    cached_cursor: Position,
}

impl PrimaryInlineBackend {
    fn new(stdout: Stdout) -> Self {
        let initial_cursor = Self::query_initial_cursor_once().unwrap_or(Position::new(0, 0));
        Self {
            inner: CrosstermBackend::new(stdout),
            cached_cursor: initial_cursor,
        }
    }

    fn query_initial_cursor_once() -> io::Result<Position> {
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
        Ok(self.cached_cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let pos = position.into();
        self.cached_cursor = pos;
        self.inner.set_cursor_position(pos)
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

fn supports_kitty_keyboard_protocol() -> bool {
    if std::env::var_os("KITTY_WINDOW_ID").is_some() {
        return true;
    }
    let term_program = std::env::var("TERM_PROGRAM")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let term = std::env::var("TERM")
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        term_program.as_str(),
        "ghostty" | "wezterm" | "iterm.app" | "rio" | "alacritty" | "kitty"
    ) || term.contains("kitty")
        || term.contains("ghostty")
}

fn restore_terminal_surface() {
    if TERMINAL_RAW_ACTIVE.swap(false, Ordering::AcqRel) {
        let mut stdout = io::stdout();
        let _ = stdout.write_all(CSI_SYNC_END);
        if KITTY_KBD_ACTIVE.swap(false, Ordering::AcqRel) {
            let _ = stdout.write_all(KITTY_KBD_POP);
        }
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

        if supports_kitty_keyboard_protocol() {
            let _ = stdout.write_all(KITTY_KBD_PUSH);
            KITTY_KBD_ACTIVE.store(true, Ordering::Release);
        } else {
            KITTY_KBD_ACTIVE.store(false, Ordering::Release);
        }
        let _ = stdout.write_all(BRACKETED_PASTE_ENABLE);
        if !fullscreen {
            let _ = stdout.write_all(OSC_133_PROMPT_READY);
        }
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

        const KEEP_LIVE_TAIL: usize = 6;
        let mut batches_to_insert: Vec<(usize, Vec<ratatui::text::Line<'static>>)> = Vec::new();
        let active_sid = state.active_session_id.clone();

        if let Some(sid) = active_sid.as_ref()
            && let Some(view) = state.views.get(sid)
        {
            let tail_end = view.messages.len().saturating_sub(KEEP_LIVE_TAIL);
            // Keep the latest user turn renderable so Ctrl+O can re-render its tool
            // traces instead of freezing their prior disclosure into terminal scrollback.
            let current_turn_start = view
                .messages
                .iter()
                .rposition(|entry| matches!(entry, state::TranscriptEntry::UserPrompt(_)))
                .unwrap_or(view.messages.len());
            let target_end = tail_end.min(current_turn_start);
            let mut cursor = view.flushed_scrollback_count;
            while cursor < target_end {
                if !view.messages[cursor].is_finalized_for_scrollback() {
                    break;
                }
                let mut rendered = render_transcript_entry_lines(state, view, cursor, max_w, pal);
                rendered.push(ratatui::text::Line::from(""));
                cursor += 1;
                batches_to_insert.push((cursor, rendered));
            }
        }

        // Chunk each entry to `<= viewport_height` so Ratatui's `insert_before` never silently
        // truncates tall assistant responses or diff blocks, and advance `flushed_scrollback_count`
        // ONLY after each entry is successfully committed to scrollback.
        let max_chunk_h = (sz.height as usize).max(1);
        for (next_flushed, lines) in batches_to_insert {
            for chunk in lines.chunks(max_chunk_h) {
                let owned: Vec<ratatui::text::Line<'static>> = chunk.to_vec();
                let h = (owned.len().min(u16::MAX as usize) as u16).max(1);
                self.terminal.insert_before(h, |buf| {
                    let area = Rect::new(
                        buf.area.x + 1,
                        buf.area.y,
                        buf.area.width.saturating_sub(2),
                        buf.area.height,
                    );
                    ratatui::widgets::Paragraph::new(owned).render(area, buf);
                })?;
            }
            if let Some(sid) = active_sid.as_ref()
                && let Some(v_mut) = state.views.get_mut(sid)
            {
                v_mut.flushed_scrollback_count = next_flushed;
            }
        }
        state.enforce_memory_bounds();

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
            refresh_timeline_meta(client, &mut state, &seeded_sid).await?;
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
                    session_id: sid.clone(),
                    cursor: AttachCursor::default(),
                })
                .await?;
            state.apply_server_response(att);
            refresh_timeline_meta(client, &mut state, &sid).await?;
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
    let (bg_tx, mut bg_rx) = tokio::sync::mpsc::channel::<Result<ServerResponse, String>>(32);
    let mut dirty = true;

    #[cfg(unix)]
    let mut sig_term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    #[cfg(unix)]
    let mut sig_hup =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()).ok();
    #[cfg(unix)]
    let mut sig_quit =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::quit()).ok();

    loop {
        if dirty {
            guard.synchronized_draw(&mut state)?;
            dirty = false;
        }
        if state.should_quit {
            break;
        }

        #[cfg(unix)]
        let term_fut = async {
            match sig_term.as_mut() {
                Some(s) => s.recv().await,
                None => std::future::pending().await,
            }
        };
        #[cfg(unix)]
        let hup_fut = async {
            match sig_hup.as_mut() {
                Some(s) => s.recv().await,
                None => std::future::pending().await,
            }
        };
        #[cfg(unix)]
        let quit_fut = async {
            match sig_quit.as_mut() {
                Some(s) => s.recv().await,
                None => std::future::pending().await,
            }
        };
        #[cfg(not(unix))]
        let term_fut = std::future::pending::<Option<()>>();
        #[cfg(not(unix))]
        let hup_fut = std::future::pending::<Option<()>>();
        #[cfg(not(unix))]
        let quit_fut = std::future::pending::<Option<()>>();

        tokio::select! {
            _ = term_fut => {
                break;
            }
            _ = hup_fut => {
                break;
            }
            _ = quit_fut => {
                break;
            }
            Some(bg_res) = bg_rx.recv() => {
                match bg_res {
                    Ok(resp) => state.apply_server_response(resp),
                    Err(msg) => state.set_toast(msg, ToastTone::Danger),
                }
                dirty = true;
            }
            maybe_ev = events.next() => {
                dirty = true;
                match maybe_ev {
                    Some(Ok(Event::Key(key))) => {
                        let prev_drawers = (state.show_diff_drawer, state.show_pty_drawer);
                        let action = handle_key_event(&mut state, key);
                        if matches!(action, TuiAction::Quit) {
                            break;
                        }
                        if matches!(action, TuiAction::SubmitPrompt(_)) && !fullscreen {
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
                            if state.show_pty_drawer {
                                let _ = dispatch_tui_action(
                                    client,
                                    &mut state,
                                    TuiAction::ResizeSessionPty {
                                        rows: pty_r,
                                        cols: pty_c,
                                    },
                                )
                                .await;
                            }
                        }
                        if !try_spawn_background_tui_action(client, &mut state, &action, &bg_tx)
                            && let Err(err) = dispatch_tui_action(client, &mut state, action).await
                        {
                            state.set_toast(format!("RPC error: {err}"), ToastTone::Danger);
                        }
                        while let Ok(item) = stream_rx.try_recv() {
                            state.apply_stream_item(item);
                        }
                    }
                    Some(Ok(Event::Paste(pasted))) => {
                        let action = handle_paste_event(&mut state, &pasted);
                        if let Err(err) = dispatch_tui_action(client, &mut state, action).await {
                            state.set_toast(format!("RPC error: {err}"), ToastTone::Danger);
                        }
                    }
                    Some(Ok(Event::Resize(w, h))) => {
                        let (pty_r, pty_c) = compute_pty_inner_size_with_drawers(
                            Rect::new(0, 0, w, h),
                            state.show_diff_drawer && state.show_pty_drawer,
                        );
                        state.resize_pty_grid(pty_r, pty_c);
                        if state.show_pty_drawer {
                            let _ = dispatch_tui_action(
                                client,
                                &mut state,
                                TuiAction::ResizeSessionPty {
                                    rows: pty_r,
                                    cols: pty_c,
                                },
                            )
                            .await;
                        }
                    }
                    Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            stream_item = stream_rx.recv() => {
                if let Ok(first_item) = stream_item {
                    let mut saw_turn_done = is_terminal_turn_stream_item(&first_item);
                    state.apply_stream_item(first_item);
                    // Drain queued stream deltas in a batch before redrawing to avoid redraw storms.
                    let mut batch_count = 0usize;
                    while batch_count < 64
                        && let Ok(next_item) = stream_rx.try_recv()
                    {
                        saw_turn_done |= is_terminal_turn_stream_item(&next_item);
                        state.apply_stream_item(next_item);
                        batch_count += 1;
                    }
                    if saw_turn_done && !fullscreen {
                        let mut out = io::stdout();
                        let _ = out.write_all(OSC_133_COMMAND_DONE);
                        let _ = out.flush();
                    }
                    dirty = true;
                }
            }
            _ = tick.tick() => {
                let had_toast = state.toast.is_some();
                let had_guards = state.modal_guard_ticks > 0 || state.post_modal_guard_ticks > 0;
                state.tick();
                if state.is_active_session_running() || had_toast || had_guards {
                    dirty = true;
                }
            }
        }
    }

    Ok(())
}

fn is_terminal_turn_stream_item(item: &crate::transport::ClientStreamItem) -> bool {
    matches!(
        item,
        crate::transport::ClientStreamItem::Semantic(ev)
            if matches!(
                ev.payload,
                nexus_protocol::SemanticEventPayload::TurnCompleted { .. }
                    | nexus_protocol::SemanticEventPayload::TurnFailed { .. }
                    | nexus_protocol::SemanticEventPayload::TurnCancelled { .. }
            )
    )
}

/// Offloads slow LLM/network TUI RPCs (`/btw`, `/compact`, `/web`, `/rag`, `/models --refresh`,
/// `/skill`) to a background task so the interactive event loop never freezes or exits on timeout.
fn try_spawn_background_tui_action(
    client: &NexusClient,
    state: &mut TuiState,
    action: &TuiAction,
    bg_tx: &tokio::sync::mpsc::Sender<Result<ServerResponse, String>>,
) -> bool {
    let req = match action {
        TuiAction::AskSideQuestion { question } => {
            let Some(sid) = state.active_session_id.clone() else {
                return false;
            };
            state.set_toast(
                match state.locale {
                    TuiLocale::ZhCn => "正在后台请求 /btw…",
                    TuiLocale::EnUs => "Running /btw in background…",
                },
                ToastTone::Neutral,
            );
            ClientRequest::AskSideQuestion {
                command_id: CommandId::new(),
                session_id: sid,
                question: question.clone(),
            }
        }
        TuiAction::CompactSession { focus_instructions } => {
            let Some(sid) = state.active_session_id.clone() else {
                return false;
            };
            state.set_toast(
                match state.locale {
                    TuiLocale::ZhCn => "正在后台压缩会话上下文…",
                    TuiLocale::EnUs => "Compacting session context in background…",
                },
                ToastTone::Neutral,
            );
            ClientRequest::CompactSession {
                command_id: CommandId::new(),
                session_id: sid,
                focus_instructions: focus_instructions.clone(),
            }
        }
        TuiAction::ListAvailableModels { force_refresh: true } => {
            state.set_toast(
                match state.locale {
                    TuiLocale::ZhCn => "正在刷新模型目录…",
                    TuiLocale::EnUs => "Refreshing model catalog…",
                },
                ToastTone::Neutral,
            );
            ClientRequest::ListAvailableModels { force_refresh: true }
        }
        TuiAction::QueryRag(query) => ClientRequest::RagQuery {
            query: query.clone(),
            top_k: 5,
            project_id: None,
        },
        TuiAction::QueryWeb(query) => ClientRequest::WebSearch {
            query: query.clone(),
            limit: 5,
        },
        TuiAction::InvokeSkill {
            skill_id,
            arguments,
        } => {
            let Some(sid) = state.active_session_id.clone() else {
                return false;
            };
            ClientRequest::InvokeSkill {
                command_id: CommandId::new(),
                session_id: sid,
                skill_id: skill_id.clone(),
                arguments: arguments.clone(),
            }
        }
        _ => return false,
    };

    let bg_client = client.clone();
    let tx = bg_tx.clone();
    tokio::spawn(async move {
        let res = bg_client
            .request(req)
            .await
            .map_err(|e| format!("Background RPC failed: {e}"));
        let _ = tx.send(res).await;
    });
    true
}

#[cfg(test)]
mod tests {
    use super::{TuiAction, TuiState, try_handle_local_slash_command};
    use nexus_types::SessionId;

    #[test]
    fn btw_is_only_a_side_question_and_note_is_only_a_weighted_steer() {
        let mut state = TuiState::new();
        state.active_session_id = Some(SessionId("ses_btw".into()));
        assert!(matches!(
            try_handle_local_slash_command(&mut state, "/btw keep the API concise"),
            Some(TuiAction::AskSideQuestion { question })
                if question == "keep the API concise"
        ));
        state.locale = super::TuiLocale::ZhCn;
        assert!(matches!(
            try_handle_local_slash_command(&mut state, "/note check the error path"),
            Some(TuiAction::SteerTurn {
                session_id: Some(session_id),
                guidance,
                weight: Some(1.8),
            }) if session_id == SessionId("ses_btw".into())
                && guidance == "[用户划词批注] 针对当前会话的批注：check the error path"
        ));
        state.locale = super::TuiLocale::EnUs;
        assert!(matches!(
            try_handle_local_slash_command(&mut state, "/note check the error path"),
            Some(TuiAction::SteerTurn {
                session_id: Some(session_id),
                guidance,
                weight: Some(1.8),
            }) if session_id == SessionId("ses_btw".into())
                && guidance == "[User Annotation] Session note: check the error path"
        ));
    }
}

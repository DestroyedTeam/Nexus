//! `pi` / `omp` / Claude-Code-grade borderless inline Ratatui renderer:
//! - ZERO 4-sided ASCII/Unicode box borders (`┌┐└┘╭╮╰╯╔╗╚╝`) anywhere in transcript, composer, or cards!
//! - User turn: full-width TrueColor surface (`#262834` dark / `#eceef3` light) + `▎` accent bar + 1-row padding.
//! - Assistant prose: completely borderless CommonMark/GFM Markdown + multi-language syntax-highlighted code blocks.
//! - Structured inline cards for `ToolCallObserved` (`●` + `⎿` + braille spinner), `StagedDiffBatch` (intra-line diff),
//!   `GraphNodeTransition` (`plan → fanout → edit → verify`), `SubAgent` tree (`├─ ◈` / `⎿ ◈`), and `ArtifactPublished`.
//! - Interactive borderless `AskUserQuestion` card, L1 Approval card (`a/s/d`), `@file` & `/` autocomplete menu.
//! - Hairline composer (`─` top & bottom rules ONLY, colored by active `PermissionMode`) + 2-line minimal footer strip.

use nexus_types::{ApprovalRequest, ArtifactKind, GraphNodeStatus, SessionStatus, ToolCallStatus};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::transport::ConnectionStatus;
use super::autocomplete::AutocompletePopup;
use super::diff_highlight::render_compact_diff_localized;
use super::markdown::render_markdown_prose;
use super::state::{
    ActiveQuestionCard, DrawerSlot, PaneFocus, SessionViewProjection, ToastTone, TranscriptEntry,
    TuiState, format_period_time_ms, format_session_relative_time_ms, now_ms, tool_call_is_failed,
};
use super::text_width::{
    compute_input_viewport, compute_multiline_input_viewport, display_width, sanitize_single_line,
    truncate_to_cols, wrap_lines_cjk,
};
use super::theme::TuiPalette;

/// Computes the exact inner `(rows, cols)` of the `Pty` drawer for a given root terminal `Rect`
/// when opened in its standard single-drawer layout.
pub fn compute_pty_inner_size(root: Rect) -> (u16, u16) {
    compute_pty_inner_size_with_drawers(root, false)
}

/// Computes the exact inner `(rows, cols)` of the `Pty` drawer accounting for whether the Diff
/// drawer is simultaneously open alongside PTY on wide terminals.
pub fn compute_pty_inner_size_with_drawers(root: Rect, both_drawers_open: bool) -> (u16, u16) {
    if root.width < 12 || root.height < 6 {
        return (2, 8);
    }
    let footer_h = if root.height >= 10 { 2 } else { 1 };
    let body = Rect::new(
        root.x,
        root.y + 1,
        root.width,
        root.height.saturating_sub(1 + footer_h),
    );
    let pty_rect = if body.width >= 96 && body.height >= 6 {
        let right = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .split(body)[1];
        if both_drawers_open && right.height >= 8 {
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(right)[1]
        } else {
            right
        }
    } else if body.height >= 12 {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
            .split(body)[1]
    } else {
        let input_h = if body.height >= 6 { 3 } else { 1 };
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(2), Constraint::Length(input_h)])
            .split(body)[0]
    };
    (
        pty_rect.height.saturating_sub(2).max(2),
        pty_rect.width.saturating_sub(2).max(8),
    )
}

pub fn render_tui(frame: &mut Frame<'_>, state: &TuiState) {
    let pal = state.active_palette();
    render_tui_with_palette(frame, state, pal);
}

pub fn render_tui_with_palette(frame: &mut Frame<'_>, state: &TuiState, pal: TuiPalette) {
    let root = frame.area();

    if !pal.no_color && pal.canvas_bg != Color::Reset {
        let canvas =
            Block::default().style(Style::default().bg(pal.canvas_bg).fg(pal.text_primary));
        frame.render_widget(canvas, root);
    }

    if root.width < 12 || root.height < 5 {
        let tiny = Paragraph::new(truncate_to_cols(
            state.locale.tiny_viewport_notice(),
            root.width as usize,
            "",
        ))
        .style(Style::default().fg(pal.focus_border));
        frame.render_widget(tiny, root);
        return;
    }

    let footer_h: u16 = if root.height >= 9 { 2 } else { 1 };
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(footer_h),
        ])
        .split(root);

    render_top_bar(frame, vertical[0], state, pal);
    render_workspace_center(frame, vertical[1], state, pal);
    render_footer_strip(frame, vertical[2], state, pal);

    if let Some(approval) = &state.active_approval {
        render_l1_approval_card(frame, root, state, approval, pal);
    } else if state.show_session_modal {
        render_session_switcher_card(frame, root, state, pal);
    } else if state.show_help {
        render_keymap_help_card(frame, root, state, pal);
    }
}

fn render_top_bar(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let max_cols = area.width as usize;
    let loc = state.locale;

    let (conn_badge, conn_color) = connection_badge_and_color(&state.connection, loc, pal);

    let brand_txt = " NEXUS ";
    let prefix_min_cols = display_width(brand_txt) + 1 + display_width(conn_badge);

    // Priority 1 on right: active Toast (`✓ Approved on Nexus.app` is NEVER clipped!)
    let right_budget = max_cols.saturating_sub(prefix_min_cols + 2);
    let rendered_toast = state.toast.as_ref().and_then(|t| {
        if right_budget < 6 {
            None
        } else {
            let txt = truncate_to_cols(&t.message, right_budget.min(52), "…");
            Some((txt, t.tone))
        }
    });

    let right_hints = if rendered_toast.is_none() {
        let full = loc.header_right_hints();
        let compact = loc.header_help_compact();
        if right_budget >= display_width(full) + 4 {
            Some(full)
        } else if right_budget >= display_width(compact) + 4 {
            Some(compact)
        } else {
            None
        }
    } else {
        None
    };

    let right_cols = rendered_toast
        .as_ref()
        .map(|(txt, _)| display_width(txt) + 1)
        .or_else(|| right_hints.map(|h| display_width(h) + 1))
        .unwrap_or(0);

    let ses_info = state
        .active_summary()
        .map(|s| s.title.clone())
        .unwrap_or_else(|| "dev.nexus.harness".to_string());

    let mut used_left = prefix_min_cols;
    let mut spans = vec![
        Span::styled(brand_txt, pal.brand_pill()),
        Span::raw(" "),
        Span::styled(
            conn_badge,
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(conn_color).add_modifier(Modifier::BOLD)
            },
        ),
    ];

    let title_budget = max_cols.saturating_sub(used_left + right_cols + 4);
    if title_budget >= 6 {
        let clipped_title = truncate_to_cols(&ses_info, title_budget, "…");
        used_left += 3 + display_width(&clipped_title);
        spans.push(Span::styled(" · ", pal.muted_text()));
        spans.push(Span::styled(clipped_title, pal.secondary_text()));
    }

    if let Some((toast_txt, tone)) = rendered_toast {
        let toast_w = display_width(&toast_txt);
        let pad = max_cols.saturating_sub(used_left + toast_w + 1).max(1);
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled(toast_txt, toast_style(tone, pal)));
    } else if let Some(hints) = right_hints {
        let hw = display_width(hints);
        let pad = max_cols.saturating_sub(used_left + hw + 1).max(1);
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled(hints, pal.muted_text()));
    }

    let mut bar_style = Style::default();
    if !pal.no_color && pal.surface_header_bg != Color::Reset {
        bar_style = bar_style.bg(pal.surface_header_bg);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bar_style), area);
}

fn render_workspace_center(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let any_drawer = state.show_diff_drawer || state.show_pty_drawer;
    if !any_drawer {
        render_conversation_and_composer(frame, area, state, pal);
        return;
    }

    if area.width >= 96 && area.height >= 6 {
        let split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .split(area);
        render_conversation_and_composer(frame, split[0], state, pal);
        if state.show_diff_drawer && state.show_pty_drawer && split[1].height >= 8 {
            let drawers = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(split[1]);
            render_diff_drawer(frame, drawers[0], state, pal);
            render_pty_drawer(frame, drawers[1], state, pal);
        } else if state.show_pty_drawer {
            render_pty_drawer(frame, split[1], state, pal);
        } else {
            render_diff_drawer(frame, split[1], state, pal);
        }
    } else {
        let active_drawer = choose_narrow_drawer(state);
        if area.height >= 12 {
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
                .split(area);
            render_conversation_and_composer(frame, split[0], state, pal);
            frame.render_widget(Clear, split[1]);
            if !pal.no_color && pal.canvas_bg != Color::Reset {
                frame.render_widget(
                    Block::default().style(Style::default().bg(pal.canvas_bg)),
                    split[1],
                );
            }
            match active_drawer {
                DrawerSlot::Diff => render_diff_drawer(frame, split[1], state, pal),
                DrawerSlot::Pty => render_pty_drawer(frame, split[1], state, pal),
            }
        } else {
            let input_h = if area.height >= 6 { 3 } else { 1 };
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(2), Constraint::Length(input_h)])
                .split(area);
            match active_drawer {
                DrawerSlot::Diff => render_diff_drawer(frame, split[0], state, pal),
                DrawerSlot::Pty => render_pty_drawer(frame, split[0], state, pal),
            }
            render_composer_hairline(frame, split[1], state, pal);
        }
    }
}

fn choose_narrow_drawer(state: &TuiState) -> DrawerSlot {
    match (state.show_diff_drawer, state.show_pty_drawer) {
        (true, false) => DrawerSlot::Diff,
        (false, true) => DrawerSlot::Pty,
        _ => match state.focus {
            PaneFocus::Pty => DrawerSlot::Pty,
            PaneFocus::Diff => DrawerSlot::Diff,
            _ => state.last_opened_drawer,
        },
    }
}

fn compute_composer_height(area_h: u16, input: &str) -> u16 {
    if area_h < 6 {
        return 1;
    }
    if area_h < 9 {
        return 3;
    }
    let logical_lines = input.split('\n').count().clamp(1, 5) as u16;
    let desired = (logical_lines + 2).clamp(3, 7);
    desired.min(area_h.saturating_sub(3).max(3))
}

fn is_read_only_tool(name: &str) -> bool {
    matches!(name.rsplit("__").next().unwrap_or(name), "fs_read" | "grep" | "glob" | "code_intel" | "git_status")
}

/// Maps wire-level tool identifiers to short, localized labels suitable for the transcript.
pub(crate) fn localized_tool_display_name(
    tool_name: &str,
    locale: super::i18n::TuiLocale,
) -> String {
    let bare = tool_name.rsplit("__").next().unwrap_or(tool_name);
    let label = match (locale, tool_name, bare) {
        (super::i18n::TuiLocale::ZhCn, "mcp__nexus-computer-use__computer_use_call", _) => "电脑操作",
        (super::i18n::TuiLocale::EnUs, "mcp__nexus-computer-use__computer_use_call", _) => "Computer Use",
        (super::i18n::TuiLocale::ZhCn, "mcp__nexus-computer-use__computer_use_describe", _) => "电脑操作说明",
        (super::i18n::TuiLocale::EnUs, "mcp__nexus-computer-use__computer_use_describe", _) => "Computer Use details",
        (super::i18n::TuiLocale::ZhCn, _, "fs_read") => "读取文件",
        (super::i18n::TuiLocale::EnUs, _, "fs_read") => "Read file",
        (super::i18n::TuiLocale::ZhCn, _, "fs_write") => "写入文件",
        (super::i18n::TuiLocale::EnUs, _, "fs_write") => "Write file",
        (super::i18n::TuiLocale::ZhCn, _, "fs_edit_cas") => "CAS 编辑文件",
        (super::i18n::TuiLocale::EnUs, _, "fs_edit_cas") => "CAS file edit",
        (super::i18n::TuiLocale::ZhCn, _, "grep") => "搜索文本",
        (super::i18n::TuiLocale::EnUs, _, "grep") => "Search text",
        (super::i18n::TuiLocale::ZhCn, _, "glob") => "匹配文件",
        (super::i18n::TuiLocale::EnUs, _, "glob") => "Find files",
        (super::i18n::TuiLocale::ZhCn, _, "pty_exec") => "执行终端命令",
        (super::i18n::TuiLocale::EnUs, _, "pty_exec") => "Run terminal command",
        (super::i18n::TuiLocale::ZhCn, _, "pty_poll") => "读取终端输出",
        (super::i18n::TuiLocale::EnUs, _, "pty_poll") => "Poll terminal",
        (super::i18n::TuiLocale::ZhCn, _, "process_list") => "查看进程",
        (super::i18n::TuiLocale::EnUs, _, "process_list") => "List processes",
        (super::i18n::TuiLocale::ZhCn, _, "ask_user_question") => "请求澄清",
        (super::i18n::TuiLocale::EnUs, _, "ask_user_question") => "Ask user",
        (super::i18n::TuiLocale::ZhCn, _, "todo_write") => "更新任务清单",
        (super::i18n::TuiLocale::EnUs, _, "todo_write") => "Update task list",
        (super::i18n::TuiLocale::ZhCn, _, "propose_plan") => "提出执行方案",
        (super::i18n::TuiLocale::EnUs, _, "propose_plan") => "Propose plan",
        (super::i18n::TuiLocale::ZhCn, _, "computer_discover") => "发现设备",
        (super::i18n::TuiLocale::EnUs, _, "computer_discover") => "Discover computer",
        (super::i18n::TuiLocale::ZhCn, _, "computer_observe") => "观察屏幕",
        (super::i18n::TuiLocale::EnUs, _, "computer_observe") => "Observe screen",
        _ => return humanize_tool_name(bare),
    };
    label.to_string()
}

fn humanize_tool_name(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn read_tool_target(trace: &nexus_types::ToolCallTrace) -> String {
    let args = trace.arguments_preview.as_deref().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
    let raw = args.as_ref().and_then(|v| v.get("path").or_else(|| v.get("root")).or_else(|| v.get("pattern"))).and_then(serde_json::Value::as_str).unwrap_or("");
    std::path::Path::new(raw).file_name().and_then(|s| s.to_str()).unwrap_or(raw).to_string()
}

fn render_conversation_and_composer(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let composer_h = compute_composer_height(area.height, &state.input);
    let remaining_above = area.height.saturating_sub(composer_h);

    // Optional interactive `AskUserQuestion` card or `@file` / `/` autocomplete popup right above composer!
    let question_h = if let Some(qcard) = &state.active_question {
        desired_question_card_height(qcard, remaining_above)
    } else {
        0
    };

    let autocomplete = if question_h == 0 {
        state.current_autocomplete()
    } else {
        None
    };
    let popup_h = if let Some(pop) = &autocomplete {
        let rows = (pop.items.len().min(7) + 1) as u16;
        if remaining_above >= rows + 2 {
            rows
        } else {
            remaining_above.saturating_sub(2)
        }
    } else {
        0
    };

    let middle_h = question_h.max(popup_h);
    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),
            Constraint::Length(middle_h),
            Constraint::Length(composer_h),
        ])
        .split(area);

    render_transcript_surface(frame, split[0], state, pal);
    if question_h > 0
        && middle_h > 0
        && let Some(qcard) = &state.active_question
    {
        render_user_question_card(frame, split[1], state, qcard, pal);
    } else if popup_h > 0
        && middle_h > 0
        && let Some(pop) = &autocomplete
    {
        render_autocomplete_popup(frame, split[1], state, pop, pal);
    }
    render_composer_hairline(frame, split[2], state, pal);
}

/// Renders a single `TranscriptEntry` into borderless `Line`s (shared between live viewport and
/// primary-screen `terminal.insert_before(...)` scrollback streaming).
pub fn render_transcript_entry_lines(
    state: &TuiState,
    view: &SessionViewProjection,
    entry_idx: usize,
    max_w: usize,
    pal: TuiPalette,
) -> Vec<Line<'static>> {
    if max_w == 0 {
        return Vec::new();
    }
    let Some(entry) = view.messages.get(entry_idx) else {
        return Vec::new();
    };
    let loc = state.locale;
    let mut lines = Vec::new();

    match entry {
        TranscriptEntry::Milestone(text) => {
            for wrapped in wrap_lines_cjk(&format!("◈ {text}"), max_w) {
                lines.push(Line::from(Span::styled(wrapped, pal.muted_text())));
            }
        }
        TranscriptEntry::SemanticMilestone(ms) => {
            let text = ms.format(loc);
            for wrapped in wrap_lines_cjk(&format!("◈ {text}"), max_w) {
                lines.push(Line::from(Span::styled(wrapped, pal.muted_text())));
            }
        }
        TranscriptEntry::UserPrompt(prompt) => {
            // Full-width subtle TrueColor surface block (`#262834` dark / `#eceef3` light)
            // with 1-cell left accent bar (`▎`) and 1-row breathing padding — ZERO ASCII box!
            let bg = if pal.no_color {
                Color::Reset
            } else {
                pal.user_surface_bg
            };
            let bar_style = with_bg(
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(pal.user_accent_fg)
                },
                bg,
            );
            let pad_style = with_bg(Style::default(), bg);

            // Top 1-row breathing padding
            lines.push(padded_bar_line("▎ ", "", max_w, bar_style, pad_style, pad_style));

            let role_hdr = format!("› {}", loc.role_user());
            let hdr_style = with_bg(
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.user_accent_fg)
                        .add_modifier(Modifier::BOLD)
                },
                bg,
            );
            lines.push(padded_bar_line(
                "▎ ",
                &truncate_to_cols(&role_hdr, max_w.saturating_sub(2).max(1), "…"),
                max_w,
                bar_style,
                hdr_style,
                pad_style,
            ));

            let body_w = max_w.saturating_sub(3).max(1);
            let body_style = with_bg(
                if pal.no_color || pal.text_primary == Color::Reset {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.text_primary)
                        .add_modifier(Modifier::BOLD)
                },
                bg,
            );
            for wrapped in wrap_lines_cjk(prompt, body_w) {
                lines.push(padded_bar_line(
                    "▎ ",
                    &wrapped,
                    max_w,
                    bar_style,
                    body_style,
                    pad_style,
                ));
            }

            // Bottom 1-row breathing padding
            lines.push(padded_bar_line("▎ ", "", max_w, bar_style, pad_style, pad_style));
        }
        TranscriptEntry::Reasoning { text, streaming } => {
            if view.reasoning_collapsed {
                let summary = loc.reasoning_collapsed_label(text.chars().count(), *streaming);
                lines.push(Line::from(Span::styled(
                    truncate_to_cols(&summary, max_w, "…"),
                    pal.muted_text().add_modifier(Modifier::ITALIC),
                )));
            } else {
                let tag = loc.reasoning_expanded_label(*streaming);
                lines.push(Line::from(Span::styled(
                    truncate_to_cols(tag, max_w, "…"),
                    if pal.no_color {
                        Style::default().add_modifier(Modifier::ITALIC | Modifier::DIM)
                    } else {
                        Style::default()
                            .fg(pal.intent_accent)
                            .add_modifier(Modifier::ITALIC)
                    },
                )));
                let body_w = max_w.saturating_sub(2).max(1);
                for wrapped in wrap_lines_cjk(text, body_w) {
                    lines.push(Line::from(vec![
                        Span::styled("▎ ", pal.muted_text()),
                        Span::styled(
                            wrapped,
                            pal.secondary_text().add_modifier(Modifier::ITALIC),
                        ),
                    ]));
                }
            }
        }
        TranscriptEntry::Assistant { text, streaming } => {
            // Completely borderless flowing Markdown prose on native terminal background!
            let hdr = format!("◆ {}", loc.role_assistant());
            lines.push(Line::from(Span::styled(
                truncate_to_cols(&hdr, max_w, "…"),
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.focus_border)
                        .add_modifier(Modifier::BOLD)
                },
            )));
            let md_w = max_w.saturating_sub(2).max(1);
            let md_lines = render_markdown_prose(text, md_w, pal, *streaming);
            for mut ml in md_lines {
                let mut indented = Vec::with_capacity(ml.spans.len() + 1);
                indented.push(Span::raw("  "));
                indented.append(&mut ml.spans);
                lines.push(Line::from(indented));
            }
        }
        TranscriptEntry::ToolCall(trace) => {
            let status = if matches!(trace.status, ToolCallStatus::Succeeded)
                && tool_call_is_failed(trace)
            {
                ToolCallStatus::Failed
            } else {
                trace.status
            };
            let (bg, status_glyph, glyph_fg) = match status {
                ToolCallStatus::Pending | ToolCallStatus::Running => (
                    pal.tool_pending_bg,
                    state.spinner_glyph().to_string(),
                    pal.intent_info,
                ),
                ToolCallStatus::Succeeded => {
                    (pal.tool_success_bg, "✓".to_string(), pal.intent_success)
                }
                ToolCallStatus::Failed => (pal.tool_error_bg, "✗".to_string(), pal.intent_danger),
                ToolCallStatus::Denied => (pal.tool_error_bg, "⊘".to_string(), pal.intent_danger),
            };
            let card_bg = if pal.no_color { Color::Reset } else { bg };
            let bare_name = trace.tool_name.rsplit("__").next().unwrap_or(&trace.tool_name);
            let tool_label = localized_tool_display_name(&trace.tool_name, state.locale);
            let icon = state.tool_icons.get(&trace.tool_name).or_else(|| state.tool_icons.get(bare_name))
                .map(|spec| match spec.kind {
                    nexus_types::ToolIconKind::Emoji => spec.value.clone(),
                    nexus_types::ToolIconKind::AssetPath => "▣".to_string(),
                    nexus_types::ToolIconKind::Lucide => lucide_tool_glyph(&spec.value).to_string(),
                }).unwrap_or_else(|| "●".to_string());
            let dur = trace
                .duration_ms
                .map(|ms| format!(" ({ms}ms)"))
                .unwrap_or_default();
            let header_raw = if trace.summary.trim().is_empty() {
                format!("{icon} {tool_label} {}{dur}", status_glyph)
            } else {
                format!(
                    "{icon} {tool_label} {} · {}{dur}",
                    status_glyph, trace.summary
                )
            };
            let clipped_hdr = truncate_to_cols(&header_raw, max_w.saturating_sub(2).max(1), "…");
            let hdr_fg = if pal.no_color {
                Color::Reset
            } else {
                glyph_fg
            };
            lines.push(tinted_full_line(
                &format!(" {clipped_hdr}"),
                max_w,
                with_bg(
                    Style::default().fg(hdr_fg).add_modifier(Modifier::BOLD),
                    card_bg,
                ),
                card_bg,
            ));

            let compact_output = state.output_disclosure == nexus_types::OutputDisclosureLevel::Compact;
            let verbose_output = state.output_disclosure == nexus_types::OutputDisclosureLevel::Verbose;
            if let Some(args) = &trace.arguments_preview
                && !args.trim().is_empty()
                && !compact_output
                && (!view.reasoning_collapsed || verbose_output)
            {
                let arg_line = truncate_to_cols(
                    &format!("  ⎿ args: {}", sanitize_single_line(args)),
                    max_w.saturating_sub(1).max(1),
                    "…",
                );
                lines.push(tinted_full_line(
                    &arg_line,
                    max_w,
                    with_bg(pal.muted_text(), card_bg),
                    card_bg,
                ));
            }

            if let Some(out_prev) = &trace.output_preview
                && !out_prev.trim().is_empty()
            {
                let raw_out_lines: Vec<&str> = out_prev.lines().collect();
                if compact_output || (view.reasoning_collapsed && !verbose_output) {
                    let hint = loc.tool_output_collapsed_hint(raw_out_lines.len().max(1));
                    let clipped = truncate_to_cols(&format!("  {hint}"), max_w, "…");
                    lines.push(tinted_full_line(
                        &clipped,
                        max_w,
                        with_bg(pal.muted_text().add_modifier(Modifier::ITALIC), card_bg),
                        card_bg,
                    ));
                } else {
                    let visible_limit = if verbose_output { usize::MAX } else { 3 };
                    for (li, raw_l) in raw_out_lines.iter().take(visible_limit).enumerate() {
                        let tree_pfx = if li == 0 { "  ⎿ " } else { "    " };
                        let budget = max_w.saturating_sub(display_width(tree_pfx) + 1).max(1);
                        let body = truncate_to_cols(raw_l, budget, "…");
                        lines.push(tinted_full_line(
                            &format!("{tree_pfx}{body}"),
                            max_w,
                            with_bg(pal.secondary_text(), card_bg),
                            card_bg,
                        ));
                    }
                    if !verbose_output && raw_out_lines.len() > visible_limit {
                        let more = format!("    … (+{} lines · Ctrl+O)", raw_out_lines.len() - visible_limit);
                        lines.push(tinted_full_line(
                            &truncate_to_cols(&more, max_w, "…"),
                            max_w,
                            with_bg(pal.muted_text(), card_bg),
                            card_bg,
                        ));
                    }
                }
            }
        }
        TranscriptEntry::StagedDiffBatch(batch) => {
            let total_add: usize = batch.files.iter().map(|f| f.added_lines).sum();
            let total_del: usize = batch.files.iter().map(|f| f.removed_lines).sum();
            let bg = if pal.no_color {
                Color::Reset
            } else {
                pal.card_surface_bg
            };
            let hdr = loc.staged_diff_header(&batch.label, batch.files.len(), total_add, total_del);
            lines.push(tinted_full_line(
                &format!(" {}", truncate_to_cols(&hdr, max_w.saturating_sub(2).max(1), "…")),
                max_w,
                with_bg(
                    if pal.no_color {
                        Style::default().add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                            .fg(pal.intent_info)
                            .add_modifier(Modifier::BOLD)
                    },
                    bg,
                ),
                bg,
            ));

            for f in &batch.files {
                let file_row = format!("  ⎿ {}  +{} -{}", f.path, f.added_lines, f.removed_lines);
                lines.push(tinted_full_line(
                    &truncate_to_cols(&file_row, max_w, "…"),
                    max_w,
                    with_bg(pal.secondary_text(), bg),
                    bg,
                ));
            }

            if !view.reasoning_collapsed {
                let combined: String = batch
                    .files
                    .iter()
                    .map(|f| f.unified_diff.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !combined.trim().is_empty() {
                    let diff_lines = render_compact_diff_localized(
                        &combined,
                        max_w.saturating_sub(4).max(8),
                        pal,
                        loc,
                    );
                    for dl in diff_lines.into_iter().take(12) {
                        let mut spans = vec![Span::styled("    ", pal.muted_text())];
                        spans.extend(dl.spans);
                        lines.push(Line::from(spans));
                    }
                }
            }

            if batch.rollback_available {
                let hint = loc.staged_diff_rollback_hint(batch.batch_id.as_str());
                lines.push(Line::from(Span::styled(
                    truncate_to_cols(&format!("  ⎿ {hint}"), max_w, "…"),
                    pal.muted_text(),
                )));
            }
        }
        TranscriptEntry::GraphProgress { steps, detail } => {
            let mut spans = vec![Span::styled(
                "◈ ",
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.intent_accent)
                        .add_modifier(Modifier::BOLD)
                },
            )];
            for (si, step) in steps.iter().enumerate() {
                if si > 0 {
                    spans.push(Span::styled(" → ", pal.muted_text()));
                }
                let (mark, fg) = match step.status {
                    GraphNodeStatus::Pending => ("○", pal.text_muted),
                    GraphNodeStatus::Running => {
                        return_running_step_glyph(state.spinner_glyph(), pal)
                    }
                    GraphNodeStatus::Interrupted => ("⏸", pal.intent_warning),
                    GraphNodeStatus::Completed => ("✓", pal.intent_success),
                    GraphNodeStatus::Failed => ("✗", pal.intent_danger),
                    GraphNodeStatus::Skipped => ("–", pal.text_muted),
                };
                let attempt_suffix = if step.attempt > 1 {
                    format!("(#{})", step.attempt)
                } else {
                    String::new()
                };
                let label = format!("{} {}{}", step.node, mark, attempt_suffix);
                spans.push(Span::styled(
                    label,
                    if pal.no_color {
                        Style::default().add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(fg).add_modifier(Modifier::BOLD)
                    },
                ));
            }
            if let Some(det) = detail
                && !det.trim().is_empty()
            {
                spans.push(Span::styled(
                    format!(" · {}", truncate_to_cols(det, max_w / 2, "…")),
                    pal.muted_text(),
                ));
            }
            lines.push(Line::from(spans));
        }
        TranscriptEntry::SubAgentCard(sub) => {
            let next_is_sub = matches!(
                view.messages.get(entry_idx + 1),
                Some(TranscriptEntry::SubAgentCard(_))
            );
            let branch = if next_is_sub { "├─" } else { "⎿" };
            let role_tag = loc.subagent_role_tag(sub.role);
            let (status_mark, fg) = if !sub.finished {
                (state.spinner_glyph().to_string(), pal.intent_info)
            } else if sub.succeeded {
                ("✓".to_string(), pal.intent_success)
            } else {
                ("✗".to_string(), pal.intent_danger)
            };
            let dur = if sub.finished && sub.duration_ms > 0 {
                format!(" ({}ms)", sub.duration_ms)
            } else {
                String::new()
            };
            let head = format!(
                "{branch} ◈ SubAgent [{role_tag}] {status_mark} · {}{dur}",
                sanitize_single_line(&sub.objective)
            );
            lines.push(Line::from(Span::styled(
                truncate_to_cols(&head, max_w, "…"),
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(fg).add_modifier(Modifier::BOLD)
                },
            )));
            if sub.finished && !sub.summary.trim().is_empty() && !view.reasoning_collapsed {
                let pipe = if next_is_sub { "│  ⎿ " } else { "   ⎿ " };
                let body = truncate_to_cols(
                    &sanitize_single_line(&sub.summary),
                    max_w.saturating_sub(display_width(pipe)).max(1),
                    "…",
                );
                lines.push(Line::from(vec![
                    Span::styled(pipe, pal.muted_text()),
                    Span::styled(body, pal.secondary_text()),
                ]));
            }
        }
        TranscriptEntry::ArtifactPill(art) => {
            let kind_str = match art.kind {
                ArtifactKind::Markdown => "markdown",
                ArtifactKind::Html => "html",
                ArtifactKind::Mermaid => "mermaid",
                ArtifactKind::Code => art.language.as_deref().unwrap_or("code"),
                ArtifactKind::Image => "image",
                ArtifactKind::Diff => "diff",
            };
            let pill_txt = format!(" ◆ Artifact: {} [{kind_str}] ", art.title);
            let st = if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                let mut s = Style::default()
                    .fg(pal.intent_accent)
                    .add_modifier(Modifier::BOLD);
                if pal.card_surface_bg != Color::Reset {
                    s = s.bg(pal.card_surface_bg);
                }
                s
            };
            lines.push(Line::from(Span::styled(
                truncate_to_cols(&pill_txt, max_w, "…"),
                st,
            )));
        }
        TranscriptEntry::UserQuestionTrace {
            title,
            answered_summary,
            ..
        } => {
            if let Some(ans) = answered_summary {
                let line = loc.question_answered_trace(title, ans);
                let st = if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.intent_success)
                        .add_modifier(Modifier::BOLD)
                };
                lines.push(Line::from(Span::styled(
                    truncate_to_cols(&line, max_w, "…"),
                    st,
                )));
            } else {
                let line = loc.question_pending_trace(title);
                lines.push(Line::from(Span::styled(
                    truncate_to_cols(&line, max_w, "…"),
                    pal.muted_text(),
                )));
            }
        }
        TranscriptEntry::PermissionModeNotice { mode, changed_by } => {
            let mode_color = pal.permission_mode_color(*mode);
            let txt = match loc {
                super::i18n::TuiLocale::ZhCn => format!(
                    "◈ 权限模式 -> {} ({changed_by})",
                    loc.permission_mode_title(*mode)
                ),
                super::i18n::TuiLocale::EnUs => format!(
                    "◈ Permission mode -> {} ({changed_by})",
                    loc.permission_mode_title(*mode)
                ),
            };
            lines.push(Line::from(Span::styled(
                truncate_to_cols(&txt, max_w, "…"),
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(mode_color).add_modifier(Modifier::BOLD)
                },
            )));
        }
        TranscriptEntry::ApprovalResolutionNotice { message, tone, .. } => {
            let notice_style = toast_style(*tone, pal);
            for wrapped in wrap_lines_cjk(message, max_w) {
                lines.push(Line::from(Span::styled(wrapped, notice_style)));
            }
        }
        TranscriptEntry::PhaseCheckpointCard {
            phase,
            summary,
            completed_steps,
            next_focus,
        } => {
            let hdr_style = if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.intent_info)
                    .add_modifier(Modifier::BOLD)
            };
            let hdr = match loc {
                super::i18n::TuiLocale::ZhCn => format!("◈ 阶段检查点 [{phase}]"),
                super::i18n::TuiLocale::EnUs => format!("◈ Phase checkpoint [{phase}]"),
            };
            lines.push(Line::from(Span::styled(
                truncate_to_cols(&hdr, max_w, "…"),
                hdr_style,
            )));
            if !summary.trim().is_empty() {
                for wrapped in wrap_lines_cjk(summary, max_w.saturating_sub(2).max(1)) {
                    lines.push(Line::from(vec![
                        Span::raw("  "),
                        Span::styled(wrapped, pal.secondary_text()),
                    ]));
                }
            }
            for step in completed_steps.iter().take(4) {
                let row = format!("✓ {step}");
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        truncate_to_cols(&row, max_w.saturating_sub(2).max(1), "…"),
                        pal.muted_text(),
                    ),
                ]));
            }
            if let Some(next) = next_focus.as_deref().filter(|s| !s.trim().is_empty()) {
                let next_row = match loc {
                    super::i18n::TuiLocale::ZhCn => format!("→ 下一阶段：{next}"),
                    super::i18n::TuiLocale::EnUs => format!("→ Next focus: {next}"),
                };
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        truncate_to_cols(&next_row, max_w.saturating_sub(2).max(1), "…"),
                        pal.muted_text(),
                    ),
                ]));
            }
        }
        TranscriptEntry::CourseCorrectionCard {
            reason,
            action,
            guidance,
        } => {
            let hdr_style = if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.intent_warning)
                    .add_modifier(Modifier::BOLD)
            };
            let hdr = match loc {
                super::i18n::TuiLocale::ZhCn => format!("↻ 策略纠偏 ({action})：{reason}"),
                super::i18n::TuiLocale::EnUs => format!("↻ Course correction ({action}): {reason}"),
            };
            lines.push(Line::from(Span::styled(
                truncate_to_cols(&hdr, max_w, "…"),
                hdr_style,
            )));
            if !guidance.trim().is_empty() {
                for wrapped in wrap_lines_cjk(guidance, max_w.saturating_sub(2).max(1)) {
                    lines.push(Line::from(vec![
                        Span::raw("  "),
                        Span::styled(wrapped, pal.secondary_text()),
                    ]));
                }
            }
        }
        v3_entry => {
            lines.extend(super::render_v3::render_v3_entry_lines(
                state, view, v3_entry, max_w, pal,
            ));
        }
    }

    if matches!(
        entry,
        TranscriptEntry::UserPrompt(_) | TranscriptEntry::Assistant { .. }
    ) && let Some(&ledger_seq) = view.message_ledger_seqs.get(&entry_idx)
        && let Some(&timestamp_ms) = state.event_timestamps.get(&ledger_seq)
        && timestamp_ms > 0
    {
        let stamp = format!("[{}] ", format_period_time_ms(timestamp_ms, loc, now_ms()));
        let target_idx = if matches!(entry, TranscriptEntry::UserPrompt(_)) && lines.len() >= 2 {
            // For UserPrompt, row 0 is the blank top breathing padding row; place the timestamp
            // inside the content header row (index 1) after the left accent bar so `▎` stays aligned.
            1
        } else {
            0
        };
        if let Some(target) = lines.get_mut(target_idx) {
            if matches!(entry, TranscriptEntry::UserPrompt(_)) && target.spans.len() >= 2 {
                target.spans.insert(1, Span::styled(stamp, pal.muted_text()));
            } else {
                target.spans.insert(0, Span::styled(stamp, pal.muted_text()));
            }
        }
    }
    lines
}

fn lucide_tool_glyph(name: &str) -> &'static str {
    match name.to_ascii_lowercase().as_str() {
        "search" | "search-check" => "⌕", "file" | "file-code" => "▤", "terminal" => "›_",
        "globe" => "◎", "pencil" | "edit" => "✎", "database" => "◫", _ => "●",
    }
}

fn return_running_step_glyph(spinner: char, pal: TuiPalette) -> (&'static str, Color) {
    let glyph = match spinner {
        '⠋' => "⠋",
        '⠙' => "⠙",
        '⠹' => "⠹",
        '⠸' => "⠸",
        '⠼' => "⠼",
        '⠴' => "⠴",
        '⠦' => "⠦",
        '⠧' => "⠧",
        '⠇' => "⠇",
        _ => "⠏",
    };
    (glyph, pal.intent_info)
}

fn render_transcript_surface(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let loc = state.locale;
    let focused = state.focus == PaneFocus::Transcript;

    let h_pad: u16 = if area.width >= 28 { 1 } else { 0 };
    let content_area = Rect::new(
        area.x + h_pad,
        area.y,
        area.width.saturating_sub(h_pad * 2),
        area.height,
    );
    let max_w = content_area.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    let show_welcome = state
        .active_view()
        .map(|v| !v.has_conversation_turns())
        .unwrap_or(true);

    if show_welcome && max_w >= 4 {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            truncate_to_cols(loc.welcome_title(), max_w, "…"),
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.focus_border)
                    .add_modifier(Modifier::BOLD)
            },
        )));
        for sub in wrap_lines_cjk(loc.welcome_subtitle(), max_w.saturating_sub(2).max(1)) {
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(sub, pal.secondary_text()),
            ]));
        }
        lines.push(Line::from(""));
        for tip in loc.welcome_tips() {
            for wrapped in wrap_lines_cjk(tip, max_w.saturating_sub(2).max(1)) {
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(wrapped, pal.muted_text()),
                ]));
            }
        }
    }

    if let Some(view) = state.active_view() {
        // Re-render the current turn so Ctrl+O can change disclosure after scrollback
        // insertion. Older completed turns remain in terminal scrollback.
        let latest_turn_start = view
            .messages
            .iter()
            .rposition(|entry| matches!(entry, TranscriptEntry::UserPrompt(_)))
            .unwrap_or(view.flushed_scrollback_count);
        let start_idx = view.flushed_scrollback_count.min(latest_turn_start);
        let mut idx = start_idx;
        while idx < view.messages.len() {
            let entry = &view.messages[idx];
            if state.output_disclosure == nexus_types::OutputDisclosureLevel::Compact
                && let TranscriptEntry::ToolCall(first) = entry
                && is_read_only_tool(&first.tool_name)
                && first.status == ToolCallStatus::Succeeded
                && !tool_call_is_failed(first)
            {
                let mut end = idx + 1;
                while end < view.messages.len()
                    && matches!(&view.messages[end], TranscriptEntry::ToolCall(t) if is_read_only_tool(&t.tool_name) && t.status == ToolCallStatus::Succeeded && !tool_call_is_failed(t))
                { end += 1; }
                if end - idx >= 2 {
                    let targets = view.messages[idx..end].iter().filter_map(|entry| match entry {
                        TranscriptEntry::ToolCall(trace) => Some(read_tool_target(trace)), _ => None,
                    }).collect::<Vec<_>>();
                    let label = if targets.iter().all(|t| t.is_empty()) { format!("{} read-only calls", end-idx) }
                        else { targets.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ") };
                    if !lines.is_empty() { lines.push(Line::from("")); }
                    let capsule = truncate_to_cols(&format!("  ◉ Read: {label}"), max_w, "…");
                    lines.push(Line::from(Span::styled(capsule, pal.muted_text())));
                    idx = end;
                    continue;
                }
            }
            if state.output_disclosure == nexus_types::OutputDisclosureLevel::Compact
                && let TranscriptEntry::ToolCall(trace) = entry
            {
                let failed = tool_call_is_failed(trace);
                let duration = trace
                    .duration_ms
                    .map(|ms| format!(" ({ms}ms)"))
                    .unwrap_or_default();
                let summary = if trace.summary.trim().is_empty() {
                    String::new()
                } else {
                    format!(" · {}", trace.summary.trim())
                };
                let (kind_label, expand_hint) = match loc {
                    super::i18n::TuiLocale::ZhCn => ("工具", "按 Ctrl+O 展开"),
                    super::i18n::TuiLocale::EnUs => ("Tool", "Ctrl+O to expand"),
                };
                let display_name = localized_tool_display_name(&trace.tool_name, loc);
                if failed {
                    let capsule = format!(
                        "  ✗ [{kind_label}] {display_name}{summary}{duration} · {expand_hint}"
                    );
                    let err_style = if pal.no_color {
                        Style::default().add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                            .fg(pal.intent_danger)
                            .add_modifier(Modifier::BOLD)
                    };
                    lines.push(Line::from(Span::styled(
                        truncate_to_cols(&capsule, max_w, "…"),
                        err_style,
                    )));
                    if let Some(first_err_line) = trace
                        .output_preview
                        .as_deref()
                        .and_then(|o| o.lines().find(|l| !l.trim().is_empty()))
                    {
                        lines.push(Line::from(Span::styled(
                            truncate_to_cols(
                                &format!("    ⎿ {}", sanitize_single_line(first_err_line)),
                                max_w,
                                "…",
                            ),
                            if pal.no_color {
                                pal.muted_text()
                            } else {
                                Style::default().fg(pal.intent_danger)
                            },
                        )));
                    }
                } else {
                    let capsule = format!(
                        "  ▸ [{kind_label}] {display_name}{summary}{duration} · {expand_hint}"
                    );
                    lines.push(Line::from(Span::styled(
                        truncate_to_cols(&capsule, max_w, "…"),
                        pal.secondary_text().add_modifier(Modifier::BOLD),
                    )));
                }
                idx += 1;
                continue;
            }
            if show_welcome
                && matches!(
                    entry,
                    TranscriptEntry::SemanticMilestone(
                        super::state::SemanticMilestone::SessionCreated { .. }
                    )
                )
            {
                idx += 1;
                continue;
            }
            // Keep consecutive SubAgent siblings tight without extra blank lines between `├─` and `└─`!
            let prev_is_sub = idx > start_idx
                && matches!(
                    view.messages.get(idx - 1),
                    Some(TranscriptEntry::SubAgentCard(_))
                )
                && matches!(entry, TranscriptEntry::SubAgentCard(_));
            if !lines.is_empty() && !prev_is_sub {
                lines.push(Line::from(""));
            }
            lines.extend(render_transcript_entry_lines(state, view, idx, max_w, pal));
            idx += 1;
        }
    }

    let reserve_banner = u16::from(focused && content_area.height >= 4);
    let body_area = Rect::new(
        content_area.x,
        content_area.y + reserve_banner,
        content_area.width,
        content_area.height.saturating_sub(reserve_banner),
    );

    let visible_h = body_area.height as usize;
    let auto_offset = lines
        .len()
        .saturating_sub(visible_h)
        .min(u16::MAX as usize) as u16;
    let effective_scroll_back = state
        .active_view()
        .map(|v| {
            v.max_transcript_scroll.set(auto_offset);
            v.transcript_scroll.min(auto_offset)
        })
        .unwrap_or(0);

    let scroll_top = auto_offset.saturating_sub(effective_scroll_back);
    frame.render_widget(Paragraph::new(lines).scroll((scroll_top, 0)), body_area);

    if reserve_banner > 0 {
        let banner_area = Rect::new(content_area.x, content_area.y, content_area.width, 1);
        let focus_txt = truncate_to_cols(loc.transcript_focus_badge(), max_w, "…");
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(focus_txt, pal.pane_border(true)))),
            banner_area,
        );
    }

    if effective_scroll_back > 0 && body_area.height >= 1 && max_w >= 10 {
        let badge = loc.scroll_up_badge(effective_scroll_back);
        let bw = display_width(&badge).min(max_w) as u16;
        let badge_rect = Rect::new(
            body_area.x + body_area.width.saturating_sub(bw),
            body_area.y + body_area.height - 1,
            bw,
            1,
        );
        let style = if pal.no_color {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            Style::default()
                .fg(pal.focus_border)
                .add_modifier(Modifier::BOLD)
        };
        frame.render_widget(
            Paragraph::new(truncate_to_cols(&badge, bw as usize, "")).style(style),
            badge_rect,
        );
    }
}

fn desired_question_card_height(qcard: &ActiveQuestionCard, max_avail: u16) -> u16 {
    let opts = qcard.option_row_count() as u16;
    let tabs_extra = u16::from(qcard.request.questions.len() > 1);
    let wanted = (opts + 4 + tabs_extra).clamp(5, 11);
    if max_avail <= 4 {
        max_avail
    } else {
        wanted.min(max_avail.saturating_sub(1))
    }
}

fn localized_recommended_label(label: &str, locale: super::i18n::TuiLocale) -> String {
    let marker = ["(Recommended)", "(recommended)", "(推荐)"]
        .into_iter()
        .find(|marker| label.contains(marker));
    let Some(marker) = marker else {
        return label.to_string();
    };
    let clean = label.replace(marker, "").trim().to_string();
    let badge = match locale {
        super::i18n::TuiLocale::ZhCn => "[推荐]",
        super::i18n::TuiLocale::EnUs => "[Recommended]",
    };
    format!("{clean} {badge}")
}

fn render_user_question_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    qcard: &ActiveQuestionCard,
    pal: TuiPalette,
) {
    if area.width < 6 || area.height == 0 {
        return;
    }
    let max_w = area.width as usize;
    let bg = if pal.no_color {
        Color::Reset
    } else {
        pal.card_surface_bg
    };
    if !pal.no_color && bg != Color::Reset {
        frame.render_widget(Block::default().style(Style::default().bg(bg)), area);
    }

    let loc = state.locale;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let bar_style = with_bg(
        if pal.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(pal.intent_accent)
                .add_modifier(Modifier::BOLD)
        },
        bg,
    );

    // Top hairline with title + optional multi-question tabs
    let mut tab_hdr = format!(" ◆ {} ", qcard.request.title);
    if qcard.request.questions.len() > 1 {
        let tabs: Vec<String> = qcard
            .request
            .questions
            .iter()
            .enumerate()
            .map(|(i, q)| {
                if i == qcard.active_tab {
                    format!("[{}. {}]", i + 1, q.header)
                } else {
                    format!("{}. {}", i + 1, q.header)
                }
            })
            .collect();
        tab_hdr.push_str(&tabs.join("  "));
        tab_hdr.push(' ');
    }
    lines.push(hairline_header_line(&tab_hdr, max_w, pal.intent_accent, bg, pal.no_color));

    if let (Some(q), Some(draft)) = (
        qcard.request.questions.get(qcard.active_tab),
        qcard.drafts.get(qcard.active_tab),
    ) {
        let q_txt = truncate_to_cols(&q.question, max_w.saturating_sub(3).max(1), "…");
        lines.push(Line::from(vec![
            Span::styled("▎ ", bar_style),
            Span::styled(
                q_txt,
                with_bg(
                    if pal.no_color || pal.text_primary == Color::Reset {
                        Style::default().add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                            .fg(pal.text_primary)
                            .add_modifier(Modifier::BOLD)
                    },
                    bg,
                ),
            ),
        ]));

        let avail_opt_rows = (area.height as usize).saturating_sub(lines.len() + 1).max(1);
        let total_rows = q.options.len() + 1;
        let scroll = (draft.cursor + 1).saturating_sub(avail_opt_rows);

        for row_idx in scroll..(scroll + avail_opt_rows).min(total_rows) {
            let is_cursor = row_idx == draft.cursor;
            let ptr = if is_cursor { "▸ " } else { "  " };
            if let Some(opt) = q.options.get(row_idx) {
                let checked = draft.selected.contains(&row_idx);
                let mark = if q.multi_select {
                    if checked { "[✓] " } else { "[ ] " }
                } else if checked || is_cursor {
                    "● "
                } else {
                    "○ "
                };
                let display_label = localized_recommended_label(&opt.label, loc);
                let label_part = format!("{ptr}[{}] {mark}{display_label}", row_idx + 1);
                let desc_budget = max_w
                    .saturating_sub(display_width(&label_part) + 6)
                    .min(48);
                let desc_part = if desc_budget >= 6 && !opt.description.is_empty() {
                    format!(" — {}", truncate_to_cols(&opt.description, desc_budget, "…"))
                } else {
                    String::new()
                };
                let label_style = if is_cursor {
                    with_bg(
                        if pal.no_color {
                            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                        } else {
                            Style::default()
                                .fg(pal.intent_info)
                                .add_modifier(Modifier::BOLD)
                        },
                        bg,
                    )
                } else {
                    with_bg(pal.secondary_text(), bg)
                };
                lines.push(Line::from(vec![
                    Span::styled("▎ ", bar_style),
                    Span::styled(
                        truncate_to_cols(&label_part, max_w.saturating_sub(2).max(1), "…"),
                        label_style,
                    ),
                    Span::styled(desc_part, with_bg(pal.muted_text(), bg)),
                ]));
            } else {
                // `Other...` custom freeform row
                let typed = if draft.freeform_text.is_empty() {
                    loc.question_other_label().to_string()
                } else {
                    format!("Other: {}▏", draft.freeform_text)
                };
                let other_line = format!("{ptr}✎ {typed}");
                let style = if is_cursor {
                    with_bg(
                        if pal.no_color {
                            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                        } else {
                            Style::default()
                                .fg(pal.intent_warning)
                                .add_modifier(Modifier::BOLD)
                        },
                        bg,
                    )
                } else {
                    with_bg(pal.muted_text(), bg)
                };
                lines.push(Line::from(vec![
                    Span::styled("▎ ", bar_style),
                    Span::styled(
                        truncate_to_cols(&other_line, max_w.saturating_sub(2).max(1), "…"),
                        style,
                    ),
                ]));
            }
        }

        let hint = loc.question_card_hints(q.multi_select, qcard.request.questions.len() > 1);
        lines.push(Line::from(vec![
            Span::styled("▎ ", bar_style),
            Span::styled(
                truncate_to_cols(hint, max_w.saturating_sub(2).max(1), "…"),
                with_bg(pal.muted_text(), bg),
            ),
        ]));
    }

    frame.render_widget(Paragraph::new(lines), area);
}

fn render_autocomplete_popup(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    popup: &AutocompletePopup,
    pal: TuiPalette,
) {
    if area.width < 6 || area.height == 0 {
        return;
    }
    let max_w = area.width as usize;
    let bg = if pal.no_color {
        Color::Reset
    } else {
        pal.card_surface_bg
    };
    if !pal.no_color && bg != Color::Reset {
        frame.render_widget(Block::default().style(Style::default().bg(bg)), area);
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    let hdr = match (state.locale, popup.kind) {
        (super::i18n::TuiLocale::ZhCn, super::autocomplete::AutocompleteKind::AtFile) => {
            " @文件模糊补全 (↑/↓选择 · Tab/Enter插入 · Esc关闭) "
        }
        (super::i18n::TuiLocale::EnUs, super::autocomplete::AutocompleteKind::AtFile) => {
            " @file autocomplete (↑/↓ · Tab/Enter insert · Esc) "
        }
        (super::i18n::TuiLocale::ZhCn, super::autocomplete::AutocompleteKind::SlashCommand) => {
            " /斜杠命令菜单 (↑/↓选择 · Tab补全 · Enter执行 · Esc关闭) "
        }
        (super::i18n::TuiLocale::EnUs, super::autocomplete::AutocompleteKind::SlashCommand) => {
            " /slash commands (↑/↓ · Tab complete · Enter run · Esc) "
        }
    };
    lines.push(hairline_header_line(hdr, max_w, pal.focus_border, bg, pal.no_color));

    let max_items = (area.height as usize).saturating_sub(1).max(1);
    let sel = state.autocomplete_idx.min(popup.items.len().saturating_sub(1));
    let scroll = (sel + 1).saturating_sub(max_items);

    let bar_style = with_bg(
        if pal.no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(pal.focus_border)
        },
        bg,
    );

    for (idx, item) in popup
        .items
        .iter()
        .enumerate()
        .skip(scroll)
        .take(max_items)
    {
        let is_sel = idx == sel;
        let ptr = if is_sel { "▸ " } else { "  " };
        let disp_budget = (max_w * 3 / 5).max(14).min(max_w.saturating_sub(4));
        let disp = truncate_to_cols(&format!("{ptr}{}", item.display), disp_budget, "…");
        let rem = max_w.saturating_sub(display_width(&disp) + 4);
        let desc = if rem >= 8 {
            format!("  {}", truncate_to_cols(&item.description, rem, "…"))
        } else {
            String::new()
        };
        let item_style = if is_sel {
            with_bg(
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                } else {
                    Style::default()
                        .fg(pal.intent_info)
                        .add_modifier(Modifier::BOLD)
                },
                bg,
            )
        } else {
            with_bg(pal.secondary_text(), bg)
        };
        lines.push(Line::from(vec![
            Span::styled("▎", bar_style),
            Span::styled(disp, item_style),
            Span::styled(desc, with_bg(pal.muted_text(), bg)),
        ]));
    }

    frame.render_widget(Paragraph::new(lines), area);
}

/// Renders the `pi`/`omp`-grade Composer: top & bottom horizontal hairlines (`─`) ONLY
/// (ZERO left/right vertical borders `│`, ZERO corners `┌┐└┘╭╮╰╯`!), colored by `PermissionMode`.
fn render_composer_hairline(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let input_focused = state.focus == PaneFocus::Input;
    let cursor_active = input_focused
        && state.active_approval.is_none()
        && state.active_question.is_none()
        && !state.show_session_modal
        && !state.show_help;
    let loc = state.locale;
    let hairline_style = pal.permission_hairline_style(state.permission_mode, input_focused);
    let max_cols = area.width as usize;

    if area.height < 3 {
        let pfx = "› ";
        let pfx_cols = 2usize;
        let body_w = max_cols.saturating_sub(pfx_cols);
        let vp = compute_input_viewport(&state.input, state.input_cursor, body_w);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(pfx, hairline_style),
                Span::styled(vp.visible, Style::default().fg(pal.text_primary)),
            ])),
            area,
        );
        if cursor_active && max_cols > pfx_cols {
            frame.set_cursor_position((
                area.x
                    + pfx_cols as u16
                    + vp.cursor_col_offset
                        .min(area.width.saturating_sub(pfx_cols as u16 + 1)),
                area.y,
            ));
        }
        return;
    }

    // Row 0: Top horizontal hairline `─` ONLY (with subtle mode label embedded, zero corners!)
    let top_rect = Rect::new(area.x, area.y, area.width, 1);
    let bottom_rect = Rect::new(area.x, area.y + area.height - 1, area.width, 1);
    let inner = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(2),
    );

    let pfx = "› ";
    let pfx_cols: u16 = 2;
    let text_cols = inner.width.saturating_sub(pfx_cols) as usize;
    let vp = compute_multiline_input_viewport(
        &state.input,
        state.input_cursor,
        text_cols,
        inner.height as usize,
    );

    let line_badge = if vp.total_lines > 1 {
        format!(" {}L ", vp.total_lines)
    } else if state.is_active_session_running() {
        loc.composer_running_badge().to_string()
    } else {
        String::new()
    };
    let top_line = if !line_badge.is_empty() && max_cols > display_width(&line_badge) + 6 {
        let left_dashes = "───";
        let right_len = max_cols.saturating_sub(3 + display_width(&line_badge));
        Line::from(vec![
            Span::styled(left_dashes, hairline_style),
            Span::styled(line_badge, pal.muted_text()),
            Span::styled("─".repeat(right_len), hairline_style),
        ])
    } else {
        Line::from(Span::styled("─".repeat(max_cols), hairline_style))
    };
    frame.render_widget(Paragraph::new(top_line), top_rect);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled("─".repeat(max_cols), hairline_style))),
        bottom_rect,
    );

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if state.input.is_empty() {
        let placeholder = truncate_to_cols(loc.composer_placeholder(), text_cols, "…");
        let row = Line::from(vec![
            Span::styled(pfx, hairline_style),
            Span::styled(placeholder, pal.muted_text()),
        ]);
        frame.render_widget(Paragraph::new(row), inner);
        if cursor_active {
            frame.set_cursor_position((inner.x + pfx_cols, inner.y));
        }
        return;
    }

    let lines: Vec<Line<'static>> = vp
        .visible_lines
        .into_iter()
        .enumerate()
        .map(|(ri, row_txt)| {
            let lead = if ri == 0 { pfx } else { "  " };
            let mut spans = vec![Span::styled(lead, hairline_style)];
            spans.extend(style_composer_tokens(&row_txt, pal));
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);

    if cursor_active && inner.width > pfx_cols {
        let cx = inner.x
            + pfx_cols
            + vp.cursor_col_offset
                .min(inner.width.saturating_sub(pfx_cols + 1));
        let cy = inner.y + vp.cursor_row_offset.min(inner.height.saturating_sub(1));
        frame.set_cursor_position((cx, cy));
    }
}

/// Highlights `[paste #1 +N lines]` pills and `@file` references inside composer rows.
fn style_composer_tokens(row: &str, pal: TuiPalette) -> Vec<Span<'static>> {
    let base_style = if pal.no_color || pal.text_primary == Color::Reset {
        Style::default()
    } else {
        Style::default().fg(pal.text_primary)
    };
    if pal.no_color {
        return vec![Span::styled(row.to_string(), base_style)];
    }

    let mut out = Vec::new();
    let mut rest = row;
    while !rest.is_empty() {
        if let Some(p_idx) = rest.find("[paste #")
            && let Some(end_rel) = rest[p_idx..].find(']')
        {
            if p_idx > 0 {
                out.extend(style_at_mentions(&rest[..p_idx], base_style, pal));
            }
            let pill_end = p_idx + end_rel + 1;
            let pill = &rest[p_idx..pill_end];
            let mut pill_st = Style::default()
                .fg(pal.intent_warning)
                .add_modifier(Modifier::BOLD);
            if pal.code_block_bg != Color::Reset {
                pill_st = pill_st.bg(pal.code_block_bg);
            }
            out.push(Span::styled(pill.to_string(), pill_st));
            rest = &rest[pill_end..];
            continue;
        }
        out.extend(style_at_mentions(rest, base_style, pal));
        break;
    }
    out
}

fn style_at_mentions(chunk: &str, base_style: Style, pal: TuiPalette) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let mut chars = chunk.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        let prev_ok = idx == 0
            || chunk[..idx]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        if ch == '@' && prev_ok {
            if !plain.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut plain), base_style));
            }
            let mut mention = String::from('@');
            while let Some(&(_, c)) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                mention.push(c);
                chars.next();
            }
            spans.push(Span::styled(
                mention,
                Style::default()
                    .fg(pal.intent_info)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            plain.push(ch);
        }
    }
    if !plain.is_empty() {
        spans.push(Span::styled(plain, base_style));
    }
    spans
}

fn render_diff_drawer(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    if area.width < 4 || area.height < 2 {
        return;
    }
    let focused = state.focus == PaneFocus::Diff;
    let body_w = area.width.saturating_sub(2) as usize;
    let body_h = area.height.saturating_sub(1) as usize;

    let diff_src = state
        .active_view()
        .map(|v| v.diff_preview.as_str())
        .unwrap_or("");
    let lines = render_compact_diff_localized(diff_src, body_w, pal, state.locale);
    let max_scroll = lines
        .len()
        .saturating_sub(body_h)
        .min(u16::MAX as usize) as u16;
    let effective_scroll = state
        .active_view()
        .map(|v| {
            v.max_diff_scroll.set(max_scroll);
            v.diff_scroll.min(max_scroll)
        })
        .unwrap_or(0);

    let title = format!(
        " {} ",
        state
            .locale
            .diff_drawer_title(effective_scroll, max_scroll, lines.len())
    );
    let hdr_fg = if focused {
        pal.focus_border
    } else {
        pal.unfocused_border
    };
    frame.render_widget(
        Paragraph::new(hairline_header_line(
            &title,
            area.width as usize,
            hdr_fg,
            Color::Reset,
            pal.no_color,
        )),
        Rect::new(area.x, area.y, area.width, 1),
    );

    let inner = Rect::new(area.x + 1, area.y + 1, area.width.saturating_sub(1), body_h as u16);
    frame.render_widget(Paragraph::new(lines).scroll((effective_scroll, 0)), inner);
}

fn render_pty_drawer(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    if area.width < 4 || area.height < 2 {
        return;
    }
    let pty_focused = state.focus == PaneFocus::Pty;
    let title = format!(" {} ", state.locale.pty_drawer_title(pty_focused));
    let hdr_fg = if pty_focused {
        pal.focus_border
    } else {
        pal.unfocused_border
    };
    frame.render_widget(
        Paragraph::new(hairline_header_line(
            &title,
            area.width as usize,
            hdr_fg,
            Color::Reset,
            pal.no_color,
        )),
        Rect::new(area.x, area.y, area.width, 1),
    );

    let inner = Rect::new(
        area.x + 1,
        area.y + 1,
        area.width.saturating_sub(1),
        area.height.saturating_sub(1),
    );
    if inner.width < 2 || inner.height == 0 {
        return;
    }

    let (lines, cursor_pos) = if let Some(view) = state.active_view()
        && view.pty_has_output
    {
        project_vt100_screen(view, inner.height, inner.width, pal)
    } else {
        (
            vec![Line::from(Span::styled(
                truncate_to_cols(
                    state.locale.pty_idle_placeholder(),
                    inner.width as usize,
                    "…",
                ),
                pal.muted_text(),
            ))],
            (0, 2.min(inner.width.saturating_sub(1))),
        )
    };
    frame.render_widget(Paragraph::new(lines), inner);

    if pty_focused
        && state.active_approval.is_none()
        && state.active_question.is_none()
        && !state.show_session_modal
        && !state.show_help
    {
        frame.set_cursor_position((
            inner.x + cursor_pos.1.min(inner.width.saturating_sub(1)),
            inner.y + cursor_pos.0.min(inner.height.saturating_sub(1)),
        ));
    }
}

fn project_vt100_screen(
    view: &SessionViewProjection,
    max_rows: u16,
    max_cols: u16,
    pal: TuiPalette,
) -> (Vec<Line<'static>>, (u16, u16)) {
    let screen = view.pty_parser.screen();
    let (scr_rows, scr_cols) = screen.size();
    if scr_rows == 0 || scr_cols == 0 || max_rows == 0 || max_cols == 0 {
        return (Vec::new(), (0, 0));
    }

    let rows_to_draw = scr_rows.min(max_rows);
    let cols_to_draw = scr_cols.min(max_cols);
    let (cursor_r, cursor_c) = screen.cursor_position();
    let end_r = cursor_r.saturating_add(1).max(rows_to_draw).min(scr_rows);
    let start_r = end_r.saturating_sub(rows_to_draw);

    let mut out_lines = Vec::with_capacity(rows_to_draw as usize);

    for r in start_r..end_r {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut col = 0u16;
        while col < cols_to_draw {
            let Some(cell) = screen.cell(r, col) else {
                spans.push(Span::raw(" "));
                col += 1;
                continue;
            };
            let mut style = Style::default();
            if !pal.no_color {
                style = style.fg(map_vt100_color(cell.fgcolor(), pal.text_primary));
                let bg = map_vt100_color(cell.bgcolor(), Color::Reset);
                if bg != Color::Reset {
                    style = style.bg(bg);
                }
            }
            if cell.bold() {
                style = style.add_modifier(Modifier::BOLD);
            }
            if cell.italic() {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if cell.underline() {
                style = style.add_modifier(Modifier::UNDERLINED);
            }

            if cell.is_wide_continuation() {
                spans.push(Span::styled(" ", style));
                col += 1;
                continue;
            }

            let ch_w: u16 = if cell.is_wide() { 2 } else { 1 };
            if col + ch_w > cols_to_draw {
                spans.push(Span::styled(" ", style));
                break;
            }

            let contents = cell.contents();
            let display_cell = if contents.is_empty() {
                " ".repeat(ch_w as usize)
            } else {
                let w = display_width(contents);
                if w == ch_w as usize {
                    contents.to_string()
                } else if w < ch_w as usize {
                    format!("{contents}{}", " ".repeat(ch_w as usize - w))
                } else {
                    truncate_to_cols(contents, ch_w as usize, " ")
                }
            };
            spans.push(Span::styled(display_cell, style));
            col += ch_w;
        }
        out_lines.push(Line::from(spans));
    }

    let rel_r = cursor_r
        .saturating_sub(start_r)
        .min(rows_to_draw.saturating_sub(1));
    let rel_c = cursor_c.min(cols_to_draw.saturating_sub(1));
    (out_lines, (rel_r, rel_c))
}

fn map_vt100_color(c: vt100::Color, default_color: Color) -> Color {
    match c {
        vt100::Color::Default => default_color,
        vt100::Color::Idx(0) => Color::Black,
        vt100::Color::Idx(1) => Color::Red,
        vt100::Color::Idx(2) => Color::Green,
        vt100::Color::Idx(3) => Color::Yellow,
        vt100::Color::Idx(4) => Color::Blue,
        vt100::Color::Idx(5) => Color::Magenta,
        vt100::Color::Idx(6) => Color::Cyan,
        vt100::Color::Idx(7) => Color::Gray,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

/// Ultra-clean 2-line minimal footer strip below the bottom composer hairline:
/// - Line 1 (left): `~/path (git:main)` · `● UDS / ● Loopback` · `[Plan | Ask | AutoEdit | Full]` · `auto/deepseek-v4-pro` · `● RWI`
/// - Line 1 (right): `↑in ↓out` tokens · `ctx %` · `Theme · 中文/EN`
/// - Line 2 (left): active session status + unread badge `[!N]`
/// - Line 2 (right): `Shift+Tab 切模式 · @文件 · /命令 · Ctrl+O 展开 · ^S 会话(N)`
fn render_footer_strip(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let max_cols = area.width as usize;
    let loc = state.locale;

    let mut bar_style = Style::default();
    if !pal.no_color && pal.surface_footer_bg != Color::Reset {
        bar_style = bar_style.bg(pal.surface_footer_bg);
    }

    // ── Line 1: Path/Branch · Conn · [Mode] · Model · RWI   |   Tokens · Ctx% · Theme/Lang ──
    let branch = state
        .active_summary()
        .and_then(|s| s.branch.as_deref())
        .or(state.git_branch_fallback.as_deref())
        .unwrap_or("main");
    let raw_ws = state
        .active_summary()
        .and_then(|s| s.worktree_path.as_deref())
        .unwrap_or(state.workspace_display.as_str());
    let ws_short = compact_workspace_label(raw_ws, 18);
    let path_seg = format!(" {ws_short} (git:{branch})");

    let (conn_short, conn_color) = match &state.connection {
        ConnectionStatus::Connected { mode, .. } if mode == "loopback" => {
            ("● Loopback", pal.focus_border)
        }
        ConnectionStatus::Connected { .. } => ("● UDS", pal.intent_success),
        ConnectionStatus::Reconnecting { .. } => ("↻ Reconn", pal.intent_warning),
        ConnectionStatus::Connecting => ("◌ Conn", pal.intent_warning),
        ConnectionStatus::Disconnected { .. } => ("○ Offline", pal.intent_danger),
    };

    let (mut in_tok, out_tok) = state
        .active_view()
        .map(|v| (v.telemetry.metrics.input_tokens, v.telemetry.metrics.output_tokens))
        .unwrap_or((0, 0));
    let ctx_pct = if let Some(bd) = state
        .active_view()
        .and_then(|v| v.context_breakdown.as_ref())
    {
        if in_tok == 0 && bd.total_used_tokens > 0 {
            in_tok = bd.total_used_tokens;
        }
        Some(bd.utilization_pct.round().clamp(0.0, 100.0) as u64)
    } else {
        None
    };
    let ctx_display = ctx_pct.map_or_else(|| "—".to_string(), |pct| format!("{pct}%"));
    let tok_right = format!(
        "↑{} ↓{} · {} · {} · {}",
        format_compact_tokens(in_tok),
        format_compact_tokens(out_tok),
        ctx_display,
        state.active_theme_status_tag(),
        loc.short_tag()
    );
    let right1_clipped = truncate_to_cols(&tok_right, max_cols / 2, "…");
    let right1_w = display_width(&right1_clipped);

    let mode_color = pal.permission_mode_color(state.permission_mode);
    let mode_pill = format!(
        "[{}]",
        loc.permission_mode_short(state.permission_mode)
    );

    let left1_budget = max_cols.saturating_sub(right1_w + 2);
    let mut row1_spans: Vec<Span<'static>> = Vec::new();
    let mut used1 = 0usize;

    let p_clip = truncate_to_cols(&path_seg, left1_budget.min(48), "…");
    used1 += display_width(&p_clip);
    row1_spans.push(Span::styled(p_clip, pal.secondary_text()));

    if used1 + 3 + display_width(conn_short) <= left1_budget {
        row1_spans.push(Span::styled(" · ", pal.muted_text()));
        row1_spans.push(Span::styled(
            conn_short,
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(conn_color).add_modifier(Modifier::BOLD)
            },
        ));
        used1 += 3 + display_width(conn_short);
    }

    if used1 + 3 + display_width(&mode_pill) <= left1_budget {
        row1_spans.push(Span::styled(" · ", pal.muted_text()));
        row1_spans.push(Span::styled(
            mode_pill.clone(),
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                Style::default().fg(mode_color).add_modifier(Modifier::BOLD)
            },
        ));
        used1 += 3 + display_width(&mode_pill);
    }

    let model_budget = left1_budget.saturating_sub(used1 + 3);
    if model_budget >= 8 {
        let m_clip = truncate_to_cols(&state.model_slot, model_budget.min(28), "…");
        used1 += 3 + display_width(&m_clip);
        row1_spans.push(Span::styled(" · ", pal.muted_text()));
        row1_spans.push(Span::styled(m_clip, pal.muted_text()));
    }

    if state.rwi_active && used1 + 8 <= left1_budget {
        let rwi_txt = if !state.rwi_active_leases.is_empty() {
            format!("{}({})", loc.rwi_active_badge(), state.rwi_active_leases.len())
        } else {
            loc.rwi_active_badge().to_string()
        };
        if used1 + 3 + display_width(&rwi_txt) <= left1_budget {
            used1 += 3 + display_width(&rwi_txt);
            row1_spans.push(Span::styled(" · ", pal.muted_text()));
            row1_spans.push(Span::styled(
                rwi_txt,
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.intent_success)
                        .add_modifier(Modifier::BOLD)
                },
            ));
        }
    }

    if !right1_clipped.is_empty() && used1 + right1_w < max_cols {
        let pad = max_cols.saturating_sub(used1 + right1_w + 1).max(1);
        row1_spans.push(Span::raw(" ".repeat(pad)));
        row1_spans.push(Span::styled(right1_clipped, pal.muted_text()));
    }

    frame.render_widget(
        Paragraph::new(Line::from(row1_spans)).style(bar_style),
        Rect::new(area.x, area.y, area.width, 1),
    );

    if area.height < 2 {
        return;
    }

    // ── Line 2: Active Session Status + Unread Badge   |   Key Hints ──
    let (ses_glyph, ses_color, ses_title, unread) = if let Some(s) = state.active_summary() {
        let (g, c) = match s.status {
            SessionStatus::Running => ("●", pal.intent_success),
            SessionStatus::InterruptedAwaitingApproval => ("◐", pal.intent_warning),
            SessionStatus::Completed => ("✓", pal.focus_border),
            SessionStatus::Failed => ("✗", pal.intent_danger),
            SessionStatus::Paused => ("◌", pal.intent_accent),
            SessionStatus::Idle => ("○", pal.text_muted),
        };
        (
            g,
            c,
            s.title.as_str(),
            state.unread_approval_count(&s.session_id),
        )
    } else {
        ("○", pal.text_muted, loc.no_session_label(), 0)
    };

    let unread_badge = if unread > 0 {
        format!(" [!{unread}]")
    } else {
        String::new()
    };
    let (queue_count, todo_done, todo_total) = state
        .active_view()
        .map(|v| {
            let done = v
                .todo_steps
                .iter()
                .filter(|s| s.status == nexus_types::TodoStepStatus::Completed)
                .count();
            (v.queued_prompts.len(), done, v.todo_steps.len())
        })
        .unwrap_or((0, 0, 0));
    let queue_badge = if queue_count > 0 {
        format!(" [Q:{queue_count}]")
    } else {
        String::new()
    };
    let todo_badge = if todo_total > 0 {
        format!(" [✓ {todo_done}/{todo_total}]")
    } else {
        String::new()
    };

    let right2_str = if state.active_approval.is_some() {
        truncate_to_cols(
            loc.status_bar_approval_hints(),
            max_cols.saturating_sub(16),
            "…",
        )
    } else if state.focus == PaneFocus::Pty {
        truncate_to_cols(loc.status_bar_pty_hints(), max_cols.saturating_sub(16), "…")
    } else {
        let segments = loc.status_bar_hints(state.sessions.len(), state.output_disclosure);
        let max_hint_budget = max_cols.saturating_sub(22);
        let mut acc = String::new();
        for seg in segments {
            let candidate = if acc.is_empty() {
                seg
            } else {
                format!("{acc} · {seg}")
            };
            if display_width(&candidate) <= max_hint_budget {
                acc = candidate;
            } else {
                break;
            }
        }
        acc
    };

    let right2_w = display_width(&right2_str);
    let left2_budget = max_cols.saturating_sub(right2_w + 3);
    let extra_badges_w =
        display_width(&unread_badge) + display_width(&queue_badge) + display_width(&todo_badge);
    let title_budget = left2_budget.saturating_sub(3 + extra_badges_w);
    let clipped_ses = truncate_to_cols(ses_title, title_budget.max(6), "…");

    let mut row2_spans = vec![
        Span::raw(" "),
        Span::styled(
            ses_glyph,
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ses_color).add_modifier(Modifier::BOLD)
            },
        ),
        Span::raw(" "),
        Span::styled(clipped_ses.clone(), pal.secondary_text()),
    ];
    let mut used2 = 3 + display_width(&clipped_ses);

    if !unread_badge.is_empty() && used2 + display_width(&unread_badge) <= left2_budget {
        used2 += display_width(&unread_badge);
        row2_spans.push(Span::styled(
            unread_badge,
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.intent_warning)
                    .add_modifier(Modifier::BOLD)
            },
        ));
    }
    if !queue_badge.is_empty() && used2 + display_width(&queue_badge) <= left2_budget {
        used2 += display_width(&queue_badge);
        row2_spans.push(Span::styled(
            queue_badge,
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.intent_info)
                    .add_modifier(Modifier::BOLD)
            },
        ));
    }
    if !todo_badge.is_empty() && used2 + display_width(&todo_badge) <= left2_budget {
        used2 += display_width(&todo_badge);
        row2_spans.push(Span::styled(
            todo_badge,
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.intent_success)
                    .add_modifier(Modifier::BOLD)
            },
        ));
    }

    if !right2_str.is_empty() && used2 + right2_w < max_cols {
        let pad = max_cols.saturating_sub(used2 + right2_w + 1).max(1);
        row2_spans.push(Span::raw(" ".repeat(pad)));
        let hint_style = if state.active_approval.is_some() {
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                Style::default()
                    .fg(pal.intent_warning)
                    .add_modifier(Modifier::BOLD)
            }
        } else {
            pal.muted_text()
        };
        row2_spans.push(Span::styled(right2_str, hint_style));
    }

    frame.render_widget(
        Paragraph::new(Line::from(row2_spans)).style(bar_style),
        Rect::new(area.x, area.y + 1, area.width, 1),
    );
}

fn format_compact_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn render_session_switcher_card(
    frame: &mut Frame<'_>,
    root: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let w = root.width.saturating_sub(6).clamp(28, 84).min(root.width);
    let h = root.height.saturating_sub(6).clamp(8, 18).min(root.height);
    let rect = Rect::new(
        root.x + root.width.saturating_sub(w) / 2,
        root.y + root.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);

    let bg = if pal.no_color {
        Color::Reset
    } else {
        pal.card_surface_bg
    };
    if !pal.no_color && bg != Color::Reset {
        frame.render_widget(Block::default().style(Style::default().bg(bg)), rect);
    }

    let max_w = rect.width as usize;
    let filter_clean = sanitize_single_line(&state.sidebar_filter);
    let title = format!(
        " ◆ {} ",
        state
            .locale
            .session_modal_title(state.filtering_sidebar, &filter_clean)
    );

    frame.render_widget(
        Paragraph::new(hairline_header_line(
            &title,
            max_w,
            pal.focus_border,
            bg,
            pal.no_color,
        )),
        Rect::new(rect.x, rect.y, rect.width, 1),
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "─".repeat(max_w),
            with_bg(pal.pane_border(true), bg),
        ))),
        Rect::new(rect.x, rect.y + rect.height - 1, rect.width, 1),
    );

    let inner = Rect::new(
        rect.x + 1,
        rect.y + 1,
        rect.width.saturating_sub(2),
        rect.height.saturating_sub(2),
    );
    if inner.width < 4 || inner.height == 0 {
        return;
    }

    let inner_w = inner.width as usize;
    let visible = state.visible_sessions();
    let mut lines: Vec<Line<'static>> = Vec::new();
    let selected_idx = if visible.is_empty() {
        0
    } else {
        state.session_modal_idx.min(visible.len() - 1)
    };

    if visible.is_empty() {
        lines.push(Line::from(Span::styled(
            truncate_to_cols(state.locale.session_modal_empty(), inner_w, "…"),
            with_bg(pal.muted_text(), bg),
        )));
    } else {
        for (vis_idx, (_, s)) in visible.iter().enumerate() {
            let is_selected = vis_idx == selected_idx;
            let is_active = state.active_session_id.as_ref() == Some(&s.session_id);
            let unread = state.unread_approval_count(&s.session_id);
            let (status_glyph, status_color) = match s.status {
                SessionStatus::Running => ("●", pal.intent_success),
                SessionStatus::InterruptedAwaitingApproval => ("◐", pal.intent_warning),
                SessionStatus::Completed => ("✓", pal.focus_border),
                SessionStatus::Failed => ("✗", pal.intent_danger),
                SessionStatus::Paused => ("◌", pal.intent_accent),
                SessionStatus::Idle => ("○", pal.text_muted),
            };
            let badge = if unread > 0 {
                format!(" [!{unread}]")
            } else {
                String::new()
            };
            let branch_tag = s
                .branch
                .as_deref()
                .filter(|b| !b.is_empty())
                .map(|b| format!(" · git:{b}"))
                .unwrap_or_default();
            let cursor_mark = if is_selected { "▸ " } else { "  " };
            let active_star = if is_active { " *" } else { "" };
            let activity_tag = format!(" [{}]", format_session_relative_time_ms(s.updated_at_ms, state.locale, now_ms()));

            let fixed_w = display_width(cursor_mark)
                + display_width(status_glyph)
                + 1
                + display_width(active_star)
                + display_width(&activity_tag)
                + display_width(&badge);
            let remaining = inner_w.saturating_sub(fixed_w);
            let branch_clipped = if remaining > 24 && !branch_tag.is_empty() {
                truncate_to_cols(&branch_tag, remaining / 3, "…")
            } else {
                String::new()
            };
            let title_budget = remaining.saturating_sub(display_width(&branch_clipped));
            let clipped_title = truncate_to_cols(&s.title, title_budget, "…");

            let title_style = if is_selected {
                with_bg(
                    if pal.no_color {
                        Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
                    } else {
                        Style::default()
                            .fg(pal.focus_border)
                            .add_modifier(Modifier::BOLD)
                    },
                    bg,
                )
            } else if is_active {
                with_bg(
                    Style::default()
                        .fg(pal.text_primary)
                        .add_modifier(Modifier::BOLD),
                    bg,
                )
            } else {
                with_bg(pal.secondary_text(), bg)
            };

            let mut row = vec![
                Span::styled(cursor_mark, with_bg(pal.pane_border(is_selected), bg)),
                Span::styled(
                    status_glyph,
                    with_bg(
                        if pal.no_color {
                            Style::default()
                        } else {
                            Style::default().fg(status_color)
                        },
                        bg,
                    ),
                ),
                Span::styled(" ", with_bg(Style::default(), bg)),
                Span::styled(clipped_title, title_style),
            ];
            if !active_star.is_empty() {
                row.push(Span::styled(active_star, with_bg(pal.muted_text(), bg)));
            }
            row.push(Span::styled(activity_tag, with_bg(pal.muted_text(), bg)));
            if !branch_clipped.is_empty() {
                row.push(Span::styled(branch_clipped, with_bg(pal.muted_text(), bg)));
            }
            if !badge.is_empty() {
                row.push(Span::styled(
                    badge,
                    with_bg(
                        if pal.no_color {
                            Style::default().add_modifier(Modifier::BOLD)
                        } else {
                            Style::default()
                                .fg(pal.intent_warning)
                                .add_modifier(Modifier::BOLD)
                        },
                        bg,
                    ),
                ));
            }
            lines.push(Line::from(row));
        }
    }

    let scroll = (selected_idx.min(u16::MAX as usize) as u16)
        .saturating_add(1)
        .saturating_sub(inner.height);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
}

fn render_l1_approval_card(
    frame: &mut Frame<'_>,
    root: Rect,
    state: &TuiState,
    req: &ApprovalRequest,
    pal: TuiPalette,
) {
    let loc = state.locale;
    // Keep the composer and footer outside the approval overlay and clear region.
    let footer_h = if root.height >= 9 { 2 } else { 1 };
    let body_h = root.height.saturating_sub(1 + footer_h);
    let composer_h = compute_composer_height(body_h, &state.input);
    let overlay_h = root.height.saturating_sub(footer_h + composer_h).max(1);
    let overlay = Rect::new(root.x, root.y, root.width, overlay_h);
    let modal_w = overlay.width.saturating_sub(4).clamp(24, 90).min(overlay.width);
    let modal_h = overlay.height.saturating_sub(2).clamp(8, 22).min(overlay.height);
    let modal_x = overlay.x + overlay.width.saturating_sub(modal_w) / 2;
    let modal_y = overlay.y + overlay.height.saturating_sub(modal_h) / 2;
    let modal_rect = Rect::new(modal_x, modal_y, modal_w, modal_h);

    // Clear a one-cell safety margin, clipped to the non-composer overlay.
    let clear_x = modal_rect.x.saturating_sub(1).max(overlay.x);
    let clear_y = modal_rect.y.saturating_sub(1).max(overlay.y);
    let clear_right = modal_rect.right().saturating_add(1).min(overlay.right());
    let clear_bottom = modal_rect.bottom().saturating_add(1).min(overlay.bottom());
    frame.render_widget(
        Clear,
        Rect::new(
            clear_x,
            clear_y,
            clear_right.saturating_sub(clear_x),
            clear_bottom.saturating_sub(clear_y),
        ),
    );

    let bg = if pal.no_color {
        Color::Reset
    } else {
        pal.card_surface_bg
    };
    if !pal.no_color && bg != Color::Reset {
        frame.render_widget(Block::default().style(Style::default().bg(bg)), modal_rect);
    }

    let queue_total = state.unread_approval_count(&req.session_id).max(1);
    let ses_label = state
        .session_title(&req.session_id)
        .unwrap_or_else(|| req.session_id.as_str());
    let header = format!(
        " {} ",
        loc.l1_modal_header(queue_total, req.expected_state_rev, ses_label)
    );
    frame.render_widget(
        Paragraph::new(hairline_header_line(
            &header,
            modal_w as usize,
            pal.intent_warning,
            bg,
            pal.no_color,
        )),
        Rect::new(modal_rect.x, modal_rect.y, modal_rect.width, 1),
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "─".repeat(modal_w as usize),
            with_bg(
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(pal.intent_warning)
                },
                bg,
            ),
        ))),
        Rect::new(
            modal_rect.x,
            modal_rect.y + modal_rect.height - 1,
            modal_rect.width,
            1,
        ),
    );

    let inner = Rect::new(
        modal_rect.x + 1,
        modal_rect.y + 1,
        modal_rect.width.saturating_sub(2),
        modal_rect.height.saturating_sub(2),
    );
    if inner.width < 6 || inner.height < 3 {
        return;
    }

    let max_w = inner.width as usize;
    let total_rows = inner.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let label_cols = 10usize;
    let content_budget = max_w.saturating_sub(label_cols).max(1);

    if total_rows >= 8 {
        lines.push(Line::from(vec![
            Span::styled(
                truncate_to_cols(loc.l1_id_label(), max_w, ""),
                with_bg(pal.muted_text(), bg),
            ),
            Span::styled(
                truncate_to_cols(
                    &format!(
                        "{} · {}",
                        req.approval_id,
                        loc.config_risk_level_label(req.risk_level)
                    ),
                    content_budget,
                    "…",
                ),
                with_bg(pal.secondary_text(), bg),
            ),
        ]));
    }

    lines.push(Line::from(vec![
        Span::styled(
            truncate_to_cols(loc.l1_title_label(), max_w, ""),
            with_bg(
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.intent_warning)
                        .add_modifier(Modifier::BOLD)
                },
                bg,
            ),
        ),
        Span::styled(
            truncate_to_cols(&req.title, content_budget, "…"),
            with_bg(
                Style::default()
                    .fg(pal.text_primary)
                    .add_modifier(Modifier::BOLD),
                bg,
            ),
        ),
    ]));

    let max_summary_rows = total_rows.saturating_sub(5).clamp(1, 3);
    let summary_text = humanize_legacy_approval_summary(&req.summary);
    let summary_wrapped = wrap_lines_cjk(&summary_text, content_budget);
    let summary_clipped = summary_wrapped.len() > max_summary_rows;
    for (idx, mut wrapped) in summary_wrapped.into_iter().take(max_summary_rows).enumerate() {
        if summary_clipped && idx + 1 == max_summary_rows {
            let base = truncate_to_cols(&wrapped, content_budget.saturating_sub(1), "");
            wrapped = format!("{base}…");
        }
        let label = if idx == 0 {
            loc.l1_summary_label()
        } else {
            "          "
        };
        lines.push(Line::from(vec![
            Span::styled(
                truncate_to_cols(label, max_w, ""),
                with_bg(
                    if pal.no_color {
                        Style::default().add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(pal.intent_danger)
                    },
                    bg,
                ),
            ),
            Span::styled(wrapped, with_bg(Style::default().fg(pal.text_primary), bg)),
        ]));
    }

    let reserve_divider = usize::from(lines.len() + 2 <= total_rows);
    let diff_budget_rows = total_rows.saturating_sub(lines.len() + reserve_divider + 1);
    let diff_str = req.diff_preview.as_deref().unwrap_or("");
    let all_diff = render_compact_diff_localized(diff_str, max_w, pal, loc);
    let max_modal_scroll = all_diff
        .len()
        .saturating_sub(diff_budget_rows)
        .min(u16::MAX as usize) as u16;
    state.max_modal_diff_scroll.set(max_modal_scroll);
    let skip = (state.modal_diff_scroll.min(max_modal_scroll)) as usize;

    if reserve_divider > 0 {
        let divider_txt = if all_diff.len() > diff_budget_rows && diff_budget_rows > 0 {
            let start_ln = skip + 1;
            let end_ln = (skip + diff_budget_rows).min(all_diff.len());
            let tag = loc.l1_diff_scroll_tag(start_ln, end_ln, all_diff.len());
            let pad = max_w.saturating_sub(display_width(&tag));
            truncate_to_cols(&format!("{tag}{}", "─".repeat(pad)), max_w, "")
        } else {
            "─".repeat(max_w)
        };
        lines.push(Line::from(Span::styled(
            divider_txt,
            with_bg(pal.muted_text(), bg),
        )));
    }

    if diff_budget_rows > 0 {
        for diff_line in all_diff.into_iter().skip(skip).take(diff_budget_rows) {
            lines.push(diff_line);
        }
    }

    while lines.len() + 1 < total_rows {
        lines.push(Line::from(""));
    }
    lines.truncate(total_rows.saturating_sub(1));

    let bar_style = if pal.no_color {
        Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        Style::default()
            .fg(Color::Black)
            .bg(pal.intent_warning)
            .add_modifier(Modifier::BOLD)
    };
    lines.push(Line::from(Span::styled(
        truncate_to_cols(loc.l1_action_bar(), max_w, "…"),
        bar_style,
    )));

    frame.render_widget(Paragraph::new(lines), inner);
}

fn humanize_legacy_approval_summary(summary: &str) -> String {
    if summary.contains("`pty_exec` requires approval") {
        if summary.contains("outside the workspace") {
            "The assistant wants to run a terminal command outside the workspace boundary. Review the command below before allowing it to run.".to_string()
        } else {
            "The assistant wants to run a terminal command in the workspace. Review the command below before allowing it to run.".to_string()
        }
    } else {
        summary.to_string()
    }
}

fn render_keymap_help_card(
    frame: &mut Frame<'_>,
    root: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let w = root.width.saturating_sub(6).clamp(28, 84).min(root.width);
    let h = root.height.saturating_sub(4).clamp(8, 16).min(root.height);
    let rect = Rect::new(
        root.x + root.width.saturating_sub(w) / 2,
        root.y + root.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);

    let bg = if pal.no_color {
        Color::Reset
    } else {
        pal.card_surface_bg
    };
    if !pal.no_color && bg != Color::Reset {
        frame.render_widget(Block::default().style(Style::default().bg(bg)), rect);
    }

    let max_w = rect.width as usize;
    let title = format!(" ◆ {} ", state.locale.help_modal_title());
    frame.render_widget(
        Paragraph::new(hairline_header_line(
            &title,
            max_w,
            pal.focus_border,
            bg,
            pal.no_color,
        )),
        Rect::new(rect.x, rect.y, rect.width, 1),
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "─".repeat(max_w),
            with_bg(pal.pane_border(true), bg),
        ))),
        Rect::new(rect.x, rect.y + rect.height - 1, rect.width, 1),
    );

    let inner = Rect::new(
        rect.x + 1,
        rect.y + 1,
        rect.width.saturating_sub(2),
        rect.height.saturating_sub(2),
    );
    let inner_w = inner.width as usize;
    let lines: Vec<Line<'static>> = state
        .locale
        .help_modal_rows()
        .iter()
        .take(inner.height as usize)
        .map(|row| {
            Line::from(Span::styled(
                truncate_to_cols(row, inner_w, "…"),
                with_bg(Style::default().fg(pal.text_primary), bg),
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn connection_badge_and_color(
    conn: &ConnectionStatus,
    loc: super::i18n::TuiLocale,
    pal: TuiPalette,
) -> (&'static str, Color) {
    match conn {
        ConnectionStatus::Connected { mode, .. } => {
            if mode == "loopback" {
                (loc.conn_loopback(), pal.focus_border)
            } else {
                (loc.conn_uds(), pal.intent_success)
            }
        }
        ConnectionStatus::Reconnecting { .. } => (loc.conn_reconnecting(), pal.intent_warning),
        ConnectionStatus::Connecting => (loc.conn_connecting(), pal.intent_warning),
        ConnectionStatus::Disconnected { .. } => (loc.conn_offline(), pal.intent_danger),
    }
}

fn toast_style(tone: ToastTone, pal: TuiPalette) -> Style {
    if pal.no_color {
        match tone {
            ToastTone::Positive => Style::default().add_modifier(Modifier::BOLD),
            ToastTone::Neutral => Style::default().add_modifier(Modifier::ITALIC),
            ToastTone::Danger => {
                Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            }
        }
    } else {
        let fg = match tone {
            ToastTone::Positive => pal.intent_success,
            ToastTone::Neutral => pal.intent_info,
            ToastTone::Danger => pal.intent_danger,
        };
        Style::default().fg(fg).add_modifier(Modifier::BOLD)
    }
}

fn with_bg(style: Style, bg: Color) -> Style {
    if bg == Color::Reset {
        style
    } else {
        style.bg(bg)
    }
}

fn padded_bar_line(
    bar: &str,
    content: &str,
    max_w: usize,
    bar_style: Style,
    content_style: Style,
    pad_style: Style,
) -> Line<'static> {
    let bw = display_width(bar);
    let cw = display_width(content);
    let pad = max_w.saturating_sub(bw + cw);
    Line::from(vec![
        Span::styled(bar.to_string(), bar_style),
        Span::styled(content.to_string(), content_style),
        Span::styled(" ".repeat(pad), pad_style),
    ])
}

fn tinted_full_line(text: &str, max_w: usize, style: Style, bg: Color) -> Line<'static> {
    let clipped = truncate_to_cols(text, max_w, "…");
    let pad = max_w.saturating_sub(display_width(&clipped));
    Line::from(vec![
        Span::styled(clipped, style),
        Span::styled(" ".repeat(pad), with_bg(Style::default(), bg)),
    ])
}

fn hairline_header_line(
    title: &str,
    max_w: usize,
    accent: Color,
    bg: Color,
    no_color: bool,
) -> Line<'static> {
    if max_w < 4 {
        return Line::from(Span::raw("─".repeat(max_w)));
    }
    let clipped = truncate_to_cols(title, max_w.saturating_sub(4).max(1), "…");
    let used = 2 + display_width(&clipped);
    let right_dashes = max_w.saturating_sub(used);
    let rule_style = with_bg(
        if no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(accent)
        },
        bg,
    );
    let title_style = with_bg(
        if no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(accent).add_modifier(Modifier::BOLD)
        },
        bg,
    );
    Line::from(vec![
        Span::styled("──", rule_style),
        Span::styled(clipped, title_style),
        Span::styled("─".repeat(right_dashes), rule_style),
    ])
}

fn compact_workspace_label(raw: &str, max_cols: usize) -> String {
    if display_width(raw) <= max_cols {
        return raw.to_string();
    }
    let trimmed = raw.trim_end_matches('/');
    if let Some(last) = trimmed.rsplit('/').next()
        && !last.is_empty()
    {
        let candidate = if raw.starts_with('~') {
            format!("~/…/{last}")
        } else {
            format!("…/{last}")
        };
        return truncate_to_cols(&candidate, max_cols, "…");
    }
    truncate_to_cols(raw, max_cols, "…")
}

#[cfg(test)]
mod tests {
    use super::{localized_recommended_label, localized_tool_display_name};
    use crate::tui::i18n::TuiLocale;

    #[test]
    fn recommended_option_labels_render_as_localized_badges() {
        assert_eq!(
            localized_recommended_label("Use RWI (Recommended)", TuiLocale::EnUs),
            "Use RWI [Recommended]"
        );
        assert_eq!(
            localized_recommended_label("使用 RWI (Recommended)", TuiLocale::ZhCn),
            "使用 RWI [推荐]"
        );
    }

    #[test]
    fn tool_wire_names_render_as_human_readable_localized_titles() {
        assert_eq!(
            localized_tool_display_name(
                "mcp__nexus-computer-use__computer_use_call",
                TuiLocale::EnUs
            ),
            "Computer Use"
        );
        assert_eq!(
            localized_tool_display_name("fs_edit_cas", TuiLocale::EnUs),
            "CAS file edit"
        );
        assert_eq!(
            localized_tool_display_name("pty_exec", TuiLocale::ZhCn),
            "执行终端命令"
        );
    }
}

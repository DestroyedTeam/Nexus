//! Ratatui layout & widget rendering guided by UI Quality OS v0.15.0:
//! - Strict `NO_COLOR` compliance (`Color::Reset` + `BOLD`/`DIM`/`REVERSED` semantic cues)
//! - Narrow-viewport active-pane swap so focus (`BorderType::Thick` + `◆`) never vanishes
//! - Priority width budgeting in both top header (Toast first) and bottom footer (Key hints first)
//! - Clamped scroll bounds with truthful indicators (`[↑+N · G回底]`, `[Diff X..Y/Z · j/k滚审]`)

use nexus_types::{ApprovalRequest, SessionStatus};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};

use crate::transport::ConnectionStatus;
use super::diff_highlight::render_compact_diff_with_palette;
use super::state::{PaneFocus, SessionViewProjection, ToastTone, TranscriptEntry, TuiState};
use super::text_width::{
    compute_input_viewport, display_width, sanitize_single_line, truncate_to_cols, wrap_lines_cjk,
};
use super::theme::TuiPalette;

/// Computes the exact inner `(rows, cols)` of the `PtyPane` for a given root terminal `Rect`
/// so `vt100::Parser` dimensions match the rendered viewport without right-edge clipping.
pub fn compute_pty_inner_size(root: Rect) -> (u16, u16) {
    if root.width < 12 || root.height < 5 {
        return (2, 8);
    }
    let footer_h = if root.height >= 12 { 2 } else { 1 };
    let body = Rect::new(
        root.x,
        root.y + 1,
        root.width,
        root.height.saturating_sub(1 + footer_h),
    );
    let pty_rect = if body.width >= 94 && body.height >= 10 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(26),
                Constraint::Min(34),
                Constraint::Percentage(36),
            ])
            .split(body);
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
            .split(cols[2])[1]
    } else if body.width >= 62 && body.height >= 9 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(22), Constraint::Min(30)])
            .split(body);
        let right = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(cols[1]);
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(right[1])[1]
    } else {
        let input_h = if body.height >= 7 { 3 } else { 1 };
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
    let pal = TuiPalette::resolve();
    render_tui_with_palette(frame, state, pal);
}

pub fn render_tui_with_palette(frame: &mut Frame<'_>, state: &TuiState, pal: TuiPalette) {
    let root = frame.area();
    if root.width < 12 || root.height < 5 {
        let tiny = Paragraph::new(truncate_to_cols(
            "Nexus TUI (resize window)",
            root.width as usize,
            "",
        ))
        .style(Style::default().fg(pal.focus_border));
        frame.render_widget(tiny, root);
        return;
    }

    let footer_h = if root.height >= 12 { 2 } else { 1 };
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(footer_h),
        ])
        .split(root);

    render_top_bar(frame, vertical[0], state, pal);
    render_body_panes(frame, vertical[1], state, pal);
    render_bottom_telemetry(frame, vertical[2], state, pal);

    if let Some(approval) = &state.active_approval {
        render_l1_approval_modal(frame, root, state, approval, pal);
    } else if state.show_help {
        render_keymap_help_modal(frame, root, pal);
    }
}

fn render_top_bar(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let max_cols = area.width as usize;
    let (conn_badge, conn_color) = match &state.connection {
        ConnectionStatus::Connected { mode, .. } => {
            if mode == "loopback" {
                ("● LOOPBACK", pal.focus_border)
            } else {
                ("● UDS LIVE", pal.intent_success)
            }
        }
        ConnectionStatus::Reconnecting { attempt, .. } => (
            if *attempt <= 1 {
                "↻ RECONNECT"
            } else {
                "↻ CATCHUP"
            },
            pal.intent_warning,
        ),
        ConnectionStatus::Connecting => ("◌ CONNECTING", pal.intent_warning),
        ConnectionStatus::Disconnected { .. } => ("○ OFFLINE", pal.intent_danger),
    };

    let prefix_cols = 8 + display_width(conn_badge);

    // Reserve space for Toast FIRST so `✓ Approved on Nexus.app` is never clipped.
    let toast_budget = max_cols.saturating_sub(prefix_cols + 3);
    let rendered_toast = state.toast.as_ref().and_then(|t| {
        if toast_budget < 6 {
            None
        } else {
            let txt = truncate_to_cols(&t.message, toast_budget.min(42), "…");
            Some((txt, t.tone))
        }
    });
    let toast_total_cols = rendered_toast
        .as_ref()
        .map(|(txt, _)| 3 + display_width(txt))
        .unwrap_or(0);

    // Discoverability cue `[?:帮助]` when room permits and no toast occupies the slot
    let help_cue = if rendered_toast.is_none()
        && max_cols >= prefix_cols + 24
    {
        Some("[?:帮助]")
    } else {
        None
    };
    let help_cols = help_cue.map(|h| 3 + display_width(h)).unwrap_or(0);

    let branch_info = state
        .active_summary()
        .map(|s| match s.branch.as_deref() {
            Some(b) if !b.is_empty() => format!("{} · ⎇ {b}", s.project_id),
            _ => s.project_id.to_string(),
        })
        .unwrap_or_else(|| "dev.nexus.harness".to_string());

    let branch_budget =
        max_cols.saturating_sub(prefix_cols + toast_total_cols + help_cols + 3);

    let mut spans = vec![
        Span::styled(" NEXUS ", pal.brand_pill()),
        Span::raw(" "),
        Span::styled(
            conn_badge,
            Style::default().fg(conn_color).add_modifier(Modifier::BOLD),
        ),
    ];

    if branch_budget >= 6 {
        spans.push(Span::styled(" │ ", Style::default().fg(pal.text_muted)));
        spans.push(Span::styled(
            truncate_to_cols(&branch_info, branch_budget, "…"),
            Style::default().fg(pal.text_secondary),
        ));
    }

    if let Some((toast_txt, tone)) = rendered_toast {
        spans.push(Span::styled(" │ ", Style::default().fg(pal.text_muted)));
        let toast_style = if pal.no_color {
            match tone {
                ToastTone::Positive => Style::default().add_modifier(Modifier::BOLD),
                ToastTone::Neutral => Style::default().add_modifier(Modifier::ITALIC),
                ToastTone::Danger => Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            }
        } else {
            let fg = match tone {
                ToastTone::Positive => pal.intent_success,
                ToastTone::Neutral => pal.intent_info,
                ToastTone::Danger => pal.intent_danger,
            };
            Style::default().fg(fg).add_modifier(Modifier::BOLD)
        };
        spans.push(Span::styled(toast_txt, toast_style));
    } else if let Some(h) = help_cue {
        spans.push(Span::styled(" │ ", Style::default().fg(pal.text_muted)));
        spans.push(Span::styled(h, Style::default().fg(pal.text_muted)));
    }

    let bar = Paragraph::new(Line::from(spans)).style(Style::default().bg(pal.surface_header_bg));
    frame.render_widget(bar, area);
}

fn render_body_panes(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    if area.width >= 94 && area.height >= 10 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(26),
                Constraint::Min(34),
                Constraint::Percentage(36),
            ])
            .split(area);

        render_sidebar(frame, cols[0], state, pal);
        render_center_column(frame, cols[1], state, pal);

        let right_split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
            .split(cols[2]);
        render_diff_pane(frame, right_split[0], state, pal);
        render_pty_pane(frame, right_split[1], state, pal);
    } else if area.width >= 62 && area.height >= 9 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(22), Constraint::Min(30)])
            .split(area);
        render_sidebar(frame, cols[0], state, pal);

        let right = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(cols[1]);
        render_center_column(frame, right[0], state, pal);

        let bottom_split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(right[1]);
        render_diff_pane(frame, bottom_split[0], state, pal);
        render_pty_pane(frame, bottom_split[1], state, pal);
    } else {
        // Narrow single-column mode: swap upper slot to whichever non-Input pane is focused
        // so focus (`Thick` border + `◆`) NEVER vanishes off-screen and all 5 panes remain usable!
        let input_h = if area.height >= 7 { 3 } else { 1 };
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(2), Constraint::Length(input_h)])
            .split(area);
        match state.focus {
            PaneFocus::Sidebar => render_sidebar(frame, split[0], state, pal),
            PaneFocus::DiffPane => render_diff_pane(frame, split[0], state, pal),
            PaneFocus::PtyPane => render_pty_pane(frame, split[0], state, pal),
            PaneFocus::Transcript | PaneFocus::Input => {
                render_transcript_pane(frame, split[0], state, pal);
            }
        }
        render_input_box(frame, split[1], state, pal);
    }
}

fn build_pane_block(title: &str, area_w: u16, focused: bool, pal: TuiPalette) -> Block<'static> {
    let marker = if focused { "◆ " } else { "" };
    let decorated = format!(" {marker}{title} ");
    let clipped = truncate_to_cols(&decorated, area_w.saturating_sub(2) as usize, "…");
    Block::default()
        .title(clipped)
        .borders(Borders::ALL)
        .border_type(if focused {
            BorderType::Thick
        } else {
            BorderType::Rounded
        })
        .border_style(pal.pane_border(focused))
}

fn render_sidebar(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let focused = state.focus == PaneFocus::Sidebar;
    let raw_title = if state.filtering_sidebar {
        format!("1·会话 /{}▏", sanitize_single_line(&state.sidebar_filter))
    } else if !state.sidebar_filter.is_empty() {
        format!(
            "1·会话 [/{} · Esc清]",
            sanitize_single_line(&state.sidebar_filter)
        )
    } else {
        "1·会话 Sessions".to_string()
    };
    let block = build_pane_block(&raw_title, area.width, focused, pal);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 4 || inner.height == 0 {
        return;
    }
    let max_w = inner.width as usize;
    let visible = state.visible_sessions();
    let mut lines = Vec::new();
    let mut active_vis_pos: usize = 0;

    if visible.is_empty() {
        lines.push(Line::from(Span::styled(
            truncate_to_cols(" (无匹配会话 · n 新建)", max_w, "…"),
            Style::default().fg(pal.text_muted),
        )));
    } else {
        for (vis_idx, (_, s)) in visible.iter().enumerate() {
            let is_active = state.active_session_id.as_ref() == Some(&s.session_id);
            if is_active {
                active_vis_pos = vis_idx;
            }
            let unread = state.unread_approval_count(&s.session_id);
            let (status_glyph, status_color) = match s.status {
                SessionStatus::Running => ("●", pal.intent_success),
                SessionStatus::InterruptedAwaitingApproval => ("◐", pal.intent_warning),
                SessionStatus::Completed => ("✓", pal.focus_border),
                SessionStatus::Failed => ("✗", pal.intent_danger),
                SessionStatus::Paused => ("◌", pal.intent_accent),
                SessionStatus::Idle => ("○", pal.text_secondary),
            };
            let badge = if unread > 0 {
                format!("[!{unread}]")
            } else {
                String::new()
            };
            let prefix = if is_active { "▸" } else { " " };
            let fixed_cols =
                display_width(prefix) + display_width(status_glyph) + 1 + display_width(&badge);
            let title_budget = max_w.saturating_sub(fixed_cols);
            let clipped_title = truncate_to_cols(&s.title, title_budget, "…");

            let mut row_spans = vec![
                Span::styled(
                    prefix,
                    Style::default()
                        .fg(pal.focus_border)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(status_glyph, Style::default().fg(status_color)),
                Span::raw(" "),
                Span::styled(
                    clipped_title,
                    if is_active {
                        Style::default()
                            .fg(pal.text_primary)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(pal.text_secondary)
                    },
                ),
            ];
            if !badge.is_empty() {
                row_spans.push(Span::styled(
                    badge,
                    Style::default()
                        .fg(pal.intent_warning)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            lines.push(Line::from(row_spans));

            let sub = match s.branch.as_deref() {
                Some(b) if !b.is_empty() => format!(
                    "  {} ⎇{b}",
                    truncate_to_cols(s.project_id.as_str(), 8, "")
                ),
                _ => format!("  {}", truncate_to_cols(s.project_id.as_str(), max_w.saturating_sub(2), "…")),
            };
            lines.push(Line::from(Span::styled(
                truncate_to_cols(&sub, max_w, "…"),
                Style::default().fg(pal.text_muted),
            )));
        }
    }

    // Auto-scroll Sidebar vertically so both rows of `active_vis_pos` remain inside `inner.height`!
    let item_bottom = (active_vis_pos * 2 + 2) as u16;
    let row_scroll = item_bottom.saturating_sub(inner.height);
    frame.render_widget(Paragraph::new(lines).scroll((row_scroll, 0)), inner);
}

fn render_center_column(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let input_h = if area.height >= 7 { 3 } else { 1 };
    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(2), Constraint::Length(input_h)])
        .split(area);

    render_transcript_pane(frame, split[0], state, pal);
    render_input_box(frame, split[1], state, pal);
}

fn render_transcript_pane(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let collapsed = state
        .active_view()
        .map(|v| v.reasoning_collapsed)
        .unwrap_or(false);
    let inner_probe = Block::default().borders(Borders::ALL).inner(area);
    let max_w = inner_probe.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    if max_w >= 2 {
        if let Some(view) = state.active_view() {
            for (idx, entry) in view.messages.iter().enumerate() {
                if idx > 0 && matches!(entry, TranscriptEntry::UserPrompt(_)) {
                    lines.push(Line::from(""));
                }
                match entry {
                    TranscriptEntry::Milestone(text) => {
                        for wrapped in wrap_lines_cjk(&format!("◈ {text}"), max_w) {
                            lines.push(Line::from(Span::styled(
                                wrapped,
                                Style::default().fg(pal.focus_border),
                            )));
                        }
                    }
                    TranscriptEntry::UserPrompt(prompt) => {
                        let body_w = max_w.saturating_sub(2);
                        if body_w == 0 {
                            lines.push(Line::from("❯"));
                        } else {
                            for (i, wrapped) in
                                wrap_lines_cjk(prompt, body_w).into_iter().enumerate()
                            {
                                let prefix = if i == 0 { "❯ " } else { "  " };
                                lines.push(Line::from(vec![
                                    Span::styled(
                                        prefix,
                                        Style::default()
                                            .fg(pal.intent_info)
                                            .add_modifier(Modifier::BOLD),
                                    ),
                                    Span::styled(
                                        wrapped,
                                        Style::default()
                                            .fg(pal.text_primary)
                                            .add_modifier(Modifier::BOLD),
                                    ),
                                ]));
                            }
                        }
                    }
                    TranscriptEntry::Reasoning { text, streaming } => {
                        if view.reasoning_collapsed {
                            let summary = format!(
                                "▸ Reasoning (已折叠 · {} chars{})",
                                text.chars().count(),
                                if *streaming { " · 思考中…" } else { "" }
                            );
                            lines.push(Line::from(Span::styled(
                                truncate_to_cols(&summary, max_w, "…"),
                                Style::default()
                                    .fg(pal.text_muted)
                                    .add_modifier(Modifier::ITALIC),
                            )));
                        } else {
                            let tag = if *streaming {
                                "▾ Reasoning · 实时思考流▍"
                            } else {
                                "▾ Reasoning"
                            };
                            lines.push(Line::from(Span::styled(
                                truncate_to_cols(tag, max_w, "…"),
                                Style::default()
                                    .fg(pal.intent_accent)
                                    .add_modifier(Modifier::ITALIC),
                            )));
                            let body_w = max_w.saturating_sub(2);
                            if body_w > 0 {
                                for wrapped in wrap_lines_cjk(text, body_w) {
                                    lines.push(Line::from(vec![
                                        Span::styled(
                                            "│ ",
                                            Style::default().fg(pal.text_muted),
                                        ),
                                        Span::styled(
                                            wrapped,
                                            Style::default()
                                                .fg(pal.text_secondary)
                                                .add_modifier(Modifier::ITALIC),
                                        ),
                                    ]));
                                }
                            }
                        }
                    }
                    TranscriptEntry::Assistant { text, streaming } => {
                        let body = if *streaming {
                            format!("{text}▍")
                        } else {
                            text.clone()
                        };
                        for wrapped in wrap_lines_cjk(&body, max_w) {
                            lines.push(Line::from(Span::styled(
                                wrapped,
                                Style::default().fg(pal.text_primary),
                            )));
                        }
                    }
                    TranscriptEntry::ApprovalResolutionNotice {
                        message,
                        tone,
                        ..                    } => {
                        let notice_style = if pal.no_color {
                            match tone {
                                ToastTone::Positive => {
                                    Style::default().add_modifier(Modifier::BOLD)
                                }
                                ToastTone::Neutral => {
                                    Style::default().add_modifier(Modifier::ITALIC)
                                }
                                ToastTone::Danger => Style::default()
                                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                            }
                        } else {
                            let fg = match tone {
                                ToastTone::Positive => pal.intent_success,
                                ToastTone::Neutral => pal.intent_info,
                                ToastTone::Danger => pal.intent_danger,
                            };
                            Style::default().fg(fg).add_modifier(Modifier::BOLD)
                        };
                        for wrapped in wrap_lines_cjk(message, max_w) {
                            lines.push(Line::from(Span::styled(wrapped, notice_style)));
                        }
                    }
                }
            }
        } else {
            lines.push(Line::from(Span::styled(
                truncate_to_cols("等待连接或按 n 新建会话…", max_w, "…"),
                Style::default().fg(pal.text_muted),
            )));
        }
    }

    let visible_h = inner_probe.height as usize;
    let auto_offset = lines.len().saturating_sub(visible_h) as u16;
    let effective_scroll_back = state
        .active_view()
        .map(|v| {
            v.max_transcript_scroll.set(auto_offset);
            v.transcript_scroll.min(auto_offset)
        })
        .unwrap_or(0);

    let scroll_hint = if effective_scroll_back > 0 {
        format!(" · ↑+{effective_scroll_back} [G回底]")
    } else {
        String::new()
    };
    let header = format!(
        "2·消息流 Transcript [r:{}思考]{}",
        if collapsed { "展开" } else { "折叠" },
        scroll_hint
    );
    let block = build_pane_block(
        &header,
        area.width,
        state.focus == PaneFocus::Transcript,
        pal,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 2 || inner.height == 0 {
        return;
    }
    let scroll_top = auto_offset.saturating_sub(effective_scroll_back);
    frame.render_widget(Paragraph::new(lines).scroll((scroll_top, 0)), inner);
}

fn render_input_box(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let input_focused = state.focus == PaneFocus::Input;
    let cursor_active = input_focused && state.active_approval.is_none() && !state.show_help;

    if area.height < 3 {
        let (prefix, pfx_cols, style) = if input_focused {
            (
                "◆❯ ",
                3usize,
                Style::default()
                    .fg(pal.text_primary)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (
                " ❯ ",
                3usize,
                Style::default()
                    .fg(pal.text_secondary)
                    .add_modifier(Modifier::DIM),
            )
        };
        let body_w = (area.width as usize).saturating_sub(pfx_cols);
        let vp = compute_input_viewport(&state.input, state.input_cursor, body_w);
        frame.render_widget(
            Paragraph::new(format!("{prefix}{}", vp.visible)).style(style),
            area,
        );
        if cursor_active && area.width as usize > pfx_cols {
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

    let inner_w = area.width.saturating_sub(2) as usize;
    let vp = compute_input_viewport(&state.input, state.input_cursor, inner_w);
    let overflow_tag = match (vp.has_left_overflow, vp.has_right_overflow) {
        (true, true) => " ‹…›",
        (true, false) => " ‹…",
        (false, true) => " …›",
        (false, false) => "",
    };
    let title = format!("5·输入 Prompt [Enter发送 · Esc→?]{overflow_tag}");
    let block = build_pane_block(&title, area.width, input_focused, pal);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let max_w = inner.width as usize;
    if state.input.is_empty() && !input_focused {
        let placeholder = Span::styled(
            truncate_to_cols("按 i 聚焦输入框向 nexusd 提交指令…", max_w, "…"),
            Style::default().fg(pal.text_muted),
        );
        frame.render_widget(Paragraph::new(Line::from(placeholder)), inner);
        return;
    }

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            vp.visible,
            Style::default().fg(pal.text_primary),
        ))),
        inner,
    );

    if cursor_active {
        frame.set_cursor_position((inner.x + vp.cursor_col_offset, inner.y));
    }
}

fn render_diff_pane(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let inner_probe = Block::default().borders(Borders::ALL).inner(area);
    let diff_src = state
        .active_view()
        .map(|v| v.diff_preview.as_str())
        .unwrap_or("");
    let lines = if inner_probe.width >= 2 {
        render_compact_diff_with_palette(diff_src, inner_probe.width as usize, pal)
    } else {
        Vec::new()
    };

    let max_scroll = lines
        .len()
        .saturating_sub(inner_probe.height as usize) as u16;
    let effective_scroll = state
        .active_view()
        .map(|v| {
            v.max_diff_scroll.set(max_scroll);
            v.diff_scroll.min(max_scroll)
        })
        .unwrap_or(0);

    let title = if effective_scroll > 0 {
        format!("3·变更 Diff [+{effective_scroll}/{max_scroll} · g回顶]")
    } else if max_scroll > 0 {
        format!("3·紧凑变更 Diff [共{}行]", lines.len())
    } else {
        "3·紧凑变更 Diff".to_string()
    };
    let block = build_pane_block(&title, area.width, state.focus == PaneFocus::DiffPane, pal);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 2 || inner.height == 0 {
        return;
    }
    frame.render_widget(
        Paragraph::new(lines).scroll((effective_scroll, 0)),
        inner,
    );
}

fn render_pty_pane(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let block = build_pane_block(
        "4·终端 PTY (vt100)",
        area.width,
        state.focus == PaneFocus::PtyPane,
        pal,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 2 || inner.height == 0 {
        return;
    }
    let lines = if let Some(view) = state.active_view() {
        project_vt100_screen(view, inner.height, inner.width, pal)
    } else {
        vec![Line::from(Span::styled(
            truncate_to_cols("$ (idle)", inner.width as usize, ""),
            Style::default().fg(pal.text_muted),
        ))]
    };
    frame.render_widget(Paragraph::new(lines), inner);
}

fn project_vt100_screen(
    view: &SessionViewProjection,
    max_rows: u16,
    max_cols: u16,
    pal: TuiPalette,
) -> Vec<Line<'static>> {
    let screen = view.pty_parser.screen();
    let (scr_rows, scr_cols) = screen.size();
    if scr_rows == 0 || scr_cols == 0 || max_rows == 0 || max_cols == 0 {
        return Vec::new();
    }

    let rows_to_draw = scr_rows.min(max_rows);
    let cols_to_draw = scr_cols.min(max_cols);
    let (cursor_r, _) = screen.cursor_position();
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
                style = style.fg(map_vt100_color(cell.fgcolor(), pal.text_secondary));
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
    out_lines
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

fn context_key_hints(state: &TuiState) -> &'static str {
    if state.active_approval.is_some() {
        "[y]批准本次 [a]本会话批准 [n/Esc]拒绝 [j/k]滚审Diff"
    } else if state.show_help {
        "[?/Esc/q]关闭帮助浮层"
    } else if state.filtering_sidebar {
        "[Enter]确认过滤 [Esc]清空退出 [Backspace]删字"
    } else {
        match state.focus {
            PaneFocus::Input => "[Enter]发送 [Esc]浏览/?帮助 [Tab]切窗格 [Alt+1..5]直达",
            PaneFocus::Sidebar => "[j/k]选会话 [/]搜索 [n]新建 [i]输入 [?]帮助 [q]退出",
            PaneFocus::Transcript => "[j/k]滚动 [g/G]顶/底 [r]思考 [i]输入 [?]帮助 [q]退出",
            PaneFocus::DiffPane => "[j/k]滚Diff [g/G]顶/底 [r]思考 [i]输入 [?]帮助 [q]退出",
            PaneFocus::PtyPane => "[Tab]切窗格 [r]折叠思考 [i]输入 [?]帮助 [q]退出",
        }
    }
}

fn render_bottom_telemetry(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let max_cols = area.width as usize;
    let summary = state.active_summary();
    let rev = summary.map(|s| s.state_rev).unwrap_or(0);
    let ledger = summary.map(|s| s.last_ledger_seq).unwrap_or(0);

    let (graph_mode, node_name, node_status, capsules_str, tok_in, tok_out, cache_pct, ipc_ms) =
        if let Some(view) = state.active_view() {
            let m = &view.telemetry.metrics;
            let pct = if m.input_tokens > 0 {
                (m.cache_read_tokens as f64 / m.input_tokens as f64) * 100.0
            } else {
                0.0
            };
            let caps = if view.telemetry.subagents.is_empty() {
                "SubAgents: idle".to_string()
            } else {
                view.telemetry
                    .subagents
                    .iter()
                    .map(|c| {
                        format!(
                            "◖{:?}: {} {}% · {}/{}t◗",
                            c.role, c.label, c.progress_pct, c.used_tokens, c.budget_tokens
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            (
                view.telemetry.graph_mode.as_str(),
                view.telemetry.current_node.as_str(),
                format!("{:?}", view.telemetry.node_status),
                caps,
                m.input_tokens,
                m.output_tokens,
                pct,
                m.ipc_catchup_ms,
            )
        } else {
            (
                "Fast-Loop",
                "ReasonNode ⇄ ActNode",
                "Idle".to_string(),
                "SubAgents: idle".to_string(),
                0,
                0,
                0.0,
                0,
            )
        };

    let row1_raw = format!(
        " StateGraph: {graph_mode} [{node_name}] ({node_status}) · rev#{rev} ledger#{ledger} │ {capsules_str}"
    );

    let hints = context_key_hints(state);
    let hints_w = display_width(hints);
    let metrics_str = if max_cols >= hints_w + 58 {
        format!(
            " Tokens: {tok_in} in / {tok_out} out │ Cache Hit: {cache_pct:.1}% │ IPC: {ipc_ms}ms"
        )
    } else {
        format!(" {tok_in}↓ {tok_out}↑ · Cache Hit: {cache_pct:.0}% · {ipc_ms}ms")
    };

    // Reserve priority for actionable context hints on narrow/medium terminals
    let row2_composed = if max_cols >= display_width(&metrics_str) + 3 + hints_w {
        format!("{metrics_str} │ {hints}")
    } else {
        let m_budget = max_cols.saturating_sub(hints_w + 4);
        if m_budget >= 14 {
            format!("{} │ {hints}", truncate_to_cols(&metrics_str, m_budget, "…"))
        } else {
            format!(" {hints}")
        }
    };

    if area.height >= 2 {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1)])
            .split(area);
        frame.render_widget(
            Paragraph::new(truncate_to_cols(&row1_raw, max_cols, "…")).style(
                Style::default()
                    .fg(pal.focus_border)
                    .bg(pal.surface_footer_upper_bg),
            ),
            rows[0],
        );
        frame.render_widget(
            Paragraph::new(truncate_to_cols(&row2_composed, max_cols, "…")).style(
                Style::default()
                    .fg(pal.text_secondary)
                    .bg(pal.surface_footer_lower_bg),
            ),
            rows[1],
        );
    } else {
        // On ultra-short 1-row footer, prioritize modal/filter hints when active
        let single = if state.active_approval.is_some() || state.filtering_sidebar {
            &row2_composed
        } else {
            &row1_raw
        };
        frame.render_widget(
            Paragraph::new(truncate_to_cols(single, max_cols, "…")).style(
                Style::default()
                    .fg(pal.focus_border)
                    .bg(pal.surface_footer_upper_bg),
            ),
            area,
        );
    }
}

fn render_l1_approval_modal(
    frame: &mut Frame<'_>,
    root: Rect,
    state: &TuiState,
    req: &ApprovalRequest,
    pal: TuiPalette,
) {
    let modal_w = root.width.saturating_sub(6).clamp(24, 84).min(root.width);
    let modal_h = root.height.saturating_sub(4).clamp(8, 22).min(root.height);
    let modal_x = root.x + root.width.saturating_sub(modal_w) / 2;
    let modal_y = root.y + root.height.saturating_sub(modal_h) / 2;
    let modal_rect = Rect::new(modal_x, modal_y, modal_w, modal_h);

    frame.render_widget(Clear, modal_rect);

    let queue_total = state.unread_approval_count(&req.session_id).max(1);
    let ses_label = state
        .session_title(&req.session_id)
        .unwrap_or_else(|| req.session_id.as_str());
    let header = truncate_to_cols(
        &format!(
            " ⚠ L1 敏感变更审批 (1/{queue_total} 待审 · rev#{} · {}) ",
            req.expected_state_rev, ses_label
        ),
        modal_w.saturating_sub(2) as usize,
        "…",
    );
    let block = Block::default()
        .title(header)
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .style(Style::default().bg(pal.surface_modal_bg))
        .border_style(
            Style::default()
                .fg(pal.intent_warning)
                .add_modifier(Modifier::BOLD),
        );
    let inner = block.inner(modal_rect);
    frame.render_widget(block, modal_rect);

    if inner.width < 6 || inner.height < 3 {
        return;
    }
    let max_w = inner.width as usize;
    let total_rows = inner.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    let label_cols = 10usize;
    let content_budget = max_w.saturating_sub(label_cols).max(1);

    lines.push(Line::from(vec![
        Span::styled(
            truncate_to_cols("变更标题: ", max_w, ""),
            Style::default()
                .fg(pal.intent_warning)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate_to_cols(&req.title, content_budget, "…"),
            Style::default()
                .fg(pal.text_primary)
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    let max_summary_rows = total_rows.saturating_sub(4).clamp(1, 4);
    let summary_wrapped = wrap_lines_cjk(&req.summary, content_budget);
    let summary_clipped = summary_wrapped.len() > max_summary_rows;
    for (idx, mut wrapped) in summary_wrapped.into_iter().take(max_summary_rows).enumerate() {
        if summary_clipped && idx + 1 == max_summary_rows {
            let base = truncate_to_cols(&wrapped, content_budget.saturating_sub(1), "");
            wrapped = format!("{base}…");
        }
        let label = if idx == 0 { "风险摘要: " } else { "          " };
        lines.push(Line::from(vec![
            Span::styled(
                truncate_to_cols(label, max_w, ""),
                Style::default().fg(pal.intent_danger),
            ),
            Span::styled(wrapped, Style::default().fg(pal.text_primary)),
        ]));
    }

    let reserve_divider = usize::from(lines.len() + 2 <= total_rows);
    let diff_budget_rows = total_rows.saturating_sub(lines.len() + reserve_divider + 1);
    let diff_str = req.diff_preview.as_deref().unwrap_or("(no diff preview)");
    let all_diff = render_compact_diff_with_palette(diff_str, max_w, pal);
    let max_modal_scroll = all_diff.len().saturating_sub(diff_budget_rows) as u16;
    state.max_modal_diff_scroll.set(max_modal_scroll);
    let skip = (state.modal_diff_scroll.min(max_modal_scroll)) as usize;

    if reserve_divider > 0 {
        let divider_txt = if all_diff.len() > diff_budget_rows && diff_budget_rows > 0 {
            let start_ln = skip + 1;
            let end_ln = (skip + diff_budget_rows).min(all_diff.len());
            let tag = format!("── [Diff {start_ln}..{end_ln}/{} · j/k滚审] ", all_diff.len());
            let pad = max_w.saturating_sub(display_width(&tag));
            truncate_to_cols(&format!("{tag}{}", "─".repeat(pad)), max_w, "")
        } else {
            "─".repeat(max_w)
        };
        lines.push(Line::from(Span::styled(
            divider_txt,
            Style::default().fg(pal.text_muted),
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

    let action_bar =
        " [y] 批准本次  [a] 本会话批准  [n/Esc] 拒绝  [j/k] 滚审Diff (与 Nexus.app 实时互消) ";
    let bar_style = if pal.no_color {
        Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        Style::default()
            .fg(Color::Black)
            .bg(pal.intent_warning)
            .add_modifier(Modifier::BOLD)
    };
    lines.push(Line::from(Span::styled(
        truncate_to_cols(action_bar, max_w, "…"),
        bar_style,
    )));

    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_keymap_help_modal(frame: &mut Frame<'_>, root: Rect, pal: TuiPalette) {
    let w = root.width.saturating_sub(8).clamp(28, 70).min(root.width);
    let h = root.height.saturating_sub(4).clamp(8, 17).min(root.height);
    let rect = Rect::new(
        root.x + root.width.saturating_sub(w) / 2,
        root.y + root.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    let block = build_pane_block("Nexus 键盘导航与快捷键 (?/Esc/q 关闭)", w, true, pal)
        .style(Style::default().bg(pal.surface_modal_bg));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let max_w = inner.width as usize;
    let entries = [
        "Tab / Shift+Tab   顺/逆序切换五大窗格焦点 (粗边框 ◆ 高亮)",
        "Alt+1..5 / 1..5   直达：1会话 · 2消息 · 3Diff · 4PTY · 5输入",
        "i / Esc           从任意窗格聚焦输入框 / 退出输入进入浏览态",
        "n / Ctrl+N        在会话栏按 n (或任意处 Ctrl+N) 新建会话",
        "r                 折叠或展开当前会话 Reasoning 思考过程块",
        "j/k · g/G         上下滚动消息或 Diff / g 跳顶部 · G 跳底部",
        "/ (会话栏)        使用 Nucleo 模糊检索 (Enter 确认 · Esc 清空)",
        "y / a / n (审批)  L1 敏感审批：批准本次 / 本会话批准 / 拒绝",
        "q / Ctrl+C        安全退出视图（后台 nexusd 会话零中断继续运行）",
    ];
    let lines: Vec<Line<'static>> = entries
        .iter()
        .take(inner.height as usize)
        .map(|row| {
            Line::from(Span::styled(
                truncate_to_cols(row, max_w, "…"),
                Style::default().fg(pal.text_primary),
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

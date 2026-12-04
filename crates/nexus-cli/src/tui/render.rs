//! Clean Claude-Code / Codex-style full-width Ratatui layout guided by UI Quality OS:
//! - Row `0`: Quiet 1-line header (` NEXUS ` · connection · project/branch · optional `● RWI` · right-aligned priority toast)
//! - Center: `100%` full-width calm conversation transcript + rounded bottom composer (`3..=6` rows),
//!   plus optional on-demand Diff (`Ctrl+D`) / interactive PTY (`Ctrl+P`) split drawer (`58%/42%` wide or bottom sheet `<96` cols)
//! - Row `H-1`: Calm 1-line status bar (active session + model slot + `Auto/Dark/Light · 中文/EN` + budgeted key hints)
//! - Zero fake telemetry (`ReasonNode ⇄ ActNode`, `KV Cache Hit`, `Pool Quota` completely purged)
//! - Strict `Auto` (`Color::Reset`), `Dark`, `Light`, and `NO_COLOR` parity

use nexus_types::{ApprovalRequest, SessionStatus};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};

use crate::transport::ConnectionStatus;
use super::diff_highlight::render_compact_diff_localized;
use super::state::{
    DrawerSlot, PaneFocus, SessionViewProjection, ToastTone, TranscriptEntry, TuiState,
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
    if root.width < 12 || root.height < 5 {
        return (2, 8);
    }
    let body = Rect::new(root.x, root.y + 1, root.width, root.height.saturating_sub(2));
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
    let pal = TuiPalette::resolve_for(state.theme_mode);
    render_tui_with_palette(frame, state, pal);
}

pub fn render_tui_with_palette(frame: &mut Frame<'_>, state: &TuiState, pal: TuiPalette) {
    let root = frame.area();

    // Paint explicit canvas surface ONLY for `Dark` / `Light` overrides; `Auto` and `NO_COLOR`
    // keep `Color::Reset` so the user's native terminal profile shines through cleanly!
    if !pal.no_color && pal.canvas_bg != Color::Reset {
        let canvas = Block::default().style(Style::default().bg(pal.canvas_bg).fg(pal.text_primary));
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

    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .split(root);

    render_top_bar(frame, vertical[0], state, pal);
    render_workspace_center(frame, vertical[1], state, pal);
    render_bottom_status_bar(frame, vertical[2], state, pal);

    if let Some(approval) = &state.active_approval {
        render_l1_approval_modal(frame, root, state, approval, pal);
    } else if state.show_session_modal {
        render_session_switcher_modal(frame, root, state, pal);
    } else if state.show_help {
        render_keymap_help_modal(frame, root, state, pal);
    }
}

fn render_top_bar(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let max_cols = area.width as usize;
    let loc = state.locale;

    let (conn_badge, conn_color) = match &state.connection {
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
    };

    let brand_txt = " NEXUS ";
    let prefix_min_cols = display_width(brand_txt) + 1 + display_width(conn_badge);

    // Priority 1 on right: active Toast (ensures `✓ Approved on Nexus.app` is NEVER clipped!)
    let right_budget = max_cols.saturating_sub(prefix_min_cols + 2);
    let rendered_toast = state.toast.as_ref().and_then(|t| {
        if right_budget < 6 {
            None
        } else {
            let txt = truncate_to_cols(&t.message, right_budget.min(48), "…");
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

    let rwi_txt = if state.rwi_active {
        Some(loc.rwi_active_badge())
    } else {
        None
    };
    let rwi_cols = rwi_txt
        .map(|r| 3 + display_width(r))
        .unwrap_or(0);

    let branch_info = state
        .active_summary()
        .map(|s| match s.branch.as_deref() {
            Some(b) if !b.is_empty() => format!("{} · git:{b}", s.project_id),
            _ => s.project_id.to_string(),
        })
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

    if let Some(rwi) = rwi_txt
        && used_left + rwi_cols + right_cols < max_cols
    {
        spans.push(Span::styled(" · ", pal.muted_text()));
        spans.push(Span::styled(
            rwi,
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default()
                    .fg(pal.intent_success)
                    .add_modifier(Modifier::BOLD)
            },
        ));
        used_left += rwi_cols;
    }

    let branch_budget = max_cols.saturating_sub(used_left + right_cols + 4);
    if branch_budget >= 6 {
        let clipped_branch = truncate_to_cols(&branch_info, branch_budget, "…");
        used_left += 3 + display_width(&clipped_branch);
        spans.push(Span::styled(" · ", pal.muted_text()));
        spans.push(Span::styled(clipped_branch, pal.secondary_text()));
    }

    if let Some((toast_txt, tone)) = rendered_toast {
        let toast_w = display_width(&toast_txt);
        let pad = max_cols.saturating_sub(used_left + toast_w + 1).max(1);
        spans.push(Span::raw(" ".repeat(pad)));
        let toast_style = if pal.no_color {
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
        };
        spans.push(Span::styled(toast_txt, toast_style));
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
        // Default: 100% full-width conversation + rounded bottom composer!
        render_conversation_and_composer(frame, area, state, pal);
        return;
    }

    if area.width >= 96 && area.height >= 6 {
        // Wide split: 58% Conversation/Composer on left + 42% active Drawer(s) on right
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
        // Narrow (< 96 cols): clean bottom sheet (or swap on very short terminals) so 80x24 stays crisp!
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
            render_composer_box(frame, split[1], state, pal);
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
    let logical_lines = input.split('\n').count().clamp(1, 4) as u16;
    let desired = (logical_lines + 2).clamp(3, 6);
    desired.min(area_h.saturating_sub(4).max(3))
}

fn render_conversation_and_composer(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let composer_h = compute_composer_height(area.height, &state.input);
    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(2), Constraint::Length(composer_h)])
        .split(area);

    render_transcript_surface(frame, split[0], state, pal);
    render_composer_box(frame, split[1], state, pal);
}

fn render_transcript_surface(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let loc = state.locale;
    let focused = state.focus == PaneFocus::Transcript;

    // Subtle 1-col horizontal margin on normal/wide terminals so full-width prose breathes calmly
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
        for entry in &view.messages {
            // Skip redundant "Session ready" milestone when the full welcome card is already shown
            if show_welcome
                && matches!(
                    entry,
                    TranscriptEntry::SemanticMilestone(super::state::SemanticMilestone::SessionCreated { .. })
                )
            {
                continue;
            }
            if !lines.is_empty() {
                lines.push(Line::from(""));
            }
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
                    let role_hdr = format!("› {}", loc.role_user());
                    lines.push(Line::from(Span::styled(
                        truncate_to_cols(&role_hdr, max_w, "…"),
                        if pal.no_color {
                            Style::default().add_modifier(Modifier::BOLD)
                        } else {
                            Style::default()
                                .fg(pal.intent_info)
                                .add_modifier(Modifier::BOLD)
                        },
                    )));
                    let body_w = max_w.saturating_sub(2).max(1);
                    for wrapped in wrap_lines_cjk(prompt, body_w) {
                        lines.push(Line::from(vec![
                            Span::styled(
                                "▎ ",
                                if pal.no_color {
                                    Style::default().add_modifier(Modifier::DIM)
                                } else {
                                    Style::default().fg(pal.intent_info)
                                },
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
                TranscriptEntry::Reasoning { text, streaming } => {
                    if view.reasoning_collapsed {
                        let summary =
                            loc.reasoning_collapsed_label(text.chars().count(), *streaming);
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
                                Span::styled("│ ", pal.muted_text()),
                                Span::styled(
                                    wrapped,
                                    pal.secondary_text().add_modifier(Modifier::ITALIC),
                                ),
                            ]));
                        }
                    }
                }
                TranscriptEntry::Assistant { text, streaming } => {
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
                    let body = if *streaming {
                        format!("{text}▍")
                    } else {
                        text.clone()
                    };
                    let body_w = max_w.saturating_sub(2).max(1);
                    for wrapped in wrap_lines_cjk(&body, body_w) {
                        lines.push(Line::from(vec![
                            Span::raw("  "),
                            Span::styled(wrapped, Style::default().fg(pal.text_primary)),
                        ]));
                    }
                }
                TranscriptEntry::ApprovalResolutionNotice { message, tone, .. } => {
                    let notice_style = if pal.no_color {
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
                    };
                    for wrapped in wrap_lines_cjk(message, max_w) {
                        lines.push(Line::from(Span::styled(wrapped, notice_style)));
                    }
                }
            }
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
    let auto_offset = lines.len().saturating_sub(visible_h) as u16;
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
            Paragraph::new(Line::from(Span::styled(
                focus_txt,
                pal.pane_border(true),
            ))),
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

fn render_composer_box(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let input_focused = state.focus == PaneFocus::Input;
    let cursor_active = input_focused
        && state.active_approval.is_none()
        && !state.show_session_modal
        && !state.show_help;
    let loc = state.locale;

    if area.height < 3 {
        let (prefix, pfx_cols, style) = if input_focused {
            (
                "◆ › ",
                4usize,
                Style::default()
                    .fg(pal.text_primary)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            ("  › ", 4usize, pal.secondary_text())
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

    let inner_probe = Block::default().borders(Borders::ALL).inner(area);
    let vp = compute_multiline_input_viewport(
        &state.input,
        state.input_cursor,
        inner_probe.width as usize,
        inner_probe.height as usize,
    );

    let line_tag = if vp.total_lines > 1 {
        format!(" · {}L", vp.total_lines)
    } else if vp.has_overflow {
        " · …".to_string()
    } else {
        String::new()
    };
    let title = format!(" › {}{line_tag}", loc.role_user());
    let block = build_pane_block(&title, area.width, input_focused, pal);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let max_w = inner.width as usize;

    if state.input.is_empty() {
        let placeholder = Span::styled(
            truncate_to_cols(loc.composer_placeholder(), max_w, "…"),
            pal.muted_text(),
        );
        frame.render_widget(Paragraph::new(Line::from(placeholder)), inner);
        if cursor_active {
            frame.set_cursor_position((inner.x, inner.y));
        }
        return;
    }

    let lines: Vec<Line<'static>> = vp
        .visible_lines
        .into_iter()
        .map(|row| Line::from(Span::styled(row, Style::default().fg(pal.text_primary))))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);

    if cursor_active {
        let cx = inner.x + vp.cursor_col_offset.min(inner.width.saturating_sub(1));
        let cy = inner.y + vp.cursor_row_offset.min(inner.height.saturating_sub(1));
        frame.set_cursor_position((cx, cy));
    }
}

fn build_pane_block(title: &str, area_w: u16, focused: bool, pal: TuiPalette) -> Block<'static> {
    let marker = if focused { "◆" } else { "" };
    let decorated = if marker.is_empty() {
        format!(" {} ", title.trim())
    } else {
        format!(" {marker} {} ", title.trim())
    };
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

fn render_diff_drawer(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let inner_probe = Block::default().borders(Borders::ALL).inner(area);
    let diff_src = state
        .active_view()
        .map(|v| v.diff_preview.as_str())
        .unwrap_or("");
    let lines = if inner_probe.width >= 2 {
        render_compact_diff_localized(diff_src, inner_probe.width as usize, pal, state.locale)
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

    let title = state
        .locale
        .diff_drawer_title(effective_scroll, max_scroll, lines.len());
    let block = build_pane_block(&title, area.width, state.focus == PaneFocus::Diff, pal);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 2 || inner.height == 0 {
        return;
    }
    frame.render_widget(Paragraph::new(lines).scroll((effective_scroll, 0)), inner);
}

fn render_pty_drawer(frame: &mut Frame<'_>, area: Rect, state: &TuiState, pal: TuiPalette) {
    let pty_focused = state.focus == PaneFocus::Pty;
    let title = state.locale.pty_drawer_title(pty_focused);
    let block = build_pane_block(title, area.width, pty_focused, pal);
    let inner = block.inner(area);
    frame.render_widget(block, area);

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

    let rel_r = cursor_r.saturating_sub(start_r).min(rows_to_draw.saturating_sub(1));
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

fn render_bottom_status_bar(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let max_cols = area.width as usize;
    let loc = state.locale;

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
    let mode_lang = format!(
        "{} · {}",
        state.theme_mode.status_tag(),
        loc.short_tag()
    );

    let right_str = if state.active_approval.is_some() {
        truncate_to_cols(loc.status_bar_approval_hints(), max_cols.saturating_sub(14), "…")
    } else if state.focus == PaneFocus::Pty {
        truncate_to_cols(loc.status_bar_pty_hints(), max_cols.saturating_sub(14), "…")
    } else {
        // Priority-budgeted shortcut hints (`^S`, `^D`, `^P`, `^L`, `?:`, `q`)
        let segments = loc.status_bar_hints(state.sessions.len());
        let max_hint_budget = max_cols.saturating_sub(24);
        let mut acc = String::new();
        for seg in segments {
            let candidate = if acc.is_empty() {
                seg
            } else {
                format!("{acc}  {seg}")
            };
            if display_width(&candidate) <= max_hint_budget {
                acc = candidate;
            } else {
                break;
            }
        }
        acc
    };

    let right_w = display_width(&right_str);
    let left_budget = max_cols.saturating_sub(right_w + 3);

    let meta_suffix = format!(" · {} · {mode_lang}", state.model_slot);
    let meta_w = display_width(&meta_suffix);
    let title_budget = left_budget
        .saturating_sub(3 + display_width(&unread_badge) + meta_w)
        .max(left_budget.saturating_sub(4 + display_width(&unread_badge)).min(18));

    let clipped_ses = truncate_to_cols(ses_title, title_budget, "…");
    let mut spans = vec![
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
    let mut used_left = 3 + display_width(&clipped_ses);

    if !unread_badge.is_empty() && used_left + display_width(&unread_badge) <= left_budget {
        used_left += display_width(&unread_badge);
        spans.push(Span::styled(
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

    if used_left + meta_w <= left_budget {
        used_left += meta_w;
        spans.push(Span::styled(meta_suffix, pal.muted_text()));
    } else {
        let short_meta = format!(" · {mode_lang}");
        if used_left + display_width(&short_meta) <= left_budget {
            used_left += display_width(&short_meta);
            spans.push(Span::styled(short_meta, pal.muted_text()));
        }
    }

    if !right_str.is_empty() && used_left + right_w < max_cols {
        let pad = max_cols.saturating_sub(used_left + right_w + 1).max(1);
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled(right_str, pal.muted_text()));
    }

    let mut bar_style = Style::default();
    if !pal.no_color && pal.surface_footer_bg != Color::Reset {
        bar_style = bar_style.bg(pal.surface_footer_bg);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bar_style), area);
}

fn render_session_switcher_modal(
    frame: &mut Frame<'_>,
    root: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let w = root.width.saturating_sub(8).clamp(28, 78).min(root.width);
    let h = root.height.saturating_sub(6).clamp(8, 20).min(root.height);
    let rect = Rect::new(
        root.x + root.width.saturating_sub(w) / 2,
        root.y + root.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);

    let filter_clean = sanitize_single_line(&state.sidebar_filter);
    let title = state
        .locale
        .session_modal_title(state.filtering_sidebar, &filter_clean);
    let mut block = build_pane_block(&title, w, true, pal).border_type(BorderType::Rounded);
    if !pal.no_color && pal.surface_modal_bg != Color::Reset {
        block = block.style(Style::default().bg(pal.surface_modal_bg));
    }
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    if inner.width < 4 || inner.height == 0 {
        return;
    }
    let max_w = inner.width as usize;
    let visible = state.visible_sessions();
    let mut lines: Vec<Line<'static>> = Vec::new();
    let selected_idx = if visible.is_empty() {
        0
    } else {
        state.session_modal_idx.min(visible.len() - 1)
    };

    if visible.is_empty() {
        lines.push(Line::from(Span::styled(
            truncate_to_cols(state.locale.session_modal_empty(), max_w, "…"),
            pal.muted_text(),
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

            let fixed_w = display_width(cursor_mark)
                + display_width(status_glyph)
                + 1
                + display_width(active_star)
                + display_width(&badge);
            let remaining = max_w.saturating_sub(fixed_w);
            let branch_clipped = if remaining > 24 && !branch_tag.is_empty() {
                truncate_to_cols(&branch_tag, remaining / 3, "…")
            } else {
                String::new()
            };
            let title_budget = remaining.saturating_sub(display_width(&branch_clipped));
            let clipped_title = truncate_to_cols(&s.title, title_budget, "…");

            let title_style = if is_selected {
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
                } else {
                    Style::default()
                        .fg(pal.focus_border)
                        .add_modifier(Modifier::BOLD)
                }
            } else if is_active {
                Style::default()
                    .fg(pal.text_primary)
                    .add_modifier(Modifier::BOLD)
            } else {
                pal.secondary_text()
            };

            let mut row = vec![
                Span::styled(cursor_mark, pal.pane_border(is_selected)),
                Span::styled(
                    status_glyph,
                    if pal.no_color {
                        Style::default()
                    } else {
                        Style::default().fg(status_color)
                    },
                ),
                Span::raw(" "),
                Span::styled(clipped_title, title_style),
            ];
            if !active_star.is_empty() {
                row.push(Span::styled(active_star, pal.muted_text()));
            }
            if !branch_clipped.is_empty() {
                row.push(Span::styled(branch_clipped, pal.muted_text()));
            }
            if !badge.is_empty() {
                row.push(Span::styled(
                    badge,
                    if pal.no_color {
                        Style::default().add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                            .fg(pal.intent_warning)
                            .add_modifier(Modifier::BOLD)
                    },
                ));
            }
            lines.push(Line::from(row));
        }
    }

    let scroll = (selected_idx as u16 + 1).saturating_sub(inner.height);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
}

fn render_l1_approval_modal(
    frame: &mut Frame<'_>,
    root: Rect,
    state: &TuiState,
    req: &ApprovalRequest,
    pal: TuiPalette,
) {
    let loc = state.locale;
    let modal_w = root.width.saturating_sub(6).clamp(24, 86).min(root.width);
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
        &loc.l1_modal_header(queue_total, req.expected_state_rev, ses_label),
        modal_w.saturating_sub(2) as usize,
        "…",
    );
    let mut block = Block::default()
        .title(header)
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(if pal.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(pal.intent_warning)
                .add_modifier(Modifier::BOLD)
        });
    if !pal.no_color && pal.surface_modal_bg != Color::Reset {
        block = block.style(Style::default().bg(pal.surface_modal_bg));
    }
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

    if total_rows >= 8 {
        lines.push(Line::from(vec![
            Span::styled(
                truncate_to_cols(loc.l1_id_label(), max_w, ""),
                pal.muted_text(),
            ),
            Span::styled(
                truncate_to_cols(
                    &format!("{} · {:?}", req.approval_id, req.risk_level),
                    content_budget,
                    "…",
                ),
                pal.secondary_text(),
            ),
        ]));
    }

    lines.push(Line::from(vec![
        Span::styled(
            truncate_to_cols(loc.l1_title_label(), max_w, ""),
            if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.intent_warning)
                    .add_modifier(Modifier::BOLD)
            },
        ),
        Span::styled(
            truncate_to_cols(&req.title, content_budget, "…"),
            Style::default()
                .fg(pal.text_primary)
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    let max_summary_rows = total_rows.saturating_sub(5).clamp(1, 3);
    let summary_wrapped = wrap_lines_cjk(&req.summary, content_budget);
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
                if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(pal.intent_danger)
                },
            ),
            Span::styled(wrapped, Style::default().fg(pal.text_primary)),
        ]));
    }

    let reserve_divider = usize::from(lines.len() + 2 <= total_rows);
    let diff_budget_rows = total_rows.saturating_sub(lines.len() + reserve_divider + 1);
    let diff_str = req.diff_preview.as_deref().unwrap_or("");
    let all_diff = render_compact_diff_localized(diff_str, max_w, pal, loc);
    let max_modal_scroll = all_diff.len().saturating_sub(diff_budget_rows) as u16;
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
        lines.push(Line::from(Span::styled(divider_txt, pal.muted_text())));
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

fn render_keymap_help_modal(
    frame: &mut Frame<'_>,
    root: Rect,
    state: &TuiState,
    pal: TuiPalette,
) {
    let w = root.width.saturating_sub(8).clamp(28, 76).min(root.width);
    let h = root.height.saturating_sub(4).clamp(8, 16).min(root.height);
    let rect = Rect::new(
        root.x + root.width.saturating_sub(w) / 2,
        root.y + root.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    let mut block =
        build_pane_block(state.locale.help_modal_title(), w, true, pal).border_type(BorderType::Rounded);
    if !pal.no_color && pal.surface_modal_bg != Color::Reset {
        block = block.style(Style::default().bg(pal.surface_modal_bg));
    }
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let max_w = inner.width as usize;
    let lines: Vec<Line<'static>> = state
        .locale
        .help_modal_rows()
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

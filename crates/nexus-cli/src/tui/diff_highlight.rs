//! Compact unified Diff parser with intra-line word diff highlighting (`similar`) and
//! lightweight syntax coloring for Ratatui (`Auto` / `Dark` / `Light` / `NO_COLOR` compliant).

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use similar::{ChangeTag, TextDiff};

use super::i18n::TuiLocale;
use super::syntax::{CodeLang, highlight_code_line};
use super::text_width::{display_width, truncate_to_cols};
use super::theme::TuiPalette;

pub fn render_compact_diff(diff_text: &str, max_cols: usize) -> Vec<Line<'static>> {
    render_compact_diff_with_palette(diff_text, max_cols, TuiPalette::resolve())
}

pub fn render_compact_diff_with_palette(
    diff_text: &str,
    max_cols: usize,
    pal: TuiPalette,
) -> Vec<Line<'static>> {
    render_compact_diff_localized(diff_text, max_cols, pal, TuiLocale::ZhCn)
}

/// Renders a unified diff string into compact, intra-line highlighted `Line`s bounded to `max_cols`.
pub fn render_compact_diff_localized(
    diff_text: &str,
    max_cols: usize,
    pal: TuiPalette,
    locale: TuiLocale,
) -> Vec<Line<'static>> {
    if max_cols == 0 {
        return Vec::new();
    }
    if diff_text.trim().is_empty() {
        return vec![Line::from(Span::styled(
            truncate_to_cols(locale.empty_diff_placeholder(), max_cols, "…"),
            pal.muted_text(),
        ))];
    }

    let raw_lines: Vec<String> = diff_text
        .lines()
        .map(|l| l.trim_end_matches('\r').replace('\t', "    "))
        .collect();

    let mut lines = Vec::new();
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;
    let mut active_lang = CodeLang::Rust;
    let mut idx = 0usize;

    while idx < raw_lines.len() {
        let raw = raw_lines[idx].as_str();

        if raw.starts_with("diff --git ") {
            idx += 1;
            continue;
        }
        if let Some(rest) = raw.strip_prefix("+++ ") {
            let clean = rest.strip_prefix("b/").unwrap_or(rest);
            active_lang = infer_lang_from_path(clean);
            let header = truncate_to_cols(&format!("── {clean} ──"), max_cols, "…");
            let st = if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default()
                    .fg(pal.focus_border)
                    .add_modifier(Modifier::BOLD)
            };
            lines.push(Line::from(Span::styled(header, st)));
            idx += 1;
            continue;
        }
        if raw.starts_with("--- ") {
            idx += 1;
            continue;
        }
        if raw.starts_with("@@") {
            if let Some((o, n)) = parse_hunk_numbers(raw) {
                old_ln = o;
                new_ln = n;
            }
            let hunk = truncate_to_cols(raw, max_cols, "…");
            let st = if pal.no_color {
                Style::default().add_modifier(Modifier::DIM | Modifier::ITALIC)
            } else {
                Style::default().fg(pal.intent_info)
            };
            lines.push(Line::from(Span::styled(hunk, st)));
            idx += 1;
            continue;
        }

        // Collect contiguous `-` followed by `+` blocks for intra-line word diffing!
        if raw.starts_with('-') {
            let del_start = idx;
            while idx < raw_lines.len()
                && raw_lines[idx].starts_with('-')
                && !raw_lines[idx].starts_with("--- ")
            {
                idx += 1;
            }
            let del_end = idx;
            let add_start = idx;
            while idx < raw_lines.len()
                && raw_lines[idx].starts_with('+')
                && !raw_lines[idx].starts_with("+++ ")
            {
                idx += 1;
            }
            let add_end = idx;

            let del_slice = &raw_lines[del_start..del_end];
            let add_slice = &raw_lines[add_start..add_end];
            let paired = del_slice.len().min(add_slice.len());

            for (di, del_raw) in del_slice.iter().enumerate() {
                let removed = del_raw.strip_prefix('-').unwrap_or(del_raw);
                let prefix = format_diff_prefix(&mut old_ln, '-', max_cols);
                let body_budget = max_cols.saturating_sub(display_width(&prefix));
                let pfx_style = if pal.no_color {
                    Style::default().add_modifier(Modifier::DIM)
                } else {
                    Style::default()
                        .fg(pal.intent_danger)
                        .add_modifier(Modifier::BOLD)
                };
                let mut spans = vec![Span::styled(prefix, pfx_style)];
                if di < paired {
                    let added_peer = add_slice[di].strip_prefix('+').unwrap_or(&add_slice[di]);
                    spans.extend(render_intraline_spans(
                        removed,
                        added_peer,
                        false,
                        body_budget,
                        pal,
                    ));
                } else {
                    let clipped = truncate_to_cols(removed, body_budget, "…");
                    if !clipped.is_empty() {
                        spans.extend(highlight_code_line(
                            &clipped,
                            active_lang,
                            pal.intent_danger,
                            Color::Reset,
                            pal,
                        ));
                    }
                }
                lines.push(Line::from(spans));
            }

            for (ai, add_raw) in add_slice.iter().enumerate() {
                let added = add_raw.strip_prefix('+').unwrap_or(add_raw);
                let prefix = format_diff_prefix(&mut new_ln, '+', max_cols);
                let body_budget = max_cols.saturating_sub(display_width(&prefix));
                let pfx_style = if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.intent_success)
                        .add_modifier(Modifier::BOLD)
                };
                let mut spans = vec![Span::styled(prefix, pfx_style)];
                if ai < paired {
                    let removed_peer = del_slice[ai].strip_prefix('-').unwrap_or(&del_slice[ai]);
                    spans.extend(render_intraline_spans(
                        removed_peer,
                        added,
                        true,
                        body_budget,
                        pal,
                    ));
                } else {
                    let clipped = truncate_to_cols(added, body_budget, "…");
                    if !clipped.is_empty() {
                        spans.extend(highlight_code_line(
                            &clipped,
                            active_lang,
                            pal.intent_success,
                            Color::Reset,
                            pal,
                        ));
                    }
                }
                lines.push(Line::from(spans));
            }
            continue;
        }

        if let Some(added) = raw.strip_prefix('+') {
            let prefix = format_diff_prefix(&mut new_ln, '+', max_cols);
            let body_budget = max_cols.saturating_sub(display_width(&prefix));
            let clipped = truncate_to_cols(added, body_budget, "…");
            let pfx_style = if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.intent_success)
                    .add_modifier(Modifier::BOLD)
            };
            let mut spans = vec![Span::styled(prefix, pfx_style)];
            if !clipped.is_empty() {
                spans.extend(highlight_code_line(
                    &clipped,
                    active_lang,
                    pal.intent_success,
                    Color::Reset,
                    pal,
                ));
            }
            lines.push(Line::from(spans));
        } else {
            let ctx = raw.strip_prefix(' ').unwrap_or(raw);
            let prefix_raw = if max_cols >= 10 && new_ln > 0 {
                let p = format!("{:>3}  ", new_ln);
                old_ln = old_ln.saturating_add(1);
                new_ln += 1;
                p
            } else {
                if new_ln > 0 {
                    old_ln = old_ln.saturating_add(1);
                    new_ln += 1;
                }
                "  ".to_string()
            };
            let prefix = truncate_to_cols(&prefix_raw, max_cols, "");
            let body_budget = max_cols.saturating_sub(display_width(&prefix));
            let clipped = truncate_to_cols(ctx, body_budget, "…");
            let mut spans = vec![Span::styled(prefix, pal.muted_text())];
            if !clipped.is_empty() {
                spans.extend(highlight_code_line(
                    &clipped,
                    active_lang,
                    pal.text_secondary,
                    Color::Reset,
                    pal,
                ));
            }
            lines.push(Line::from(spans));
        }
        idx += 1;
    }

    lines
}

fn format_diff_prefix(line_no: &mut u32, sign: char, max_cols: usize) -> String {
    let raw = if max_cols >= 10 && *line_no > 0 {
        let p = format!("{:>3}{sign} ", *line_no);
        *line_no += 1;
        p
    } else {
        if *line_no > 0 {
            *line_no += 1;
        }
        format!("{sign} ")
    };
    truncate_to_cols(&raw, max_cols, "")
}

fn render_intraline_spans(
    old_line: &str,
    new_line: &str,
    render_added_side: bool,
    max_cols: usize,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    if max_cols == 0 {
        return Vec::new();
    }
    let diff = TextDiff::from_words(old_line, new_line);
    let mut out = Vec::new();
    let mut used = 0usize;

    let base_fg = if render_added_side {
        pal.intent_success
    } else {
        pal.intent_danger
    };
    let emph_bg = if render_added_side {
        pal.diff_add_inline_bg
    } else {
        pal.diff_del_inline_bg
    };

    for change in diff.iter_all_changes() {
        let keep = match (render_added_side, change.tag()) {
            (_, ChangeTag::Equal) => Some(false),
            (true, ChangeTag::Insert) => Some(true),
            (false, ChangeTag::Delete) => Some(true),
            _ => None,
        };
        let Some(emphasized) = keep else {
            continue;
        };
        let val = change.value();
        if val.is_empty() {
            continue;
        }
        let rem = max_cols.saturating_sub(used);
        if rem == 0 {
            break;
        }
        let clipped = truncate_to_cols(val, rem, "…");
        used += display_width(&clipped);
        let style = if pal.no_color {
            if emphasized {
                Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default()
            }
        } else if emphasized {
            let mut st = Style::default().fg(base_fg).add_modifier(Modifier::BOLD);
            if emph_bg != Color::Reset {
                st = st.bg(emph_bg);
            }
            st
        } else {
            Style::default().fg(base_fg)
        };
        out.push(Span::styled(clipped, style));
    }
    out
}

fn infer_lang_from_path(path: &str) -> CodeLang {
    let ext = path.rsplit('.').next().unwrap_or("");
    CodeLang::from_fence_tag(ext)
}

fn parse_hunk_numbers(hunk: &str) -> Option<(u32, u32)> {
    let body = hunk.strip_prefix("@@ ")?;
    let end = body.find(" @@")?;
    let nums = &body[..end];
    let mut parts = nums.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let old_start = old_part.split(',').next()?.parse::<u32>().ok()?;
    let new_start = new_part.split(',').next()?.parse::<u32>().ok()?;
    Some((old_start, new_start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme::TuiThemeMode;

    #[test]
    fn intraline_word_diff_highlights_changed_tokens_cleanly() {
        let pal = TuiPalette::from_theme(TuiThemeMode::Dark, false);
        let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -10,1 +10,1 @@\n-pub fn connect_old(port: u16) {}\n+pub fn connect_inline(port: u16) {}\n";
        let lines = render_compact_diff_localized(diff, 80, pal, TuiLocale::ZhCn);
        assert!(lines.len() >= 4);
        let has_inline_emph = lines.iter().flat_map(|l| l.spans.iter()).any(|s| {
            s.style.bg == Some(pal.diff_add_inline_bg) || s.style.bg == Some(pal.diff_del_inline_bg)
        });
        assert!(has_inline_emph, "expected intra-line word diff background highlight");
    }
}

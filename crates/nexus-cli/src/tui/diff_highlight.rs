//! Compact unified Diff parser and lightweight token syntax highlighter for Ratatui
//! with full `TuiPalette` (`Auto` / `Dark` / `Light` / `NO_COLOR`) and `TuiLocale` compliance.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::i18n::TuiLocale;
use super::text_width::{display_width, truncate_to_cols};
use super::theme::TuiPalette;

const KEYWORDS: &[&str] = &[
    "pub", "fn", "async", "await", "let", "mut", "const", "struct", "enum", "impl", "trait",
    "match", "if", "else", "return", "use", "mod", "crate", "true", "false", "export", "import",
    "function", "interface", "type",
];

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

/// Renders a unified diff string into compact, syntax-highlighted `Line`s strictly bounded to `max_cols`.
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

    let mut lines = Vec::new();
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;

    for raw_untabbed in diff_text.lines() {
        let raw_cow = raw_untabbed.replace('\t', "    ");
        let raw = raw_cow.as_str();

        if raw.starts_with("diff --git ") {
            continue;
        }
        if let Some(rest) = raw.strip_prefix("+++ ") {
            let clean = rest.strip_prefix("b/").unwrap_or(rest);
            let header = truncate_to_cols(&format!("── {clean} ──"), max_cols, "…");
            let st = if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default()
                    .fg(pal.focus_border)
                    .add_modifier(Modifier::BOLD)
            };
            lines.push(Line::from(Span::styled(header, st)));
            continue;
        }
        if raw.starts_with("--- ") {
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
            continue;
        }

        if let Some(added) = raw.strip_prefix('+') {
            let prefix_raw = if max_cols >= 10 && new_ln > 0 {
                let p = format!("{:>3}+ ", new_ln);
                new_ln += 1;
                p
            } else {
                if new_ln > 0 {
                    new_ln += 1;
                }
                "+ ".to_string()
            };
            let prefix = truncate_to_cols(&prefix_raw, max_cols, "");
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
                spans.extend(highlight_code_tokens(&clipped, pal.intent_success, pal));
            }
            lines.push(Line::from(spans));
        } else if let Some(removed) = raw.strip_prefix('-') {
            let prefix_raw = if max_cols >= 10 && old_ln > 0 {
                let p = format!("{:>3}- ", old_ln);
                old_ln += 1;
                p
            } else {
                if old_ln > 0 {
                    old_ln += 1;
                }
                "- ".to_string()
            };
            let prefix = truncate_to_cols(&prefix_raw, max_cols, "");
            let body_budget = max_cols.saturating_sub(display_width(&prefix));
            let clipped = truncate_to_cols(removed, body_budget, "…");
            let pfx_style = if pal.no_color {
                Style::default().add_modifier(Modifier::DIM)
            } else {
                Style::default()
                    .fg(pal.intent_danger)
                    .add_modifier(Modifier::BOLD)
            };
            let mut spans = vec![Span::styled(prefix, pfx_style)];
            if !clipped.is_empty() {
                spans.extend(highlight_code_tokens(&clipped, pal.intent_danger, pal));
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
            let pfx_style = pal.muted_text();
            let mut spans = vec![Span::styled(prefix, pfx_style)];
            if !clipped.is_empty() {
                spans.extend(highlight_code_tokens(&clipped, pal.text_secondary, pal));
            }
            lines.push(Line::from(spans));
        }
    }

    lines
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

fn highlight_code_tokens(code: &str, base_fg: Color, pal: TuiPalette) -> Vec<Span<'static>> {
    if let Some(comment_idx) = code.find("//") {
        let (before, comment) = code.split_at(comment_idx);
        let mut spans = tokenize_non_comment(before, base_fg, pal);
        let cm_style = if pal.no_color {
            Style::default().add_modifier(Modifier::DIM | Modifier::ITALIC)
        } else {
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::ITALIC)
        };
        spans.push(Span::styled(comment.to_string(), cm_style));
        return spans;
    }
    tokenize_non_comment(code, base_fg, pal)
}

fn tokenize_non_comment(code: &str, base_fg: Color, pal: TuiPalette) -> Vec<Span<'static>> {
    if pal.no_color {
        return vec![Span::raw(code.to_string())];
    }
    let mut spans = Vec::new();
    let mut current = String::new();
    let mut chars = code.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '"' {
            if !current.is_empty() {
                spans.push(style_word(std::mem::take(&mut current), base_fg, pal));
            }
            let mut lit = String::from('"');
            let mut escaped = false;
            for c in chars.by_ref() {
                lit.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                }
            }
            spans.push(Span::styled(lit, Style::default().fg(pal.intent_warning)));
        } else if ch.is_alphanumeric() || ch == '_' {
            current.push(ch);
        } else {
            if !current.is_empty() {
                spans.push(style_word(std::mem::take(&mut current), base_fg, pal));
            }
            spans.push(Span::styled(ch.to_string(), Style::default().fg(base_fg)));
        }
    }
    if !current.is_empty() {
        spans.push(style_word(current, base_fg, pal));
    }
    spans
}

fn style_word(word: String, base_fg: Color, pal: TuiPalette) -> Span<'static> {
    if KEYWORDS.contains(&word.as_str()) {
        Span::styled(
            word,
            Style::default()
                .fg(pal.intent_accent)
                .add_modifier(Modifier::BOLD),
        )
    } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        Span::styled(word, Style::default().fg(pal.focus_border))
    } else {
        Span::styled(word, Style::default().fg(base_fg))
    }
}

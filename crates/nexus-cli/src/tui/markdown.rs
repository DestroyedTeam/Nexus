//! Borderless CommonMark + GFM Markdown renderer (`pulldown-cmark`) for `pi` / `omp`-grade
//! assistant prose: headings, bold/italic/strikethrough, inline code pills, nested bullet/ordered/task
//! lists, `▎` blockquotes, hairline GFM tables (zero 4-sided ASCII boxes!), OSC 8 file links,
//! and multi-language syntax-highlighted fenced code blocks.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;

use super::syntax::render_highlighted_code_block;
use super::text_width::{display_width, grapheme_width, truncate_to_cols};
use super::theme::TuiPalette;

/// Wraps a URI + visible label into a standard OSC 8 terminal hyperlink escape sequence
/// (`\x1b]8;;<uri>\x07<label>\x1b]8;;\x07`) for primary-screen scrollback output.
pub fn format_osc8_hyperlink(uri: &str, label: &str) -> String {
    format!("\x1b]8;;{uri}\x07{label}\x1b]8;;\x07")
}

/// Resolves a Markdown link destination or relative file path into a clickable `file://` or `https://` URI.
pub fn resolve_osc8_uri(target: &str, workspace_root: Option<&Path>) -> String {
    let trimmed = target.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://")
    {
        return trimmed.to_string();
    }
    let clean_path = trimmed.split('#').next().unwrap_or(trimmed);
    let path_part = clean_path.split(':').next().unwrap_or(clean_path);
    if path_part.starts_with('/') {
        format!("file://{path_part}")
    } else if let Some(root) = workspace_root {
        format!("file://{}", root.join(path_part).display())
    } else {
        format!("file://{path_part}")
    }
}

#[derive(Debug, Clone)]
enum ListKind {
    Bullet,
    Ordered(u64),
}

/// Renders Markdown prose into completely borderless wrapped Ratatui `Line`s on native canvas.
pub fn render_markdown_prose(
    markdown: &str,
    max_cols: usize,
    pal: TuiPalette,
    streaming_cursor: bool,
) -> Vec<Line<'static>> {
    if max_cols == 0 {
        return Vec::new();
    }

    let source = if streaming_cursor {
        format!("{markdown}▍")
    } else {
        markdown.to_string()
    };

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);

    let parser = Parser::new_ext(&source, opts);

    let mut out_lines: Vec<Line<'static>> = Vec::new();
    let mut current_spans: Vec<(String, Style)> = Vec::new();

    let mut bold_depth = 0usize;
    let mut italic_depth = 0usize;
    let mut strike_depth = 0usize;
    let mut heading_level: Option<HeadingLevel> = None;
    let mut blockquote_depth = 0usize;
    let mut list_stack: Vec<ListKind> = Vec::new();
    let mut pending_item_prefix: Option<(String, Style)> = None;
    let mut active_link_dest: Option<String> = None;

    let mut in_code_block = false;
    let mut code_fence_lang = String::new();
    let mut code_buf = String::new();

    // Table accumulator
    let mut in_table = false;
    let mut table_headers: Vec<String> = Vec::new();
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_cell = String::new();

    let base_text_style = |pal: TuiPalette,
                           bold: usize,
                           italic: usize,
                           strike: usize,
                           heading: Option<HeadingLevel>,
                           quote: usize,
                           link: bool|
     -> Style {
        let mut st = Style::default();
        if !pal.no_color {
            if link {
                st = st.fg(pal.intent_info);
            } else if let Some(h) = heading {
                st = st.fg(match h {
                    HeadingLevel::H1 | HeadingLevel::H2 => pal.focus_border,
                    _ => pal.intent_info,
                });
            } else if quote > 0 {
                st = st.fg(pal.text_secondary);
            } else if pal.text_primary != Color::Reset {
                st = st.fg(pal.text_primary);
            }
        }
        if bold > 0 || heading.is_some() {
            st = st.add_modifier(Modifier::BOLD);
        }
        if heading == Some(HeadingLevel::H1) || link {
            st = st.add_modifier(Modifier::UNDERLINED);
        }
        if italic > 0 || quote > 0 {
            st = st.add_modifier(Modifier::ITALIC);
        }
        if strike > 0 {
            st = st.add_modifier(Modifier::CROSSED_OUT);
        }
        st
    };

    let flush_paragraph = |spans: &mut Vec<(String, Style)>,
                           out: &mut Vec<Line<'static>>,
                           quote_depth: usize,
                           list_depth: usize,
                           item_prefix: &mut Option<(String, Style)>| {
        if spans.is_empty() && item_prefix.is_none() {
            return;
        }
        let first_prefix = if quote_depth > 0 {
            let bar = "▎ ".repeat(quote_depth.min(3));
            let st = if pal.no_color {
                Style::default().add_modifier(Modifier::DIM)
            } else {
                Style::default().fg(pal.unfocused_border)
            };
            (bar, st)
        } else if let Some(pfx) = item_prefix.take() {
            pfx
        } else if list_depth > 0 {
            ("  ".repeat(list_depth), Style::default())
        } else {
            (String::new(), Style::default())
        };

        let cont_indent_w = display_width(&first_prefix.0);
        let cont_prefix = if quote_depth > 0 {
            first_prefix.clone()
        } else {
            (" ".repeat(cont_indent_w), Style::default())
        };

        let wrapped = wrap_styled_spans(spans, max_cols, &first_prefix, &cont_prefix);
        spans.clear();
        out.extend(wrapped);
    };

    for event in parser {
        if in_code_block {
            match event {
                Event::Text(t) => code_buf.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    in_code_block = false;
                    let rendered = render_highlighted_code_block(
                        &code_buf,
                        &code_fence_lang,
                        max_cols,
                        pal,
                    );
                    out_lines.extend(rendered);
                    code_buf.clear();
                    code_fence_lang.clear();
                }
                _ => {}
            }
            continue;
        }

        if in_table {
            match event {
                Event::Start(Tag::TableHead) => {
                    current_row.clear();
                }
                Event::End(TagEnd::TableHead) => {
                    table_headers = std::mem::take(&mut current_row);
                }
                Event::Start(Tag::TableRow) => {
                    current_row.clear();
                }
                Event::End(TagEnd::TableRow) if !current_row.is_empty() => {
                    table_rows.push(std::mem::take(&mut current_row));
                }
                Event::Start(Tag::TableCell) => {
                    current_cell.clear();
                }
                Event::End(TagEnd::TableCell) => {
                    current_row.push(std::mem::take(&mut current_cell));
                }
                Event::Text(t) | Event::Code(t) => {
                    current_cell.push_str(&t);
                }
                Event::SoftBreak | Event::HardBreak => {
                    current_cell.push(' ');
                }
                Event::End(TagEnd::Table) => {
                    in_table = false;
                    if !out_lines.is_empty() {
                        out_lines.push(Line::from(""));
                    }
                    out_lines.extend(render_hairline_table(
                        &table_headers,
                        &table_rows,
                        max_cols,
                        pal,
                    ));
                    table_headers.clear();
                    table_rows.clear();
                }
                _ => {}
            }
            continue;
        }

        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                if !out_lines.is_empty() {
                    out_lines.push(Line::from(""));
                }
                heading_level = Some(level);
                let hashes = match level {
                    HeadingLevel::H1 => "# ",
                    HeadingLevel::H2 => "## ",
                    HeadingLevel::H3 => "### ",
                    _ => "#### ",
                };
                let st = base_text_style(
                    pal,
                    1,
                    italic_depth,
                    strike_depth,
                    heading_level,
                    blockquote_depth,
                    false,
                );
                current_spans.push((hashes.to_string(), st));
            }
            Event::End(TagEnd::Heading(_)) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                heading_level = None;
            }
            Event::Start(Tag::Paragraph)
                if !out_lines.is_empty() && list_stack.is_empty() && blockquote_depth == 0 =>
            {
                out_lines.push(Line::from(""));
            }
            Event::End(TagEnd::Paragraph) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                if !out_lines.is_empty() && blockquote_depth == 0 {
                    out_lines.push(Line::from(""));
                }
                blockquote_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                blockquote_depth = blockquote_depth.saturating_sub(1);
            }
            Event::Start(Tag::List(start_num)) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                if !out_lines.is_empty() && list_stack.is_empty() {
                    out_lines.push(Line::from(""));
                }
                match start_num {
                    Some(n) => list_stack.push(ListKind::Ordered(n)),
                    None => list_stack.push(ListKind::Bullet),
                }
            }
            Event::End(TagEnd::List(_)) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                list_stack.pop();
            }
            Event::Start(Tag::Item) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                let depth = list_stack.len();
                let indent = "  ".repeat(depth.saturating_sub(1));
                let marker = match list_stack.last_mut() {
                    Some(ListKind::Ordered(n)) => {
                        let m = format!("{indent}{n}. ");
                        *n += 1;
                        m
                    }
                    _ => {
                        let bullet = match depth {
                            0 | 1 => "• ",
                            2 => "◦ ",
                            _ => "▪ ",
                        };
                        format!("{indent}{bullet}")
                    }
                };
                let st = if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(pal.intent_info)
                        .add_modifier(Modifier::BOLD)
                };
                pending_item_prefix = Some((marker, st));
            }
            Event::End(TagEnd::Item) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
            }
            Event::TaskListMarker(checked) => {
                let mark = if checked { "✓ " } else { "☐ " };
                let st = if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else if checked {
                    Style::default()
                        .fg(pal.intent_success)
                        .add_modifier(Modifier::BOLD)
                } else {
                    pal.muted_text()
                };
                current_spans.push((mark.to_string(), st));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                if !out_lines.is_empty() {
                    out_lines.push(Line::from(""));
                }
                in_code_block = true;
                code_buf.clear();
                code_fence_lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
            }
            Event::Start(Tag::Table(_)) => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                in_table = true;
                table_headers.clear();
                table_rows.clear();
            }
            Event::Start(Tag::Strong) => bold_depth += 1,
            Event::End(TagEnd::Strong) => bold_depth = bold_depth.saturating_sub(1),
            Event::Start(Tag::Emphasis) => italic_depth += 1,
            Event::End(TagEnd::Emphasis) => italic_depth = italic_depth.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike_depth += 1,
            Event::End(TagEnd::Strikethrough) => strike_depth = strike_depth.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                active_link_dest = Some(dest_url.to_string());
            }
            Event::End(TagEnd::Link) => {
                if let Some(dest) = active_link_dest.take() {
                    let clean = dest
                        .strip_prefix("file://")
                        .unwrap_or(&dest)
                        .to_string();
                    let already_shown = current_spans
                        .last()
                        .is_some_and(|(txt, _)| txt.contains(&clean) || txt == &dest);
                    if !already_shown && !clean.is_empty() {
                        current_spans.push((format!(" ({clean})"), pal.muted_text()));
                    }
                }
            }
            Event::Code(inline_code) => {
                let st = if pal.no_color {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    let mut s = Style::default().fg(pal.intent_accent);
                    if pal.code_block_bg != Color::Reset {
                        s = s.bg(pal.code_block_bg);
                    }
                    s
                };
                current_spans.push((format!("`{inline_code}`"), st));
            }
            Event::Text(text) => {
                let st = base_text_style(
                    pal,
                    bold_depth,
                    italic_depth,
                    strike_depth,
                    heading_level,
                    blockquote_depth,
                    active_link_dest.is_some(),
                );
                current_spans.push((text.to_string(), st));
            }
            Event::SoftBreak => {
                current_spans.push((
                    " ".to_string(),
                    base_text_style(
                        pal,
                        bold_depth,
                        italic_depth,
                        strike_depth,
                        heading_level,
                        blockquote_depth,
                        false,
                    ),
                ));
            }
            Event::HardBreak => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
            }
            Event::Rule => {
                flush_paragraph(
                    &mut current_spans,
                    &mut out_lines,
                    blockquote_depth,
                    list_stack.len(),
                    &mut pending_item_prefix,
                );
                out_lines.push(Line::from(Span::styled(
                    "─".repeat(max_cols.min(72)),
                    pal.muted_text(),
                )));
            }
            _ => {}
        }
    }

    flush_paragraph(
        &mut current_spans,
        &mut out_lines,
        blockquote_depth,
        list_stack.len(),
        &mut pending_item_prefix,
    );

    if out_lines.is_empty() {
        out_lines.push(Line::from(""));
    }
    out_lines
}

fn render_hairline_table(
    headers: &[String],
    rows: &[Vec<String>],
    max_cols: usize,
    pal: TuiPalette,
) -> Vec<Line<'static>> {
    let col_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if col_count == 0 || max_cols < 4 {
        return Vec::new();
    }

    let mut widths = vec![3usize; col_count];
    for (i, h) in headers.iter().enumerate() {
        widths[i] = widths[i].max(display_width(h));
    }
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(display_width(cell));
        }
    }

    let sep_overhead = col_count.saturating_sub(1) * 3;
    let available = max_cols.saturating_sub(sep_overhead).max(col_count);
    let total_natural: usize = widths.iter().sum();
    if total_natural > available {
        let per_col = (available / col_count).max(1);
        for w in &mut widths {
            *w = (*w).min(per_col);
        }
    }

    let mut out = Vec::new();
    if !headers.is_empty() {
        let mut hdr_spans = Vec::new();
        for (i, w) in widths.iter().enumerate() {
            if i > 0 {
                hdr_spans.push(Span::styled("   ", pal.muted_text()));
            }
            let txt = headers.get(i).map(String::as_str).unwrap_or("");
            let clipped = truncate_to_cols(txt, *w, "…");
            let pad = w.saturating_sub(display_width(&clipped));
            let st = if pal.no_color {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.focus_border)
                    .add_modifier(Modifier::BOLD)
            };
            hdr_spans.push(Span::styled(format!("{clipped}{}", " ".repeat(pad)), st));
        }
        out.push(Line::from(hdr_spans));

        // Clean horizontal hairline rule ONLY (zero 4-sided box corners!)
        let rule_len = (widths.iter().sum::<usize>() + sep_overhead).min(max_cols);
        out.push(Line::from(Span::styled(
            "─".repeat(rule_len),
            pal.muted_text(),
        )));
    }

    for row in rows {
        let mut row_spans = Vec::new();
        for (i, w) in widths.iter().enumerate() {
            if i > 0 {
                row_spans.push(Span::styled("   ", pal.muted_text()));
            }
            let txt = row.get(i).map(String::as_str).unwrap_or("");
            let clipped = truncate_to_cols(txt, *w, "…");
            let pad = w.saturating_sub(display_width(&clipped));
            let st = if pal.no_color || pal.text_primary == Color::Reset {
                Style::default()
            } else {
                Style::default().fg(pal.text_primary)
            };
            row_spans.push(Span::styled(format!("{clipped}{}", " ".repeat(pad)), st));
        }
        out.push(Line::from(row_spans));
    }

    out
}

fn wrap_styled_spans(
    chunks: &[(String, Style)],
    max_cols: usize,
    first_prefix: &(String, Style),
    cont_prefix: &(String, Style),
) -> Vec<Line<'static>> {
    if max_cols == 0 {
        return Vec::new();
    }
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut cur_line: Vec<Span<'static>> = Vec::new();
    let mut cur_w: usize;

    let start_line = |line_spans: &mut Vec<Span<'static>>, is_first: bool| -> usize {
        let (pfx, st) = if is_first { first_prefix } else { cont_prefix };
        if !pfx.is_empty() {
            let pw = display_width(pfx);
            let clipped = truncate_to_cols(pfx, max_cols.saturating_sub(1).max(1), "");
            let cw = display_width(&clipped);
            line_spans.push(Span::styled(clipped, *st));
            let _ = pw;
            cw
        } else {
            0
        }
    };

    cur_w = start_line(&mut cur_line, true);

    for (text, style) in chunks {
        let mut run = String::new();
        for g in text.graphemes(true) {
            if g == "\n" {
                if !run.is_empty() {
                    cur_line.push(Span::styled(std::mem::take(&mut run), *style));
                }
                lines.push(Line::from(std::mem::take(&mut cur_line)));
                cur_w = start_line(&mut cur_line, false);
                continue;
            }
            let gw = grapheme_width(g);
            if cur_w > 0 && cur_w + gw > max_cols {
                if !run.is_empty() {
                    cur_line.push(Span::styled(std::mem::take(&mut run), *style));
                }
                lines.push(Line::from(std::mem::take(&mut cur_line)));
                cur_w = start_line(&mut cur_line, false);
            }
            if gw <= max_cols {
                run.push_str(g);
                cur_w += gw;
            }
        }
        if !run.is_empty() {
            cur_line.push(Span::styled(run, *style));
        }
    }

    if !cur_line.is_empty() {
        lines.push(Line::from(cur_line));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme::TuiThemeMode;

    #[test]
    fn markdown_prose_renders_headings_lists_tables_links_and_fenced_code_without_box_corners() {
        let pal = TuiPalette::from_theme(TuiThemeMode::Dark, false);
        let md = "\
# Nexus Inline Architecture

Check [render.rs](crates/nexus-cli/src/tui/render.rs) with **bold**, *italic*, and `Viewport::Inline`.

- Primary screen scrollback
- Zero 4-sided ASCII boxes

> Native selection and search stay 100% intact.

| Mode | Color |
| --- | --- |
| Plan | Cyan |
| AutoEdit | Amber |

```rust
pub fn inline_ready() -> bool {
    true
}
```
";
        let lines = render_markdown_prose(md, 88, pal, false);
        let joined: String = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("# Nexus Inline Architecture"));
        assert!(joined.contains("• Primary screen scrollback"));
        assert!(joined.contains("▎ Native selection"));
        assert!(joined.contains("Plan"));
        assert!(joined.contains("pub fn inline_ready()"));
        for forbidden in ['┌', '┐', '└', '┘', '╭', '╮', '╰', '╯'] {
            assert!(
                !joined.contains(forbidden),
                "markdown prose leaked box border char `{forbidden}`:\n{joined}"
            );
        }

        let osc8 = format_osc8_hyperlink(
            &resolve_osc8_uri("crates/nexus-cli/src/lib.rs", Some(Path::new("/repo"))),
            "lib.rs",
        );
        assert!(osc8.starts_with("\x1b]8;;file:///repo/crates/nexus-cli/src/lib.rs\x07lib.rs"));
    }
}

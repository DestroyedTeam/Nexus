//! CJK / East Asian wide-character, Emoji ZWJ grapheme cluster, and single/multi-line
//! composer viewport utilities for Ratatui.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputViewport {
    pub visible: String,
    pub cursor_col_offset: u16,
    pub has_left_overflow: bool,
    pub has_right_overflow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultilineInputViewport {
    pub visible_lines: Vec<String>,
    pub cursor_col_offset: u16,
    pub cursor_row_offset: u16,
    pub total_lines: usize,
    pub has_overflow: bool,
}

/// Sanitizes control characters (`\n`, `\r`, `\t`) for single-line labels and titles.
pub fn sanitize_single_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\t' => out.push_str("    "),
            '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Computes the terminal column width of a single extended grapheme cluster.
/// Clamps multi-codepoint Emoji ZWJ / VS16 / Fitzpatrick sequences to 2 columns
/// instead of summing scalar codepoint widths (which would overcount 4..8 cols).
pub fn grapheme_width(g: &str) -> usize {
    if g.is_empty() {
        return 0;
    }
    if g == "\t" {
        return 4;
    }
    if g.chars().all(char::is_control) {
        return 0;
    }
    let raw = UnicodeWidthStr::width(g);
    if g.chars().count() > 1
        && (g.contains('\u{200d}')
            || g.contains('\u{fe0f}')
            || g.chars()
                .any(|c| ('\u{1f3fb}'..='\u{1f3ff}').contains(&c)
                    || ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)))
    {
        return raw.clamp(1, 2);
    }
    raw.min(2)
}

/// Exact terminal column width of `s` across extended grapheme clusters.
pub fn display_width(s: &str) -> usize {
    s.graphemes(true).map(grapheme_width).sum()
}

/// Extracts logical visible text from a `ratatui::buffer::Buffer`, advancing past wide-char
/// continuation cells so CJK strings are reconstructed without synthetic trailing spaces.
pub fn buffer_to_text(buf: &ratatui::buffer::Buffer) -> String {
    let area = buf.area;
    let mut lines = Vec::with_capacity(area.height as usize);
    for y in area.y..area.y.saturating_add(area.height) {
        let mut row = String::new();
        let mut x = area.x;
        let x_end = area.x.saturating_add(area.width);
        while x < x_end {
            let sym = buf[(x, y)].symbol();
            row.push_str(sym);
            let step = display_width(sym).max(1) as u16;
            x = x.saturating_add(step);
        }
        lines.push(row.trim_end().to_string());
    }
    lines.join("\n")
}

/// Truncates `s` at grapheme boundaries so its terminal column width never exceeds `max_cols`.
pub fn truncate_to_cols(s: &str, max_cols: usize, ellipsis: &str) -> String {
    if max_cols == 0 {
        return String::new();
    }
    let clean = sanitize_single_line(s);
    if display_width(&clean) <= max_cols {
        return clean;
    }
    let ell_w = display_width(ellipsis);
    if max_cols <= ell_w {
        let mut out = String::new();
        let mut used = 0usize;
        for g in clean.graphemes(true) {
            let gw = grapheme_width(g);
            if used + gw > max_cols {
                break;
            }
            out.push_str(g);
            used += gw;
        }
        if out.is_empty() && !ellipsis.is_empty() && ell_w <= max_cols {
            return ellipsis.to_string();
        }
        return out;
    }

    let budget = max_cols - ell_w;
    let mut out = String::new();
    let mut used = 0usize;
    for g in clean.graphemes(true) {
        let gw = grapheme_width(g);
        if used + gw > budget {
            break;
        }
        out.push_str(g);
        used += gw;
    }
    out.push_str(ellipsis);
    out
}

/// Wraps mixed ASCII + CJK + Emoji text into lines guaranteed never to exceed `max_cols`
/// and never to silently drop wide graphemes.
pub fn wrap_lines_cjk(text: &str, max_cols: usize) -> Vec<String> {
    if max_cols == 0 {
        return vec![String::new()];
    }
    let mut lines = Vec::new();

    for raw_line in text.split('\n') {
        let clean = raw_line.trim_end_matches('\r').replace('\t', "    ");
        if clean.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_w = 0usize;

        for g in clean.graphemes(true) {
            let gw = grapheme_width(g);
            if gw > max_cols {
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                    current_w = 0;
                }
                lines.push("…".to_string());
                continue;
            }
            if current_w > 0 && current_w + gw > max_cols {
                lines.push(std::mem::take(&mut current));
                current_w = 0;
            }
            current.push_str(g);
            current_w += gw;
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }

    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Computes a grapheme-aligned horizontal scroll window for single-line input so typed CJK/ASCII
/// text never disappears behind right-truncation and the hardware cursor stays exact.
pub fn compute_input_viewport(s: &str, byte_cursor: usize, max_cols: usize) -> InputViewport {
    if max_cols == 0 {
        return InputViewport {
            visible: String::new(),
            cursor_col_offset: 0,
            has_left_overflow: false,
            has_right_overflow: false,
        };
    }

    let clamped_byte = floor_char_boundary_compat(s, byte_cursor.min(s.len()));
    let mut graphemes: Vec<(usize, &str, usize)> = Vec::new();
    let mut col_acc = 0usize;
    let mut cursor_col = 0usize;
    let mut found_cursor = false;

    for (byte_idx, g) in s.grapheme_indices(true) {
        if byte_idx == clamped_byte {
            cursor_col = col_acc;
            found_cursor = true;
        }
        let gw = grapheme_width(g);
        graphemes.push((col_acc, g, gw));
        col_acc += gw;
    }
    if !found_cursor {
        cursor_col = col_acc;
    }

    // Reserve 1 column at the right edge for the insertion cursor when at end of input.
    let usable = max_cols.saturating_sub(1);
    let scroll_col = if usable == 0 {
        cursor_col
    } else {
        cursor_col.saturating_sub(usable)
    };

    let mut visible = String::new();
    let mut first_kept_col: Option<usize> = None;
    let mut used = 0usize;
    let mut has_right_overflow = false;

    for &(g_col, g, gw) in &graphemes {
        if g_col + gw <= scroll_col {
            continue;
        }
        if g_col < scroll_col {
            visible.push(' ');
            first_kept_col = Some(scroll_col);
            used += 1;
            continue;
        }
        if used + gw > max_cols {
            has_right_overflow = true;
            break;
        }
        if first_kept_col.is_none() {
            first_kept_col = Some(g_col);
        }
        visible.push_str(g);
        used += gw;
    }

    let base_col = first_kept_col.unwrap_or(scroll_col);
    let cursor_offset = cursor_col
        .saturating_sub(base_col)
        .min(max_cols.saturating_sub(1)) as u16;

    InputViewport {
        visible,
        cursor_col_offset: cursor_offset,
        has_left_overflow: scroll_col > 0,
        has_right_overflow,
    }
}

/// Computes a multi-line viewport (`Alt+Enter` composer `height: 3..=6`) with exact cursor `(col, row)`.
pub fn compute_multiline_input_viewport(
    s: &str,
    byte_cursor: usize,
    max_cols: usize,
    max_rows: usize,
) -> MultilineInputViewport {
    if max_cols == 0 || max_rows == 0 {
        return MultilineInputViewport {
            visible_lines: Vec::new(),
            cursor_col_offset: 0,
            cursor_row_offset: 0,
            total_lines: 1,
            has_overflow: false,
        };
    }

    let clamped = floor_char_boundary_compat(s, byte_cursor.min(s.len()));
    let mut segments: Vec<(usize, usize, &str)> = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch == '\n' {
            segments.push((start, idx, &s[start..idx]));
            start = idx + 1;
        }
    }
    segments.push((start, s.len(), &s[start..]));

    let mut cursor_line = segments.len().saturating_sub(1);
    for (i, &(seg_start, seg_end, _)) in segments.iter().enumerate() {
        if clamped >= seg_start && clamped <= seg_end {
            cursor_line = i;
            break;
        }
    }

    let total_lines = segments.len();
    let scroll_row = cursor_line.saturating_sub(max_rows.saturating_sub(1));
    let end_row = (scroll_row + max_rows).min(total_lines);

    let mut visible_lines = Vec::with_capacity(end_row - scroll_row);
    let mut cursor_col_offset = 0u16;
    let mut has_overflow = scroll_row > 0 || end_row < total_lines;

    for (row_idx, &(seg_start, _, seg_str)) in segments
        .iter()
        .enumerate()
        .take(end_row)
        .skip(scroll_row)
    {
        if row_idx == cursor_line {
            let local_cursor = clamped.saturating_sub(seg_start);
            let vp = compute_input_viewport(seg_str, local_cursor, max_cols);
            has_overflow |= vp.has_left_overflow || vp.has_right_overflow;
            cursor_col_offset = vp.cursor_col_offset;
            visible_lines.push(vp.visible);
        } else {
            if display_width(seg_str) > max_cols {
                has_overflow = true;
            }
            visible_lines.push(truncate_to_cols(seg_str, max_cols, "…"));
        }
    }

    MultilineInputViewport {
        visible_lines,
        cursor_col_offset,
        cursor_row_offset: (cursor_line - scroll_row) as u16,
        total_lines,
        has_overflow,
    }
}

pub fn cursor_visual_col(s: &str, byte_cursor: usize) -> usize {
    let clamped = byte_cursor.min(s.len());
    let safe_idx = floor_char_boundary_compat(s, clamped);
    display_width(&s[..safe_idx])
}

pub fn prev_grapheme_boundary(s: &str, byte_cursor: usize) -> usize {
    let clamped = floor_char_boundary_compat(s, byte_cursor.min(s.len()));
    if clamped == 0 {
        return 0;
    }
    s[..clamped]
        .grapheme_indices(true)
        .next_back()
        .map(|(idx, _)| idx)
        .unwrap_or(0)
}

pub fn next_grapheme_boundary(s: &str, byte_cursor: usize) -> usize {
    let clamped = floor_char_boundary_compat(s, byte_cursor.min(s.len()));
    if clamped >= s.len() {
        return s.len();
    }
    s[clamped..]
        .graphemes(true)
        .next()
        .map(|g| clamped + g.len())
        .unwrap_or(s.len())
}

fn floor_char_boundary_compat(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_truncate_never_splits_wide_ideograph_even_at_1_col() {
        let sample = "中文风险摘要Diff核验";
        assert_eq!(truncate_to_cols(sample, 0, "…"), "");
        assert_eq!(truncate_to_cols(sample, 1, "…"), "…");
        let t = truncate_to_cols(sample, 5, "…");
        assert!(display_width(&t) <= 5);
    }

    #[test]
    fn wrap_mixed_cjk_zwj_emoji_and_1_col_budget_never_overflows_or_drops() {
        let sample = "挂载 👨‍👩‍👧‍👦 SQLite MCP 服务 (expected_state_rev=42)，请确认前后 Diff！";
        assert_eq!(wrap_lines_cjk(sample, 0), vec!["".to_string()]);
        for width in [1, 2, 5, 11, 18, 29] {
            let wrapped = wrap_lines_cjk(sample, width);
            assert!(!wrapped.is_empty());
            for line in &wrapped {
                assert!(
                    display_width(line) <= width,
                    "line `{line}` (w={}) exceeded width {width}",
                    display_width(line)
                );
            }
            if width >= 2 {
                assert!(wrapped.iter().any(|l| l.contains("👨‍👩‍👧‍👦")));
            }
        }
    }

    #[test]
    fn horizontal_input_viewport_tracks_cursor_past_pane_width() {
        let text = "这是一段超过输入框宽度的中文指令用于测试水平滚动光标对齐";
        let vp = compute_input_viewport(text, text.len(), 16);
        assert!(vp.has_left_overflow);
        assert!(!vp.has_right_overflow);
        assert!(display_width(&vp.visible) <= 16);
        assert!(vp.visible.ends_with("光标对齐"));
        assert!(vp.cursor_col_offset < 16);
    }

    #[test]
    fn multiline_composer_viewport_tracks_newline_rows_and_cjk_columns() {
        let text = "第一行问题\n第二行补充说明";
        let vp = compute_multiline_input_viewport(text, text.len(), 40, 4);
        assert_eq!(vp.total_lines, 2);
        assert_eq!(vp.cursor_row_offset, 1);
        assert_eq!(vp.cursor_col_offset, 14);
        assert_eq!(vp.visible_lines.len(), 2);
    }
}

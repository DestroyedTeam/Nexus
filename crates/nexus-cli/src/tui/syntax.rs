//! Lightweight, zero-bloat pure-Rust syntax highlighter for fenced code blocks and diffs.
//! Supports Rust, TypeScript/JavaScript, Python, JSON, TOML, Shell/Bash/Zsh, and Unified Diff.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::text_width::{display_width, wrap_lines_cjk};
use super::theme::TuiPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeLang {
    Rust,
    TsJs,
    Python,
    Json,
    Toml,
    Shell,
    Diff,
    Plain,
}

impl CodeLang {
    pub fn from_fence_tag(raw: &str) -> Self {
        let token = raw
            .trim()
            .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match token.as_str() {
            "rs" | "rust" => Self::Rust,
            "ts" | "tsx" | "js" | "jsx" | "typescript" | "javascript" | "mjs" | "cjs" => {
                Self::TsJs
            }
            "py" | "python" | "python3" => Self::Python,
            "json" | "jsonc" | "jsonl" => Self::Json,
            "toml" | "ini" | "cfg" => Self::Toml,
            "sh" | "bash" | "zsh" | "shell" | "console" | "terminal" => Self::Shell,
            "diff" | "patch" => Self::Diff,
            _ => Self::Plain,
        }
    }

    pub const fn badge_label(self, raw_hint: &str) -> &'static str {
        let _ = raw_hint;
        match self {
            Self::Rust => "rust",
            Self::TsJs => "ts",
            Self::Python => "python",
            Self::Json => "json",
            Self::Toml => "toml",
            Self::Shell => "bash",
            Self::Diff => "diff",
            Self::Plain => "code",
        }
    }
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "Self", "self", "static", "struct", "super", "trait", "true",
    "type", "unsafe", "use", "where", "while",
];

const TS_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "default",
    "delete", "else", "enum", "export", "extends", "false", "finally", "for", "from", "function",
    "if", "implements", "import", "in", "instanceof", "interface", "keyof", "let", "new", "null",
    "of", "private", "protected", "public", "readonly", "return", "satisfies", "static", "super",
    "switch", "this", "throw", "true", "try", "type", "typeof", "undefined", "var", "void",
    "while", "yield",
];

const PY_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
    "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
    "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "self",
    "try", "while", "with", "yield",
];

const SHELL_COMMANDS: &[&str] = &[
    "cargo", "git", "nexus", "nexus-cli", "nms", "npm", "pnpm", "yarn", "bun", "node", "python",
    "python3", "pip", "uv", "rustc", "rustup", "rg", "fd", "ls", "cd", "cat", "echo", "export",
    "mkdir", "rm", "cp", "mv", "grep", "sed", "awk", "curl", "jq", "chmod", "sudo", "brew",
    "if", "then", "else", "fi", "for", "do", "done", "case", "esac", "in", "local", "return",
];

/// Highlights a single line of source code according to `lang`, applying optional `row_bg`.
pub fn highlight_code_line(
    line: &str,
    lang: CodeLang,
    base_fg: Color,
    row_bg: Color,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    if pal.no_color {
        return vec![Span::raw(line.to_string())];
    }

    match lang {
        CodeLang::Diff => highlight_diff_fence_line(line, row_bg, pal),
        CodeLang::Json => highlight_json_line(line, base_fg, row_bg, pal),
        CodeLang::Toml => highlight_toml_line(line, base_fg, row_bg, pal),
        CodeLang::Shell => highlight_shell_line(line, base_fg, row_bg, pal),
        CodeLang::Rust | CodeLang::TsJs | CodeLang::Python | CodeLang::Plain => {
            highlight_general_code_line(line, lang, base_fg, row_bg, pal)
        }
    }
}

/// Renders a multi-line fenced code block with a subtle `code_block_bg` tint and `▎` left gutter,
/// strictly free of 4-sided ASCII borders (`┌┐└┘`).
pub fn render_highlighted_code_block(
    code: &str,
    fence_tag: &str,
    max_cols: usize,
    pal: TuiPalette,
) -> Vec<Line<'static>> {
    if max_cols == 0 {
        return Vec::new();
    }
    let lang = CodeLang::from_fence_tag(fence_tag);
    let bg = if pal.no_color {
        Color::Reset
    } else {
        pal.code_block_bg
    };
    let gutter_fg = if pal.no_color {
        Color::Reset
    } else {
        pal.unfocused_border
    };
    let gutter_style = apply_bg(Style::default().fg(gutter_fg), bg);

    let label = if fence_tag.trim().is_empty() {
        lang.badge_label(fence_tag).to_string()
    } else {
        fence_tag
            .split_whitespace()
            .next()
            .unwrap_or("code")
            .to_string()
    };

    let mut out = Vec::new();
    let body_budget = max_cols.saturating_sub(3).max(1);

    // Subtle top language tag row (`▎ rust`)
    let hdr_text = format!(" {label}");
    let hdr_w = 1 + display_width(&hdr_text);
    let hdr_pad = max_cols.saturating_sub(hdr_w);
    let hdr_style = if pal.no_color {
        Style::default().add_modifier(Modifier::DIM | Modifier::BOLD)
    } else {
        apply_bg(
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
            bg,
        )
    };
    out.push(Line::from(vec![
        Span::styled("▎", gutter_style),
        Span::styled(hdr_text, hdr_style),
        Span::styled(" ".repeat(hdr_pad), apply_bg(Style::default(), bg)),
    ]));

    for raw_line in code.lines() {
        let untabbed = raw_line.trim_end_matches('\r').replace('\t', "    ");
        let wrapped_segments = if untabbed.is_empty() {
            vec![String::new()]
        } else {
            wrap_lines_cjk(&untabbed, body_budget)
        };
        for seg in wrapped_segments {
            let seg_w = display_width(&seg);
            let mut row_spans = Vec::with_capacity(8);
            row_spans.push(Span::styled("▎ ", gutter_style));
            let base_fg = if pal.text_primary == Color::Reset {
                Color::Reset
            } else {
                pal.text_primary
            };
            row_spans.extend(highlight_code_line(&seg, lang, base_fg, bg, pal));
            let used = 2 + seg_w;
            if used < max_cols {
                row_spans.push(Span::styled(
                    " ".repeat(max_cols - used),
                    apply_bg(Style::default(), bg),
                ));
            }
            out.push(Line::from(row_spans));
        }
    }

    out
}

fn apply_bg(style: Style, bg: Color) -> Style {
    if bg == Color::Reset {
        style
    } else {
        style.bg(bg)
    }
}

fn highlight_diff_fence_line(line: &str, bg: Color, pal: TuiPalette) -> Vec<Span<'static>> {
    if line.starts_with("+++") || line.starts_with("---") {
        vec![Span::styled(
            line.to_string(),
            apply_bg(
                Style::default()
                    .fg(pal.focus_border)
                    .add_modifier(Modifier::BOLD),
                bg,
            ),
        )]
    } else if line.starts_with("@@") {
        vec![Span::styled(
            line.to_string(),
            apply_bg(Style::default().fg(pal.intent_info), bg),
        )]
    } else if line.starts_with('+') {
        vec![Span::styled(
            line.to_string(),
            apply_bg(Style::default().fg(pal.intent_success), bg),
        )]
    } else if line.starts_with('-') {
        vec![Span::styled(
            line.to_string(),
            apply_bg(Style::default().fg(pal.intent_danger), bg),
        )]
    } else {
        vec![Span::styled(
            line.to_string(),
            apply_bg(Style::default().fg(pal.text_secondary), bg),
        )]
    }
}

fn highlight_json_line(
    line: &str,
    base_fg: Color,
    bg: Color,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut chars = line.chars().peekable();
    let mut plain = String::new();

    while let Some(ch) = chars.next() {
        if ch == '"' {
            if !plain.is_empty() {
                spans.extend(style_json_scalars(&std::mem::take(&mut plain), base_fg, bg, pal));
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
            let mut ws = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    ws.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            let is_key = chars.peek() == Some(&':');
            let color = if is_key {
                pal.intent_info
            } else {
                pal.intent_success
            };
            let st = if is_key {
                apply_bg(Style::default().fg(color).add_modifier(Modifier::BOLD), bg)
            } else {
                apply_bg(Style::default().fg(color), bg)
            };
            spans.push(Span::styled(lit, st));
            if !ws.is_empty() {
                spans.push(Span::styled(ws, apply_bg(Style::default().fg(base_fg), bg)));
            }
        } else {
            plain.push(ch);
        }
    }
    if !plain.is_empty() {
        spans.extend(style_json_scalars(&plain, base_fg, bg, pal));
    }
    spans
}

fn style_json_scalars(
    chunk: &str,
    base_fg: Color,
    bg: Color,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut token = String::new();
    for ch in chunk.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
            token.push(ch);
        } else {
            if !token.is_empty() {
                let w = std::mem::take(&mut token);
                let fg = if matches!(w.as_str(), "true" | "false" | "null")
                    || w.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-')
                {
                    pal.intent_accent
                } else {
                    base_fg
                };
                out.push(Span::styled(w, apply_bg(Style::default().fg(fg), bg)));
            }
            out.push(Span::styled(
                ch.to_string(),
                apply_bg(Style::default().fg(pal.text_muted), bg),
            ));
        }
    }
    if !token.is_empty() {
        let fg = if matches!(token.as_str(), "true" | "false" | "null")
            || token
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c == '-')
        {
            pal.intent_accent
        } else {
            base_fg
        };
        out.push(Span::styled(token, apply_bg(Style::default().fg(fg), bg)));
    }
    out
}

fn highlight_toml_line(
    line: &str,
    base_fg: Color,
    bg: Color,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return vec![Span::styled(
            line.to_string(),
            apply_bg(
                Style::default()
                    .fg(pal.text_muted)
                    .add_modifier(Modifier::ITALIC),
                bg,
            ),
        )];
    }
    if trimmed.starts_with('[') {
        return vec![Span::styled(
            line.to_string(),
            apply_bg(
                Style::default()
                    .fg(pal.focus_border)
                    .add_modifier(Modifier::BOLD),
                bg,
            ),
        )];
    }
    if let Some(eq_idx) = line.find('=') {
        let (left, right) = line.split_at(eq_idx);
        let mut spans = vec![
            Span::styled(
                left.to_string(),
                apply_bg(Style::default().fg(pal.intent_info), bg),
            ),
            Span::styled("=", apply_bg(Style::default().fg(pal.text_muted), bg)),
        ];
        spans.extend(highlight_general_code_line(
            &right[1..],
            CodeLang::Python,
            base_fg,
            bg,
            pal,
        ));
        return spans;
    }
    highlight_general_code_line(line, CodeLang::Python, base_fg, bg, pal)
}

fn highlight_shell_line(
    line: &str,
    base_fg: Color,
    bg: Color,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return vec![Span::styled(
            line.to_string(),
            apply_bg(
                Style::default()
                    .fg(pal.text_muted)
                    .add_modifier(Modifier::ITALIC),
                bg,
            ),
        )];
    }

    let mut spans = Vec::new();
    let mut rest = line;
    if let Some(after_prompt) = rest.strip_prefix("$ ") {
        spans.push(Span::styled(
            "$ ",
            apply_bg(
                Style::default()
                    .fg(pal.text_muted)
                    .add_modifier(Modifier::BOLD),
                bg,
            ),
        ));
        rest = after_prompt;
    }

    let mut chars = rest.chars().peekable();
    let mut tok = String::new();
    let mut first_word = true;

    let flush_shell_tok =
        |t: &mut String, first: &mut bool, out: &mut Vec<Span<'static>>| {
            if t.is_empty() {
                return;
            }
            let word = std::mem::take(t);
            let style = if word.starts_with('$') {
                apply_bg(Style::default().fg(pal.intent_warning), bg)
            } else if word.starts_with('-') {
                apply_bg(Style::default().fg(pal.intent_accent), bg)
            } else if SHELL_COMMANDS.contains(&word.as_str()) || *first {
                *first = false;
                apply_bg(
                    Style::default()
                        .fg(pal.intent_info)
                        .add_modifier(Modifier::BOLD),
                    bg,
                )
            } else {
                *first = false;
                apply_bg(Style::default().fg(base_fg), bg)
            };
            out.push(Span::styled(word, style));
        };

    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            flush_shell_tok(&mut tok, &mut first_word, &mut spans);
            first_word = false;
            let mut lit = String::from(ch);
            let mut escaped = false;
            for c in chars.by_ref() {
                lit.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' && ch == '"' {
                    escaped = true;
                } else if c == ch {
                    break;
                }
            }
            spans.push(Span::styled(
                lit,
                apply_bg(Style::default().fg(pal.intent_success), bg),
            ));
        } else if ch.is_whitespace() || matches!(ch, '|' | '&' | ';' | '>' | '<' | '(' | ')') {
            flush_shell_tok(&mut tok, &mut first_word, &mut spans);
            if matches!(ch, '|' | '&' | ';') {
                first_word = true;
            }
            let fg = if ch.is_whitespace() {
                base_fg
            } else {
                pal.intent_accent
            };
            spans.push(Span::styled(
                ch.to_string(),
                apply_bg(Style::default().fg(fg), bg),
            ));
        } else {
            tok.push(ch);
        }
    }
    flush_shell_tok(&mut tok, &mut first_word, &mut spans);
    spans
}

fn highlight_general_code_line(
    line: &str,
    lang: CodeLang,
    base_fg: Color,
    bg: Color,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    let comment_marker = match lang {
        CodeLang::Python => Some("#"),
        CodeLang::Rust | CodeLang::TsJs => Some("//"),
        _ => None,
    };

    if let Some(marker) = comment_marker
        && let Some(comment_idx) = find_unquoted_marker(line, marker)
    {
        let (before, comment) = line.split_at(comment_idx);
        let mut spans = tokenize_code_non_comment(before, lang, base_fg, bg, pal);
        spans.push(Span::styled(
            comment.to_string(),
            apply_bg(
                Style::default()
                    .fg(pal.text_muted)
                    .add_modifier(Modifier::ITALIC),
                bg,
            ),
        ));
        return spans;
    }

    tokenize_code_non_comment(line, lang, base_fg, bg, pal)
}

fn find_unquoted_marker(line: &str, marker: &str) -> Option<usize> {
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        if matches!(ch, '"' | '\'' | '`') {
            in_quote = Some(ch);
            continue;
        }
        if line[idx..].starts_with(marker) {
            return Some(idx);
        }
    }
    None
}

fn tokenize_code_non_comment(
    code: &str,
    lang: CodeLang,
    base_fg: Color,
    bg: Color,
    pal: TuiPalette,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut current = String::new();
    let mut chars = code.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '#' && lang == CodeLang::Rust && chars.peek() == Some(&'[') {
            if !current.is_empty() {
                spans.push(style_ident(std::mem::take(&mut current), lang, base_fg, bg, pal));
            }
            let mut attr = String::from('#');
            let mut depth = 0usize;
            for c in chars.by_ref() {
                attr.push(c);
                if c == '[' {
                    depth += 1;
                } else if c == ']' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
            }
            spans.push(Span::styled(
                attr,
                apply_bg(Style::default().fg(pal.intent_warning), bg),
            ));
        } else if ch == '@' && matches!(lang, CodeLang::Python | CodeLang::TsJs) {
            if !current.is_empty() {
                spans.push(style_ident(std::mem::take(&mut current), lang, base_fg, bg, pal));
            }
            let mut dec = String::from('@');
            while let Some(&c) = chars.peek() {
                if c.is_alphanumeric() || c == '_' || c == '.' {
                    dec.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            spans.push(Span::styled(
                dec,
                apply_bg(Style::default().fg(pal.intent_warning), bg),
            ));
        } else if ch == '"' || ch == '`' || (ch == '\'' && lang != CodeLang::Rust) {
            if !current.is_empty() {
                spans.push(style_ident(std::mem::take(&mut current), lang, base_fg, bg, pal));
            }
            let mut lit = String::from(ch);
            let mut escaped = false;
            for c in chars.by_ref() {
                lit.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == ch {
                    break;
                }
            }
            spans.push(Span::styled(
                lit,
                apply_bg(Style::default().fg(pal.intent_warning), bg),
            ));
        } else if ch.is_alphanumeric() || ch == '_' {
            current.push(ch);
        } else {
            if !current.is_empty() {
                let word = std::mem::take(&mut current);
                if ch == '!' && lang == CodeLang::Rust {
                    spans.push(Span::styled(
                        format!("{word}!"),
                        apply_bg(
                            Style::default()
                                .fg(pal.intent_info)
                                .add_modifier(Modifier::BOLD),
                            bg,
                        ),
                    ));
                    continue;
                }
                spans.push(style_ident(word, lang, base_fg, bg, pal));
            }
            spans.push(Span::styled(
                ch.to_string(),
                apply_bg(Style::default().fg(base_fg), bg),
            ));
        }
    }
    if !current.is_empty() {
        spans.push(style_ident(current, lang, base_fg, bg, pal));
    }
    spans
}

fn style_ident(
    word: String,
    lang: CodeLang,
    base_fg: Color,
    bg: Color,
    pal: TuiPalette,
) -> Span<'static> {
    let is_kw = match lang {
        CodeLang::Rust => RUST_KEYWORDS.contains(&word.as_str()),
        CodeLang::TsJs => TS_KEYWORDS.contains(&word.as_str()),
        CodeLang::Python => PY_KEYWORDS.contains(&word.as_str()),
        _ => RUST_KEYWORDS.contains(&word.as_str()) || TS_KEYWORDS.contains(&word.as_str()),
    };

    if is_kw {
        Span::styled(
            word,
            apply_bg(
                Style::default()
                    .fg(pal.intent_accent)
                    .add_modifier(Modifier::BOLD),
                bg,
            ),
        )
    } else if word.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        Span::styled(word, apply_bg(Style::default().fg(pal.intent_warning), bg))
    } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        Span::styled(word, apply_bg(Style::default().fg(pal.focus_border), bg))
    } else {
        Span::styled(word, apply_bg(Style::default().fg(base_fg), bg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme::TuiThemeMode;

    #[test]
    fn multi_language_syntax_highlighter_handles_rust_ts_python_json_shell() {
        let pal = TuiPalette::from_theme(TuiThemeMode::Dark, false);
        for (tag, snippet) in [
            ("rust", "pub async fn connect() -> Result<(), Error> { println!(\"ok\"); } // fast"),
            ("ts", "export async function fetchSession(id: string): Promise<void> { return; }"),
            ("python", "@dataclass\ndef compute(items: list[str]) -> bool: # check"),
            ("json", "{\"mode\": \"auto_edit\", \"count\": 42, \"ok\": true}"),
            ("toml", "[package]\nname = \"nexus-cli\""),
            ("bash", "$ cargo test -p nexus-cli --quiet"),
            ("diff", "+pub fn inline_mode() {}"),
        ] {
            let lines = render_highlighted_code_block(snippet, tag, 88, pal);
            assert!(lines.len() >= 2, "expected header + code lines for {tag}");
        }
    }
}

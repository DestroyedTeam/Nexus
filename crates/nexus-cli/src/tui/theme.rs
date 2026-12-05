//! Multi-preset TrueColor terminal theme engine (`Auto`, `TokyoNight`/`Dark`, `CodexSlate`,
//! `PaperLight`/`Light`, `SolarizedDark`, plus `~/.nexus/themes/<name>.json` overrides)
//! with strict `NO_COLOR` compliance and `nexus-vault` (`ui.theme` + `ui.theme_preset`) sync.

use nexus_types::{ConfigPatchOp, PermissionMode};
use ratatui::style::{Color, Modifier, Style};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TuiThemeMode {
    /// Inherits native terminal background/foreground (`Color::Reset`) while applying subtle
    /// TrueColor surface tints for user turns, tool cards, code blocks, and mode hairlines.
    #[default]
    Auto,
    /// Curated Tokyo Night dark TrueColor palette (`dark` / `tokyo-night`).
    Dark,
    /// Curated Codex high-contrast slate dark palette (`codex-slate` / `linear-carbon`).
    CodexSlate,
    /// Curated crisp daylight paper palette (`light` / `paper-light`).
    Light,
    /// Curated Ethan Schoonover Solarized Dark palette (`solarized-dark` / `solarized`).
    SolarizedDark,
    /// User-defined JSON theme loaded from `~/.nexus/themes/<name>.json`.
    Custom,
}

impl TuiThemeMode {
    pub fn from_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "system" | "tahoe-glass" => Some(Self::Auto),
            "dark" | "tokyo-night" | "tokyonight" | "tokyo_night" => Some(Self::Dark),
            "codex-slate" | "codex_slate" | "codex" | "linear-carbon" | "slate" => {
                Some(Self::CodexSlate)
            }
            "light" | "paper-light" | "paper_light" | "paper" => Some(Self::Light),
            "solarized-dark" | "solarized_dark" | "solarized" => Some(Self::SolarizedDark),
            _ => None,
        }
    }

    /// Canonical `ui.theme` mode value (`"auto" | "dark" | "light"`) validated by `nexus-vault`.
    pub const fn as_config_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark | Self::CodexSlate | Self::SolarizedDark | Self::Custom => "dark",
            Self::Light => "light",
        }
    }

    /// Canonical `ui.theme_preset` value validated by `nexus-vault` (`None` for pure `Auto` or `Custom`).
    pub const fn as_vault_preset_str(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Dark => Some("tokyo-night"),
            Self::CodexSlate => Some("linear-carbon"),
            Self::Light => Some("paper-light"),
            Self::SolarizedDark => Some("solarized"),
            Self::Custom => None,
        }
    }

    pub const fn status_tag(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Dark => "TokyoNight",
            Self::CodexSlate => "CodexSlate",
            Self::Light => "PaperLight",
            Self::SolarizedDark => "Solarized",
            Self::Custom => "Custom",
        }
    }

    pub const fn cycle_next(self) -> Self {
        match self {
            Self::Auto => Self::Dark,
            Self::Dark => Self::CodexSlate,
            Self::CodexSlate => Self::Light,
            Self::Light => Self::SolarizedDark,
            Self::SolarizedDark | Self::Custom => Self::Auto,
        }
    }

    /// Builds `nexus-vault`-compliant L0 config patch operations for `/theme` switches.
    pub fn to_vault_patch_ops(self, custom_appearance_light: Option<bool>) -> Vec<ConfigPatchOp> {
        let theme_val = match (self, custom_appearance_light) {
            (Self::Custom, Some(true)) => "light",
            (Self::Custom, Some(false)) => "dark",
            _ => self.as_config_str(),
        };
        let mut ops = vec![ConfigPatchOp::Set {
            path: vec!["ui".into(), "theme".into()],
            value: serde_json::json!(theme_val),
        }];
        if let Some(preset) = self.as_vault_preset_str() {
            ops.push(ConfigPatchOp::Set {
                path: vec!["ui".into(), "theme_preset".into()],
                value: serde_json::json!(preset),
            });
        }
        ops
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TuiPalette {
    pub mode: TuiThemeMode,
    pub is_light: bool,
    pub no_color: bool,
    pub canvas_bg: Color,
    pub surface_header_bg: Color,
    pub surface_footer_bg: Color,
    pub surface_modal_bg: Color,
    pub user_surface_bg: Color,
    pub user_accent_fg: Color,
    pub code_block_bg: Color,
    pub card_surface_bg: Color,
    pub tool_pending_bg: Color,
    pub tool_success_bg: Color,
    pub tool_error_bg: Color,
    pub diff_add_inline_bg: Color,
    pub diff_del_inline_bg: Color,
    pub mode_plan: Color,
    pub mode_ask: Color,
    pub mode_auto_edit: Color,
    pub mode_full_access: Color,
    pub brand_fg: Color,
    pub brand_bg: Color,
    pub focus_border: Color,
    pub unfocused_border: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub intent_info: Color,
    pub intent_accent: Color,
    pub intent_success: Color,
    pub intent_warning: Color,
    pub intent_danger: Color,
}

#[derive(Debug, Clone, Deserialize)]
struct CustomThemeJson {
    #[serde(default)]
    appearance: Option<String>,
    #[serde(default)]
    canvas_bg: Option<String>,
    #[serde(default)]
    user_surface_bg: Option<String>,
    #[serde(default)]
    user_accent_fg: Option<String>,
    #[serde(default)]
    code_block_bg: Option<String>,
    #[serde(default)]
    card_surface_bg: Option<String>,
    #[serde(default)]
    tool_pending_bg: Option<String>,
    #[serde(default)]
    tool_success_bg: Option<String>,
    #[serde(default)]
    tool_error_bg: Option<String>,
    #[serde(default)]
    text_primary: Option<String>,
    #[serde(default)]
    text_secondary: Option<String>,
    #[serde(default)]
    text_muted: Option<String>,
    #[serde(default)]
    focus_border: Option<String>,
    #[serde(default)]
    intent_info: Option<String>,
    #[serde(default)]
    intent_accent: Option<String>,
    #[serde(default)]
    intent_success: Option<String>,
    #[serde(default)]
    intent_warning: Option<String>,
    #[serde(default)]
    intent_danger: Option<String>,
    #[serde(default)]
    mode_plan: Option<String>,
    #[serde(default)]
    mode_ask: Option<String>,
    #[serde(default)]
    mode_auto_edit: Option<String>,
    #[serde(default)]
    mode_full_access: Option<String>,
}

pub fn parse_hex_color(raw: &str) -> Option<Color> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("reset") || trimmed.eq_ignore_ascii_case("default") {
        return Some(Color::Reset);
    }
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color::Rgb(r, g, b))
}

pub fn default_themes_dir() -> Option<PathBuf> {
    if let Some(override_dir) = std::env::var_os("NEXUS_THEMES_DIR")
        && !override_dir.is_empty()
    {
        return Some(PathBuf::from(override_dir));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".nexus").join("themes"))
}

impl TuiPalette {
    /// Resolves palette for `TuiThemeMode::Auto` respecting `NO_COLOR`.
    pub fn resolve() -> Self {
        Self::resolve_for(TuiThemeMode::Auto)
    }

    /// Resolves palette for the requested `mode`, overriding with monochrome `Color::Reset`
    /// whenever non-empty `NO_COLOR` is set in the environment (https://no-color.org).
    pub fn resolve_for(mode: TuiThemeMode) -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        Self::from_theme(mode, no_color)
    }

    /// Backwards-compatible constructor used by `NO_COLOR` accessibility tests.
    pub fn for_mode(no_color: bool) -> Self {
        Self::from_theme(TuiThemeMode::Auto, no_color)
    }

    /// Loads a custom JSON theme from `~/.nexus/themes/<name>.json` (or `$NEXUS_THEMES_DIR/<name>.json`).
    pub fn load_custom_named(name: &str) -> Option<Self> {
        let safe_name = name.trim().trim_end_matches(".json");
        if safe_name.is_empty()
            || safe_name.contains('/')
            || safe_name.contains('\\')
            || safe_name.contains("..")
        {
            return None;
        }
        let dir = default_themes_dir()?;
        Self::load_custom_from_path(&dir.join(format!("{safe_name}.json")))
    }

    pub fn load_custom_from_path(path: &Path) -> Option<Self> {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        Self::load_custom_from_path_with_no_color(path, no_color)
    }

    fn load_custom_from_path_with_no_color(path: &Path, no_color: bool) -> Option<Self> {
        let raw = std::fs::read_to_string(path).ok()?;
        let parsed: CustomThemeJson = serde_json::from_str(&raw).ok()?;
        if no_color {
            return Some(Self::from_theme(TuiThemeMode::Custom, true));
        }
        let is_light = parsed
            .appearance
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("light"));
        let mut base = Self::from_theme(
            if is_light {
                TuiThemeMode::Light
            } else {
                TuiThemeMode::Dark
            },
            false,
        );
        base.mode = TuiThemeMode::Custom;
        base.is_light = is_light;

        if let Some(c) = parsed.canvas_bg.as_deref().and_then(parse_hex_color) {
            base.canvas_bg = c;
        }
        if let Some(c) = parsed.user_surface_bg.as_deref().and_then(parse_hex_color) {
            base.user_surface_bg = c;
        }
        if let Some(c) = parsed.user_accent_fg.as_deref().and_then(parse_hex_color) {
            base.user_accent_fg = c;
        }
        if let Some(c) = parsed.code_block_bg.as_deref().and_then(parse_hex_color) {
            base.code_block_bg = c;
        }
        if let Some(c) = parsed.card_surface_bg.as_deref().and_then(parse_hex_color) {
            base.card_surface_bg = c;
            base.surface_modal_bg = c;
        }
        if let Some(c) = parsed.tool_pending_bg.as_deref().and_then(parse_hex_color) {
            base.tool_pending_bg = c;
        }
        if let Some(c) = parsed.tool_success_bg.as_deref().and_then(parse_hex_color) {
            base.tool_success_bg = c;
        }
        if let Some(c) = parsed.tool_error_bg.as_deref().and_then(parse_hex_color) {
            base.tool_error_bg = c;
        }
        if let Some(c) = parsed.text_primary.as_deref().and_then(parse_hex_color) {
            base.text_primary = c;
        }
        if let Some(c) = parsed.text_secondary.as_deref().and_then(parse_hex_color) {
            base.text_secondary = c;
        }
        if let Some(c) = parsed.text_muted.as_deref().and_then(parse_hex_color) {
            base.text_muted = c;
        }
        if let Some(c) = parsed.focus_border.as_deref().and_then(parse_hex_color) {
            base.focus_border = c;
            base.brand_bg = c;
        }
        if let Some(c) = parsed.intent_info.as_deref().and_then(parse_hex_color) {
            base.intent_info = c;
        }
        if let Some(c) = parsed.intent_accent.as_deref().and_then(parse_hex_color) {
            base.intent_accent = c;
        }
        if let Some(c) = parsed.intent_success.as_deref().and_then(parse_hex_color) {
            base.intent_success = c;
        }
        if let Some(c) = parsed.intent_warning.as_deref().and_then(parse_hex_color) {
            base.intent_warning = c;
        }
        if let Some(c) = parsed.intent_danger.as_deref().and_then(parse_hex_color) {
            base.intent_danger = c;
        }
        if let Some(c) = parsed.mode_plan.as_deref().and_then(parse_hex_color) {
            base.mode_plan = c;
        }
        if let Some(c) = parsed.mode_ask.as_deref().and_then(parse_hex_color) {
            base.mode_ask = c;
        }
        if let Some(c) = parsed.mode_auto_edit.as_deref().and_then(parse_hex_color) {
            base.mode_auto_edit = c;
        }
        if let Some(c) = parsed.mode_full_access.as_deref().and_then(parse_hex_color) {
            base.mode_full_access = c;
        }
        Some(base)
    }

    pub const fn from_theme(mode: TuiThemeMode, no_color: bool) -> Self {
        if no_color {
            return Self {
                mode,
                is_light: false,
                no_color: true,
                canvas_bg: Color::Reset,
                surface_header_bg: Color::Reset,
                surface_footer_bg: Color::Reset,
                surface_modal_bg: Color::Reset,
                user_surface_bg: Color::Reset,
                user_accent_fg: Color::Reset,
                code_block_bg: Color::Reset,
                card_surface_bg: Color::Reset,
                tool_pending_bg: Color::Reset,
                tool_success_bg: Color::Reset,
                tool_error_bg: Color::Reset,
                diff_add_inline_bg: Color::Reset,
                diff_del_inline_bg: Color::Reset,
                mode_plan: Color::Reset,
                mode_ask: Color::Reset,
                mode_auto_edit: Color::Reset,
                mode_full_access: Color::Reset,
                brand_fg: Color::Reset,
                brand_bg: Color::Reset,
                focus_border: Color::Reset,
                unfocused_border: Color::Reset,
                text_primary: Color::Reset,
                text_secondary: Color::Reset,
                text_muted: Color::Reset,
                intent_info: Color::Reset,
                intent_accent: Color::Reset,
                intent_success: Color::Reset,
                intent_warning: Color::Reset,
                intent_danger: Color::Reset,
            };
        }

        match mode {
            TuiThemeMode::Auto => Self {
                mode,
                is_light: false,
                no_color: false,
                canvas_bg: Color::Reset,
                surface_header_bg: Color::Reset,
                surface_footer_bg: Color::Reset,
                surface_modal_bg: Color::Rgb(31, 34, 48),
                user_surface_bg: Color::Rgb(38, 40, 52), // #262834
                user_accent_fg: Color::Rgb(122, 162, 247), // #7aa2f7
                code_block_bg: Color::Rgb(27, 29, 40),   // #1b1d28
                card_surface_bg: Color::Rgb(31, 34, 48), // #1f2230
                tool_pending_bg: Color::Rgb(36, 38, 50), // #242632
                tool_success_bg: Color::Rgb(29, 42, 34), // #1d2a22
                tool_error_bg: Color::Rgb(47, 31, 34),   // #2f1f22
                diff_add_inline_bg: Color::Rgb(34, 68, 48),
                diff_del_inline_bg: Color::Rgb(78, 34, 40),
                mode_plan: Color::Rgb(86, 182, 194), // #56b6c2
                mode_ask: Color::Rgb(122, 162, 247), // #7aa2f7
                mode_auto_edit: Color::Rgb(224, 175, 104), // #e0af68
                mode_full_access: Color::Rgb(247, 118, 142), // #f7768e
                brand_fg: Color::Rgb(18, 20, 28),
                brand_bg: Color::Rgb(86, 182, 194),
                focus_border: Color::Rgb(122, 162, 247),
                unfocused_border: Color::Rgb(74, 80, 102),
                text_primary: Color::Reset,
                text_secondary: Color::Reset,
                text_muted: Color::Rgb(124, 132, 155),
                intent_info: Color::Rgb(122, 162, 247),
                intent_accent: Color::Rgb(187, 154, 247),
                intent_success: Color::Rgb(158, 206, 106),
                intent_warning: Color::Rgb(224, 175, 104),
                intent_danger: Color::Rgb(247, 118, 142),
            },
            TuiThemeMode::Dark | TuiThemeMode::Custom => Self {
                mode,
                is_light: false,
                no_color: false,
                canvas_bg: Color::Rgb(15, 17, 23),
                surface_header_bg: Color::Rgb(20, 23, 31),
                surface_footer_bg: Color::Rgb(20, 23, 31),
                surface_modal_bg: Color::Rgb(26, 29, 42),
                user_surface_bg: Color::Rgb(38, 40, 52), // #262834
                user_accent_fg: Color::Rgb(122, 162, 247),
                code_block_bg: Color::Rgb(24, 26, 36),
                card_surface_bg: Color::Rgb(28, 31, 44),
                tool_pending_bg: Color::Rgb(36, 38, 50), // #242632
                tool_success_bg: Color::Rgb(29, 42, 34), // #1d2a22
                tool_error_bg: Color::Rgb(47, 31, 34),   // #2f1f22
                diff_add_inline_bg: Color::Rgb(34, 72, 50),
                diff_del_inline_bg: Color::Rgb(82, 36, 42),
                mode_plan: Color::Rgb(86, 182, 194), // #56b6c2
                mode_ask: Color::Rgb(122, 162, 247), // #7aa2f7
                mode_auto_edit: Color::Rgb(224, 175, 104), // #e0af68
                mode_full_access: Color::Rgb(247, 118, 142), // #f7768e
                brand_fg: Color::Rgb(15, 17, 23),
                brand_bg: Color::Rgb(86, 194, 214),
                focus_border: Color::Rgb(122, 162, 247),
                unfocused_border: Color::Rgb(62, 70, 88),
                text_primary: Color::Rgb(230, 234, 242),
                text_secondary: Color::Rgb(172, 180, 196),
                text_muted: Color::Rgb(110, 120, 140),
                intent_info: Color::Rgb(122, 162, 247),
                intent_accent: Color::Rgb(187, 154, 247),
                intent_success: Color::Rgb(158, 206, 106),
                intent_warning: Color::Rgb(224, 175, 104),
                intent_danger: Color::Rgb(247, 118, 142),
            },
            TuiThemeMode::CodexSlate => Self {
                mode,
                is_light: false,
                no_color: false,
                canvas_bg: Color::Rgb(13, 15, 18),
                surface_header_bg: Color::Rgb(18, 21, 26),
                surface_footer_bg: Color::Rgb(18, 21, 26),
                surface_modal_bg: Color::Rgb(24, 28, 35),
                user_surface_bg: Color::Rgb(32, 37, 46),
                user_accent_fg: Color::Rgb(56, 189, 248),
                code_block_bg: Color::Rgb(20, 24, 30),
                card_surface_bg: Color::Rgb(25, 30, 38),
                tool_pending_bg: Color::Rgb(34, 38, 48),
                tool_success_bg: Color::Rgb(24, 42, 33),
                tool_error_bg: Color::Rgb(48, 28, 32),
                diff_add_inline_bg: Color::Rgb(30, 68, 46),
                diff_del_inline_bg: Color::Rgb(78, 32, 38),
                mode_plan: Color::Rgb(86, 182, 194),
                mode_ask: Color::Rgb(122, 162, 247),
                mode_auto_edit: Color::Rgb(224, 175, 104),
                mode_full_access: Color::Rgb(247, 118, 142),
                brand_fg: Color::Rgb(13, 15, 18),
                brand_bg: Color::Rgb(56, 189, 248),
                focus_border: Color::Rgb(56, 189, 248),
                unfocused_border: Color::Rgb(63, 71, 86),
                text_primary: Color::Rgb(236, 240, 245),
                text_secondary: Color::Rgb(176, 185, 198),
                text_muted: Color::Rgb(112, 122, 138),
                intent_info: Color::Rgb(56, 189, 248),
                intent_accent: Color::Rgb(167, 139, 250),
                intent_success: Color::Rgb(74, 222, 128),
                intent_warning: Color::Rgb(251, 191, 36),
                intent_danger: Color::Rgb(248, 113, 113),
            },
            TuiThemeMode::Light => Self {
                mode,
                is_light: true,
                no_color: false,
                canvas_bg: Color::Rgb(250, 250, 252),
                surface_header_bg: Color::Rgb(242, 244, 248),
                surface_footer_bg: Color::Rgb(242, 244, 248),
                surface_modal_bg: Color::Rgb(245, 246, 250),
                user_surface_bg: Color::Rgb(236, 238, 243), // #eceef3
                user_accent_fg: Color::Rgb(37, 99, 235),
                code_block_bg: Color::Rgb(241, 243, 248),
                card_surface_bg: Color::Rgb(240, 242, 247),
                tool_pending_bg: Color::Rgb(235, 238, 246),
                tool_success_bg: Color::Rgb(227, 243, 233),
                tool_error_bg: Color::Rgb(250, 230, 232),
                diff_add_inline_bg: Color::Rgb(198, 236, 212),
                diff_del_inline_bg: Color::Rgb(248, 202, 206),
                mode_plan: Color::Rgb(14, 116, 144),
                mode_ask: Color::Rgb(37, 99, 235),
                mode_auto_edit: Color::Rgb(180, 83, 9),
                mode_full_access: Color::Rgb(190, 18, 60),
                brand_fg: Color::Rgb(250, 250, 252),
                brand_bg: Color::Rgb(14, 116, 144),
                focus_border: Color::Rgb(14, 116, 144),
                unfocused_border: Color::Rgb(192, 200, 214),
                text_primary: Color::Rgb(24, 27, 34),
                text_secondary: Color::Rgb(74, 82, 98),
                text_muted: Color::Rgb(126, 135, 152),
                intent_info: Color::Rgb(29, 78, 216),
                intent_accent: Color::Rgb(126, 34, 206),
                intent_success: Color::Rgb(21, 128, 61),
                intent_warning: Color::Rgb(180, 83, 9),
                intent_danger: Color::Rgb(185, 28, 28),
            },
            TuiThemeMode::SolarizedDark => Self {
                mode,
                is_light: false,
                no_color: false,
                canvas_bg: Color::Rgb(0, 43, 54),
                surface_header_bg: Color::Rgb(7, 54, 66),
                surface_footer_bg: Color::Rgb(7, 54, 66),
                surface_modal_bg: Color::Rgb(7, 54, 66),
                user_surface_bg: Color::Rgb(10, 60, 74),
                user_accent_fg: Color::Rgb(38, 139, 210),
                code_block_bg: Color::Rgb(5, 50, 62),
                card_surface_bg: Color::Rgb(9, 58, 71),
                tool_pending_bg: Color::Rgb(11, 58, 72),
                tool_success_bg: Color::Rgb(14, 64, 54),
                tool_error_bg: Color::Rgb(64, 34, 42),
                diff_add_inline_bg: Color::Rgb(22, 82, 64),
                diff_del_inline_bg: Color::Rgb(86, 40, 48),
                mode_plan: Color::Rgb(42, 161, 152),
                mode_ask: Color::Rgb(38, 139, 210),
                mode_auto_edit: Color::Rgb(181, 137, 0),
                mode_full_access: Color::Rgb(220, 50, 47),
                brand_fg: Color::Rgb(0, 43, 54),
                brand_bg: Color::Rgb(42, 161, 152),
                focus_border: Color::Rgb(42, 161, 152),
                unfocused_border: Color::Rgb(88, 110, 117),
                text_primary: Color::Rgb(238, 232, 213),
                text_secondary: Color::Rgb(147, 161, 161),
                text_muted: Color::Rgb(101, 123, 131),
                intent_info: Color::Rgb(38, 139, 210),
                intent_accent: Color::Rgb(108, 113, 196),
                intent_success: Color::Rgb(133, 153, 0),
                intent_warning: Color::Rgb(181, 137, 0),
                intent_danger: Color::Rgb(220, 50, 47),
            },
        }
    }

    pub const fn permission_mode_color(self, mode: PermissionMode) -> Color {
        if self.no_color {
            return Color::Reset;
        }
        match mode {
            PermissionMode::Plan => self.mode_plan,
            PermissionMode::Ask => self.mode_ask,
            PermissionMode::AutoEdit => self.mode_auto_edit,
            PermissionMode::FullAccess => self.mode_full_access,
        }
    }

    pub fn permission_hairline_style(self, mode: PermissionMode, focused: bool) -> Style {
        if self.no_color {
            if focused {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default().add_modifier(Modifier::DIM)
            }
        } else {
            let fg = self.permission_mode_color(mode);
            if focused {
                Style::default().fg(fg)
            } else {
                Style::default().fg(fg).add_modifier(Modifier::DIM)
            }
        }
    }

    pub fn pane_border(self, focused: bool) -> Style {
        if focused {
            let base = Style::default().add_modifier(Modifier::BOLD);
            if self.no_color {
                base
            } else {
                base.fg(self.focus_border)
            }
        } else if self.no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.unfocused_border)
        }
    }

    pub fn brand_pill(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            Style::default()
                .fg(self.brand_fg)
                .bg(self.brand_bg)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn secondary_text(self) -> Style {
        if self.no_color || self.mode == TuiThemeMode::Auto {
            Style::default()
                .fg(self.text_secondary)
                .add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.text_secondary)
        }
    }

    pub fn muted_text(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.text_muted)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_theme_preserves_terminal_native_reset_canvas_and_foreground() {
        let auto = TuiPalette::from_theme(TuiThemeMode::Auto, false);
        assert_eq!(auto.canvas_bg, Color::Reset);
        assert_eq!(auto.surface_header_bg, Color::Reset);
        assert_eq!(auto.surface_footer_bg, Color::Reset);
        assert_eq!(auto.text_primary, Color::Reset);
        assert_eq!(auto.user_surface_bg, Color::Rgb(38, 40, 52));
        assert_eq!(auto.tool_pending_bg, Color::Rgb(36, 38, 50));
        assert_eq!(auto.tool_success_bg, Color::Rgb(29, 42, 34));
        assert_eq!(auto.tool_error_bg, Color::Rgb(47, 31, 34));
        assert_eq!(
            auto.permission_mode_color(PermissionMode::Plan),
            Color::Rgb(86, 182, 194)
        );
        assert_eq!(
            auto.permission_mode_color(PermissionMode::Ask),
            Color::Rgb(122, 162, 247)
        );
        assert_eq!(
            auto.permission_mode_color(PermissionMode::AutoEdit),
            Color::Rgb(224, 175, 104)
        );
        assert_eq!(
            auto.permission_mode_color(PermissionMode::FullAccess),
            Color::Rgb(247, 118, 142)
        );

        let dark = TuiPalette::from_theme(TuiThemeMode::Dark, false);
        assert_eq!(dark.canvas_bg, Color::Rgb(15, 17, 23));
        assert_eq!(dark.text_primary, Color::Rgb(230, 234, 242));

        let slate = TuiPalette::from_theme(TuiThemeMode::CodexSlate, false);
        assert_eq!(slate.status_check(), "CodexSlate");

        let light = TuiPalette::from_theme(TuiThemeMode::Light, false);
        assert_eq!(light.canvas_bg, Color::Rgb(250, 250, 252));
        assert_eq!(light.user_surface_bg, Color::Rgb(236, 238, 243));

        let sol = TuiPalette::from_theme(TuiThemeMode::SolarizedDark, false);
        assert_eq!(sol.canvas_bg, Color::Rgb(0, 43, 54));
    }

    #[test]
    fn custom_json_theme_loads_and_overrides_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nordic.json");
        std::fs::write(
            &path,
            r##"{
                "appearance": "dark",
                "user_surface_bg": "#2e3440",
                "mode_plan": "#88c0d0",
                "intent_success": "#a3be8c"
            }"##,
        )
        .unwrap();
        // This test checks parsing/overrides, not terminal accessibility policy; keeping the
        // NO_COLOR decision explicit makes it deterministic in shells that export NO_COLOR.
        let loaded = TuiPalette::load_custom_from_path_with_no_color(&path, false)
            .expect("load custom json theme");
        assert_eq!(loaded.mode, TuiThemeMode::Custom);
        assert_eq!(loaded.user_surface_bg, Color::Rgb(0x2e, 0x34, 0x40));
        assert_eq!(loaded.mode_plan, Color::Rgb(0x88, 0xc0, 0xd0));
        assert_eq!(loaded.intent_success, Color::Rgb(0xa3, 0xbe, 0x8c));
    }

    impl TuiPalette {
        fn status_check(self) -> &'static str {
            self.mode.status_tag()
        }
    }
}

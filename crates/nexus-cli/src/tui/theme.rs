//! UI Quality OS 3-mode terminal appearance (`Auto` / `Dark` / `Light`) + strict `NO_COLOR` support.
//!
//! - `Auto` (default): `Color::Reset` canvas background and primary text foreground so `nexus-cli`
//!   inherits the user's native macOS Terminal / iTerm2 / Ghostty / Warp light or dark profile
//!   without painting opaque navy boxes.
//! - `Dark`: Calm deep-slate surface (`Rgb(15, 17, 23)`) with crisp `Rgb(230, 234, 242)` foreground.
//! - `Light`: Clean paper-white surface (`Rgb(250, 250, 252)`) with crisp `Rgb(24, 27, 34)` foreground.

use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TuiThemeMode {
    #[default]
    Auto,
    Dark,
    Light,
}

impl TuiThemeMode {
    pub fn from_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "system" => Some(Self::Auto),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    pub const fn as_config_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub const fn status_tag(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    pub const fn cycle_next(self) -> Self {
        match self {
            Self::Auto => Self::Dark,
            Self::Dark => Self::Light,
            Self::Light => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TuiPalette {
    pub mode: TuiThemeMode,
    pub no_color: bool,
    pub canvas_bg: Color,
    pub surface_header_bg: Color,
    pub surface_footer_bg: Color,
    pub surface_modal_bg: Color,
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

    pub const fn from_theme(mode: TuiThemeMode, no_color: bool) -> Self {
        if no_color {
            return Self {
                mode,
                no_color: true,
                canvas_bg: Color::Reset,
                surface_header_bg: Color::Reset,
                surface_footer_bg: Color::Reset,
                surface_modal_bg: Color::Reset,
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
                no_color: false,
                canvas_bg: Color::Reset,
                surface_header_bg: Color::Reset,
                surface_footer_bg: Color::Reset,
                surface_modal_bg: Color::Reset,
                brand_fg: Color::Black,
                brand_bg: Color::Cyan,
                focus_border: Color::Cyan,
                unfocused_border: Color::DarkGray,
                text_primary: Color::Reset,
                text_secondary: Color::Reset,
                text_muted: Color::DarkGray,
                intent_info: Color::Cyan,
                intent_accent: Color::Magenta,
                intent_success: Color::Green,
                intent_warning: Color::Yellow,
                intent_danger: Color::Red,
            },
            TuiThemeMode::Dark => Self {
                mode,
                no_color: false,
                canvas_bg: Color::Rgb(15, 17, 23),
                surface_header_bg: Color::Rgb(20, 23, 31),
                surface_footer_bg: Color::Rgb(20, 23, 31),
                surface_modal_bg: Color::Rgb(22, 26, 36),
                brand_fg: Color::Rgb(15, 17, 23),
                brand_bg: Color::Rgb(86, 194, 214),
                focus_border: Color::Rgb(86, 194, 214),
                unfocused_border: Color::Rgb(62, 70, 88),
                text_primary: Color::Rgb(230, 234, 242),
                text_secondary: Color::Rgb(172, 180, 196),
                text_muted: Color::Rgb(110, 120, 140),
                intent_info: Color::Rgb(110, 178, 255),
                intent_accent: Color::Rgb(192, 142, 255),
                intent_success: Color::Rgb(92, 214, 141),
                intent_warning: Color::Rgb(242, 196, 90),
                intent_danger: Color::Rgb(244, 112, 112),
            },
            TuiThemeMode::Light => Self {
                mode,
                no_color: false,
                canvas_bg: Color::Rgb(250, 250, 252),
                surface_header_bg: Color::Rgb(239, 241, 246),
                surface_footer_bg: Color::Rgb(239, 241, 246),
                surface_modal_bg: Color::Rgb(255, 255, 255),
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

        let dark = TuiPalette::from_theme(TuiThemeMode::Dark, false);
        assert_eq!(dark.canvas_bg, Color::Rgb(15, 17, 23));
        assert_eq!(dark.text_primary, Color::Rgb(230, 234, 242));

        let light = TuiPalette::from_theme(TuiThemeMode::Light, false);
        assert_eq!(light.canvas_bg, Color::Rgb(250, 250, 252));
        assert_eq!(light.text_primary, Color::Rgb(24, 27, 34));
    }
}

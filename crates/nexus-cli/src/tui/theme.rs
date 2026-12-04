//! UI Quality OS semantic token palette for `nexus-cli` TUI with strict `no-color.org` support.

use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy)]
pub struct TuiPalette {
    pub no_color: bool,
    pub surface_header_bg: Color,
    pub surface_footer_upper_bg: Color,
    pub surface_footer_lower_bg: Color,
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
    pub fn resolve() -> Self {
        // Per https://no-color.org: non-empty `NO_COLOR` enables monochrome accessible mode.
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        Self::for_mode(no_color)
    }

    pub fn for_mode(no_color: bool) -> Self {
        if no_color {
            Self {
                no_color: true,
                surface_header_bg: Color::Reset,
                surface_footer_upper_bg: Color::Reset,
                surface_footer_lower_bg: Color::Reset,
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
            }
        } else {
            Self {
                no_color: false,
                surface_header_bg: Color::Rgb(20, 24, 33),
                surface_footer_upper_bg: Color::Rgb(24, 29, 40),
                surface_footer_lower_bg: Color::Rgb(17, 20, 28),
                surface_modal_bg: Color::Rgb(22, 20, 30),
                brand_fg: Color::Black,
                brand_bg: Color::Cyan,
                focus_border: Color::Cyan,
                unfocused_border: Color::Rgb(74, 82, 100),
                text_primary: Color::Rgb(234, 238, 246),
                text_secondary: Color::Gray,
                text_muted: Color::DarkGray,
                intent_info: Color::LightBlue,
                intent_accent: Color::Magenta,
                intent_success: Color::LightGreen,
                intent_warning: Color::Yellow,
                intent_danger: Color::LightRed,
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
}

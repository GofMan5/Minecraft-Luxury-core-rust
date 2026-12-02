//! Shared Claude Desktop & Claude Code inspired design tokens.
//! Warm charcoal, parchment ivory, and muted terracotta — zero harsh neon or acid hues.

use ratatui::style::Color;

/// Cohesive color palette tokens shared across Console, TUI, and Windows GPUI-CE GUI.
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub bg_canvas: u32,
    pub bg_sidebar: u32,
    pub bg_surface: u32,
    pub bg_elevated: u32,
    pub bg_hover: u32,
    pub bg_selected: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_on_fill: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub info: u32,
}

impl ThemePalette {
    /// Claude Desktop / Claude Code dark charcoal & terracotta theme.
    pub const fn dark() -> Self {
        Self {
            is_dark: true,
            bg_canvas: 0x191918,
            bg_sidebar: 0x1F1E1C,
            bg_surface: 0x242320,
            bg_elevated: 0x2B2A26,
            bg_hover: 0x33312C,
            bg_selected: 0x3A342E,
            border_subtle: 0x33312D,
            border_strong: 0x47443E,
            text_primary: 0xECEAE4,
            text_secondary: 0xADA89E,
            text_muted: 0x736E65,
            accent: 0xD97757,
            accent_hover: 0xE2886B,
            accent_on_fill: 0xFAF9F5,
            success: 0x6E9F75,
            warning: 0xC9974F,
            danger: 0xC96863,
            info: 0x7B95B0,
        }
    }

    /// Claude Desktop warm parchment / ivory light theme.
    pub const fn light() -> Self {
        Self {
            is_dark: false,
            bg_canvas: 0xFAF9F5,
            bg_sidebar: 0xF2EFE9,
            bg_surface: 0xFFFFFF,
            bg_elevated: 0xF5F2EC,
            bg_hover: 0xEAE5DC,
            bg_selected: 0xEFE4DC,
            border_subtle: 0xE3DDD2,
            border_strong: 0xCDC5B8,
            text_primary: 0x1F1E1B,
            text_secondary: 0x5C574F,
            text_muted: 0x8D877D,
            accent: 0xC96442,
            accent_hover: 0xB85535,
            accent_on_fill: 0xFAF9F5,
            success: 0x3E7B4A,
            warning: 0xA87424,
            danger: 0xB54742,
            info: 0x4B6D91,
        }
    }
}

/// Converts a `0xRRGGBB` hex token into a `ratatui::style::Color::Rgb`.
#[inline]
pub const fn tui_rgb(hex: u32) -> Color {
    Color::Rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

#[cfg(target_os = "windows")]
#[inline]
pub fn gpui_rgb(hex: u32) -> gpui::Rgba {
    gpui::rgb(hex)
}

#[cfg(target_os = "windows")]
#[inline]
pub fn gpui_rgba(hex: u32, alpha: u8) -> gpui::Rgba {
    gpui::rgba((hex << 8) | u32::from(alpha))
}

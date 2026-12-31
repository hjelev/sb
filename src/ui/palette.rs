//! Theme-independent color constants and contrast helpers.
//!
//! Most colors come from the active theme (`ui::theme`); the few constants
//! here are fallbacks used where no `ThemeSpec` is in scope.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use ratatui::style::Color;

/// Theme-independent fallback colors.
#[derive(Debug, Clone, Copy)]
pub struct Palette;

impl Palette {
    /// Normal text
    pub const TEXT_NORMAL: Color = Color::Rgb(210, 210, 210);

    /// Success (alternate shade, used for marks)
    pub const SUCCESS_ALT: Color = Color::Rgb(120, 220, 120);

    /// Warning (alternate - more orange)
    pub const WARNING_ALT: Color = Color::Rgb(230, 190, 90);

    /// Symlink color (cyan)
    pub const SYMLINK: Color = Color::Rgb(100, 220, 220);

    /// Background for marked item
    pub const BG_MARKED: Color = Color::Rgb(0, 100, 150);
}

/// Whether `bg` is a light color that needs dark foreground text for contrast.
///
/// Non-RGB colors (terminal default / ANSI names) can't be measured, so they
/// are treated as dark (themes that use them are dark-background themes).
pub fn is_light_bg(bg: Color) -> bool {
    match bg {
        // Perceived luminance (Rec. 601), range 0..=255.
        Color::Rgb(r, g, b) => 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 > 150.0,
        _ => false,
    }
}

/// RGB values of `color`, if they are the same in about every terminal.
fn rgb(color: Color) -> Option<[u8; 3]> {
    match color {
        Color::Rgb(r, g, b) => Some([r, g, b]),
        Color::Black => Some([0; 3]),
        Color::DarkGray => Some([85; 3]),
        Color::Gray => Some([192; 3]),
        Color::White => Some([255; 3]),
        _ => None,
    }
}

/// WCAG contrast ratio, from 1 (the same) to 21 (black and white).
fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let luminance = |color: [u8; 3]| {
        let [r, g, b] = color.map(|v| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The least contrast at which text is still easy to make out.
const MIN_CONTRAST: f32 = 3.0;

/// `preferred` if it is readable on `bg`, else black or a light gray.
///
/// The default color of the terminal (`Reset`) may be dark or light, so it is
/// never relied on for a known background.
pub fn fg_on(bg: Color, preferred: Color) -> Color {
    let Some(bg) = rgb(bg) else {
        return preferred;
    };
    if rgb(preferred).is_some_and(|fg| contrast(fg, bg) >= MIN_CONTRAST) {
        return preferred;
    }
    let light = rgb(Palette::TEXT_NORMAL).unwrap_or([255; 3]);
    if contrast([0; 3], bg) > contrast(light, bg) {
        Color::Black
    } else {
        Palette::TEXT_NORMAL
    }
}

/// `color` made lighter or darker, only as far as needed to be readable on `bg`.
pub fn ensure_contrast(color: Color, bg: Color) -> Color {
    let (Some(fg), Some(bg)) = (rgb(color), rgb(bg)) else {
        return color;
    };
    let target = if contrast([255; 3], bg) > contrast([0; 3], bg) {
        255.0
    } else {
        0.0
    };
    (0..=10)
        .map(|step| fg.map(|v| (v as f32 + (target - v as f32) * step as f32 / 10.0) as u8))
        .find(|&fg| contrast(fg, bg) >= MIN_CONTRAST)
        .map_or(color, |[r, g, b]| Color::Rgb(r, g, b))
}

/// Whether the terminal's background is light or dark: a setting, as few
/// terminals tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Background {
    #[default]
    Auto,
    Light,
    Dark,
}

impl Background {
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_key(key: &str) -> Self {
        [Self::Light, Self::Dark]
            .into_iter()
            .find(|b| key.eq_ignore_ascii_case(b.key()))
            .unwrap_or_default()
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::Auto,
        }
    }
}

static BACKGROUND: AtomicU8 = AtomicU8::new(Background::Auto as u8);

pub fn set_background(background: Background) {
    BACKGROUND.store(background as u8, Ordering::Relaxed);
}

/// Whether the terminal's background is light, as set or as it says by
/// `COLORFGBG`. Many don't tell and count as dark.
pub fn terminal_is_light() -> bool {
    match BACKGROUND.load(Ordering::Relaxed) {
        b if b == Background::Light as u8 => return true,
        b if b == Background::Dark as u8 => return false,
        _ => {}
    }
    static LIGHT: OnceLock<bool> = OnceLock::new();
    *LIGHT.get_or_init(|| std::env::var("COLORFGBG").is_ok_and(|v| colorfgbg_is_light(&v)))
}

/// `COLORFGBG` is "foreground;background", in rxvt with something between.
fn colorfgbg_is_light(value: &str) -> bool {
    let background = value.rsplit(';').find_map(|part| part.trim().parse().ok());
    // Of the 16 colors, these and dark gray (8) are the dark ones.
    matches!(background, Some(7u8 | 9..=15))
}

/// Whether crossterm leaves out all colors. What only they show, like the round
/// ends of buttons, needs another shape then. (Values of `NO_COLOR` that mean
/// "no" were removed at startup.)
pub fn no_color() -> bool {
    static NO_COLOR: OnceLock<bool> = OnceLock::new();
    *NO_COLOR.get_or_init(|| std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_settings_survive_saving() {
        for background in [Background::Auto, Background::Light, Background::Dark] {
            assert_eq!(Background::from_key(background.key()), background);
        }
        assert_eq!(Background::from_key("?"), Background::Auto);
    }

    #[test]
    fn text_is_readable_on_known_backgrounds() {
        // Bright yellow (cyberpunk-neon selection) and a dark button.
        let yellow = Color::Rgb(0xFC, 0xEE, 0x0A);
        let dark = Color::Rgb(24, 24, 30);
        assert_eq!(fg_on(yellow, Color::White), Color::Black);
        assert_eq!(fg_on(dark, Color::White), Color::White);
        assert_eq!(fg_on(dark, Color::Black), Palette::TEXT_NORMAL);
        // The terminal's own color could be anything.
        assert_eq!(fg_on(dark, Color::Reset), Palette::TEXT_NORMAL);
        assert_eq!(fg_on(yellow, Color::Reset), Color::Black);
        // So could the background.
        assert_eq!(fg_on(Color::Reset, Color::White), Color::White);
    }

    #[test]
    fn colors_change_only_if_hard_to_read() {
        let bg = Color::Rgb(0, 43, 54);
        let readable = Color::Rgb(222, 165, 132);
        assert_eq!(ensure_contrast(readable, bg), readable);
        for (color, bg) in [
            (Color::Rgb(179, 11, 0), bg),
            (Color::Rgb(240, 240, 100), Color::White),
        ] {
            let fixed = rgb(ensure_contrast(color, bg)).unwrap();
            assert!(contrast(fixed, rgb(bg).unwrap()) >= MIN_CONTRAST);
        }
        assert_eq!(ensure_contrast(readable, Color::Reset), readable);
    }

    #[test]
    fn colorfgbg_tells_light_from_dark() {
        for light in ["0;15", "0;default;15", "0;7"] {
            assert!(colorfgbg_is_light(light), "{light}");
        }
        for dark in ["15;0", "15;default;0", "7;8", "", "default"] {
            assert!(!colorfgbg_is_light(dark), "{dark}");
        }
    }
}

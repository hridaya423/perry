//! Colors, motion and drawing primitives for the native overlay:
//! `PerryOverlayTheme` (`Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:3-54`)
//! plus the dark column of the `PerryTheme` colors the notch mark and shape use
//! (`App/PerryTheme.swift:7-25`; the notch is always dark, `App/PerryPanel.swift:25`).

pub mod motion;
pub mod paint;
pub mod raster;
pub mod rect;

use perry_platform::overlay::Rgba;

pub const fn rgb(hex: u32) -> Rgba {
    Rgba {
        red: ((hex >> 16) & 0xFF) as f32 / 255.0,
        green: ((hex >> 8) & 0xFF) as f32 / 255.0,
        blue: (hex & 0xFF) as f32 / 255.0,
        alpha: 1.0,
    }
}

pub const fn srgb(red: f32, green: f32, blue: f32) -> Rgba {
    Rgba { red, green, blue, alpha: 1.0 }
}

pub const fn white(level: f32, alpha: f32) -> Rgba {
    Rgba { red: level, green: level, blue: level, alpha }
}

pub fn with_opacity(color: Rgba, opacity: f64) -> Rgba {
    Rgba { alpha: color.alpha * opacity as f32, ..color }
}

/// `PerryOverlayTheme.Colors` (`PerryTypes.swift:4-19`).
pub mod colors {
    use super::*;

    pub const ACCENT_RGB: u32 = 0xFF812C;
    pub const ACCENT: Rgba = rgb(ACCENT_RGB);
    pub const INK: Rgba = BLACK;
    pub const SELECTION: Rgba = ACCENT;
    pub const AMBER: Rgba = CAUTION;
    pub const LABEL_FOREGROUND: Rgba = CAPTION_TEXT;
    pub const LABEL_BACKGROUND: Rgba = CAPTION_SURFACE;
    pub const CAPTION_SURFACE: Rgba = BLACK;
    pub const CAPTION_TEXT: Rgba = rgb(0xFFF9EF);
    pub const CAPTION_EDGE: Rgba = white(1.0, 0.18);
    pub const SUCCESS: Rgba = rgb(0x30D158);
    pub const SHADOW: Rgba = white(0.0, 0.22);
    pub const BLACK: Rgba = white(0.0, 1.0);
    pub const WHITE: Rgba = white(1.0, 1.0);

    /// `PerryCharacterView.carbon` and the legacy warning tint.
    pub const CARBON: Rgba = srgb(0.02, 0.018, 0.016);
    pub const CHARACTER_AMBER: Rgba = CAUTION;

    /// `PerryTheme.Colors`, dark column (`App/PerryTheme.swift:7-25`).
    pub const CROWN: Rgba = BLACK;
    pub const CANVAS: Rgba = rgb(0x000000);
    pub const EYE: Rgba = rgb(0xFFF7E8);
    pub const THEME_ACCENT: Rgba = ACCENT;
    pub const CAUTION: Rgba = rgb(0xFFD60A);

    /// `PerryTheme.Colors.veil` (`App/PerryTheme.swift:19`).
    pub fn veil(opacity: f64) -> Rgba {
        with_opacity(WHITE, opacity)
    }
}

/// `Color(optionalHex:)` (`PerryTypes.swift:29-53`): `#RGB`, `RGB`, `#RRGGBB`
/// or `RRGGBB`, surrounding whitespace ignored.
pub fn color_from_hex(hex: Option<&str>) -> Option<Rgba> {
    let sanitized: String = hex?.trim().chars().filter(|c| *c != '#').collect();
    let count = sanitized.chars().count();
    if !(count == 6 || count == 3) || !sanitized.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let normalized = if count == 3 { sanitized.chars().flat_map(|c| [c, c]).collect() } else { sanitized };
    u32::from_str_radix(&normalized, 16).ok().map(rgb)
}

/// `perryAccentColor` (`CaptionLayer.swift:11-18`).
pub fn accent_color(hex: Option<&str>) -> Rgba {
    match hex.map(str::trim) {
        Some(trimmed) if !trimmed.trim_start_matches('#').eq_ignore_ascii_case("9CCBB6") => {
            color_from_hex(Some(trimmed)).unwrap_or(colors::ACCENT)
        }
        _ => colors::ACCENT,
    }
}

/// `PerryBundleConfig` (`PerryTypes.swift:216-219`).
pub const CAPTION_OPACITY_DEFAULTS_KEY: &str = "perry.captionOpacity.default";
pub const DEFAULT_CAPTION_OPACITY: f64 = 0.9;

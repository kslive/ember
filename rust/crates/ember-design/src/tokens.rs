//! Tokens: `Tokens/EmberColor.swift`, `Tokens/EmberTokens.swift`, `Tokens/EmberFonts.swift`.

use ember_core::AccentPreset;
use ember_ui::prelude::*;

/// `ns("RRGGBB")` — opaque sRGB from a 6-digit hex literal, usable in `const` items.
const fn rgb(hex: u32) -> Color {
    Color::rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// `dynamicColor(dark:light:)` — resolved per effective appearance.
const fn dynamic(dark: Color, light: Color) -> Color {
    Color::dynamic(light, dark)
}

/// Ember semantic color tokens (`EmberColor`), exact dark/light sRGB pairs.
/// Accent tokens are functions: they read [`AccentPreset::current`] on every render, like Swift.
pub struct EmberColor;

impl EmberColor {
    pub const BG: Color = dynamic(rgb(0x0E0E10), rgb(0xFAF9F7));
    pub const SURFACE: Color = dynamic(rgb(0x161618), rgb(0xF0EDE8));
    pub const SURFACE2: Color = dynamic(rgb(0x1C1C1F), rgb(0xFFFFFF));
    pub const TEXT: Color = dynamic(rgb(0xF5F5F4), rgb(0x1C1B1A));
    pub const TEXT2: Color = dynamic(rgb(0xA1A1A0), rgb(0x605D58));
    pub const TEXT3: Color = dynamic(rgb(0x6B6B6A), rgb(0x908D88));
    pub const BORDER: Color = dynamic(Color::white(1.0, 0.07), Color::white(0.0, 0.07));
    pub const BORDER_STRONG: Color = dynamic(Color::white(1.0, 0.13), Color::white(0.0, 0.14));
    pub const REC: Color = dynamic(rgb(0xEF4444), rgb(0xDC2626));
    pub const GOOD: Color = dynamic(rgb(0x34D399), rgb(0x0F9D6B));
    pub const WARN: Color = dynamic(rgb(0xFBBF24), rgb(0xB45309));

    /// `EmberColor.accent` — preset base, same in both appearances.
    pub fn accent() -> Color {
        Self::accent_of(AccentPreset::current())
    }

    /// `EmberColor.accentText` — preset text shade (dark / light).
    pub fn accent_text() -> Color {
        Self::accent_text_of(AccentPreset::current())
    }

    /// `EmberColor.accentWeak` — base at α 0.13 (dark) / 0.10 (light).
    pub fn accent_weak() -> Color {
        Self::accent_weak_of(AccentPreset::current())
    }

    pub fn accent_of(p: AccentPreset) -> Color {
        Color::hex(p.base)
    }

    pub fn accent_text_of(p: AccentPreset) -> Color {
        dynamic(Color::hex(p.text_dark), Color::hex(p.text_light))
    }

    pub fn accent_weak_of(p: AccentPreset) -> Color {
        dynamic(Color::hex(p.base).opacity(0.13), Color::hex(p.base).opacity(0.10))
    }
}

/// `EmberRadius`.
pub struct EmberRadius;

impl EmberRadius {
    pub const SM: f64 = 8.0;
    pub const MD: f64 = 11.0;
    pub const LG: f64 = 14.0;
    pub const PILL: f64 = 999.0;
}

/// `EmberType` — fixed-size Geist / Geist Mono faces (exact PostScript names, no Dynamic Type).
pub struct EmberType;

/// `mono(_:weight:)` weight; only `.medium` selects GeistMono-Medium.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MonoWeight {
    #[default]
    Regular,
    Medium,
}

impl EmberType {
    /// `display(size = 36)` — Geist-Light.
    pub fn display(size: f64) -> Font {
        Font::custom("Geist-Light", size)
    }
    pub fn display_default() -> Font {
        Self::display(36.0)
    }
    pub fn regular(size: f64) -> Font {
        Font::custom("Geist-Regular", size)
    }
    pub fn medium(size: f64) -> Font {
        Font::custom("Geist-Medium", size)
    }
    pub fn semibold(size: f64) -> Font {
        Font::custom("Geist-SemiBold", size)
    }
    pub fn bold(size: f64) -> Font {
        Font::custom("Geist-Bold", size)
    }
    /// `mono(size)` — GeistMono-Regular.
    pub fn mono(size: f64) -> Font {
        Self::mono_weight(size, MonoWeight::Regular)
    }
    pub fn mono_weight(size: f64, weight: MonoWeight) -> Font {
        match weight {
            MonoWeight::Medium => Font::custom("GeistMono-Medium", size),
            MonoWeight::Regular => Font::custom("GeistMono-Regular", size),
        }
    }
}

/// `EmberFonts.register()` — registers the 7 bundled faces process-wide (idempotent; errors ignored
/// like Swift, but returned for diagnostics).
pub struct EmberFonts;

impl EmberFonts {
    pub fn register() -> Result<(), String> {
        static REGISTERED: std::sync::LazyLock<Result<(), String>> =
            std::sync::LazyLock::new(ember_ui::font::register_ember_fonts);
        REGISTERED.clone()
    }
}

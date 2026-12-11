//! Mirrors of the engine reference cases in `rust/tools/swiftui-ref/Sources/Cases{Layout,Text,Shapes,Effects}.swift`
//! (same names, sizes, schemes; one Rust file per Swift file). Shared tokens/copy mirror
//! `Sources/Tokens.swift` and the `Copy` enum in `Sources/Cases.swift`.

pub mod effects;
pub mod layout;
pub mod shapes;
pub mod text;

use ember_ui::prelude::*;

use super::Case;

pub fn cases() -> Vec<Case> {
    let mut v = layout::cases();
    v.extend(text::cases());
    v.extend(shapes::cases());
    v.extend(effects::cases());
    v
}

/// `rgb(hex, opacity)` from Tokens.swift.
pub fn rgb(hex: u32, opacity: f64) -> Color {
    Color::srgb(((hex >> 16) & 0xFF) as f64 / 255.0, ((hex >> 8) & 0xFF) as f64 / 255.0, (hex & 0xFF) as f64 / 255.0, opacity)
}

/// Ember tokens, dark appearance (Tokens.swift `Dk`).
#[allow(dead_code)]
pub mod dk {
    use super::rgb;
    use ember_ui::prelude::Color;
    pub fn bg() -> Color { rgb(0x0E0E10, 1.0) }
    pub fn surface() -> Color { rgb(0x161618, 1.0) }
    pub fn surface2() -> Color { rgb(0x1C1C1F, 1.0) }
    pub fn text() -> Color { rgb(0xF5F5F4, 1.0) }
    pub fn text2() -> Color { rgb(0xA1A1A0, 1.0) }
    pub fn text3() -> Color { rgb(0x6B6B6A, 1.0) }
    pub fn accent() -> Color { rgb(0xF97316, 1.0) }
    pub fn accent_text() -> Color { rgb(0xFB923C, 1.0) }
    pub fn accent_weak() -> Color { rgb(0xF97316, 0.13) }
    pub fn border() -> Color { Color::white(1.0, 0.07) }
    pub fn border_strong() -> Color { Color::white(1.0, 0.13) }
    pub fn good() -> Color { rgb(0x34D399, 1.0) }
    pub fn rec() -> Color { rgb(0xEF4444, 1.0) }
}

/// Ember tokens, light appearance (Tokens.swift `Lt`).
#[allow(dead_code)]
pub mod lt {
    use super::rgb;
    use ember_ui::prelude::Color;
    pub fn bg() -> Color { rgb(0xFAF9F7, 1.0) }
    pub fn surface() -> Color { rgb(0xF0EDE8, 1.0) }
    pub fn surface2() -> Color { rgb(0xFFFFFF, 1.0) }
    pub fn text() -> Color { rgb(0x1C1B1A, 1.0) }
    pub fn text2() -> Color { rgb(0x605D58, 1.0) }
    pub fn text3() -> Color { rgb(0x908D88, 1.0) }
    pub fn accent() -> Color { rgb(0xF97316, 1.0) }
    pub fn accent_text() -> Color { rgb(0xC2410C, 1.0) }
    pub fn accent_weak() -> Color { rgb(0xF97316, 0.10) }
    pub fn border() -> Color { Color::white(0.0, 0.07) }
    pub fn border_strong() -> Color { Color::white(0.0, 0.14) }
    pub fn good() -> Color { rgb(0x0F9D6B, 1.0) }
    pub fn rec() -> Color { rgb(0xDC2626, 1.0) }
}

/// Shared copy (`Copy` enum in Cases.swift).
#[allow(dead_code)]
pub mod copy {
    pub const THREE_SENTENCES: &str = "Ember records meetings locally. It transcribes speech on device. Summaries stay private on your Mac.";
    pub const RU: &str = "Съешь же ещё этих мягких французских булок, да выпей чаю. Ember записывает встречи локально, расшифровывает речь прямо на устройстве и готовит краткое содержание без облака.";
    pub const EN: &str = "The quick brown fox jumps over the lazy dog. Ember records meetings locally, transcribes speech on device and writes a private summary without sending audio to the cloud.";
    pub const LONG_A: &str = "Alpha bravo charlie delta echo";
    pub const LONG_B: &str = "Foxtrot golf hotel india juliet";
    pub const SENTENCE: &str = "The quick brown fox jumps over the lazy dog";
}

//! SwiftUI defaults and text-metric rules, calibrated against real SwiftUI on this Mac with
//! `rust/tools/swiftui-ref probe` (numbers in `tests/fixtures/probe.json`, see PORTING_NOTES.md).

use objc2_core_foundation::CFString;
use objc2_core_graphics::CGContext;

use crate::font::{Font, FontFamily, FontMetrics};
use crate::geometry::{Axis, Size};

/// Kind of a view for SwiftUI's per-pair default spacing (`ViewSpacing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacingKind {
    Text,
    Other,
}

/// Default horizontal distance between two non-spacer stack children (probe: 8 for every pair).
pub fn default_spacing(_a: SpacingKind, _b: SpacingKind, _axis: Axis) -> f64 {
    8.0
}

/// Vertical default spacing between an edge of kind `from` (0 text of size `fs`, 1 SF symbol image,
/// 2 other) and the next view's top edge of kind `to`. Probe (Geist): Text→Text 0, Text(s)→Other
/// 0.69·s + 0.7, Other→Text(s) 0.395·s + 0.7, Image→Other 3, Other→Image 2, Other→Other 8,
/// anything ↔ Image/Text between text and images 0.
pub fn vertical_pair_spacing(from: u8, fs: f64, to: u8, ts: f64) -> f64 {
    match (from, to) {
        (0, 0) | (0, 1) | (1, 0) | (1, 1) => 0.0,
        (0, 2) => 0.69 * fs + 0.7,
        (2, 0) => 0.395 * ts + 0.7,
        (1, 2) => 3.0,
        (2, 1) => 2.0,
        _ => 8.0,
    }
}

/// `Spacer()` minimum length when `minLength` is nil (probe: 8 along the axis, 0 across).
pub const SPACER_DEFAULT_MIN: f64 = 8.0;

/// `.padding()` with no length (probe: 16 on every edge on macOS).
pub const DEFAULT_PADDING: f64 = 16.0;

/// `Divider()` thickness (probe: 1 pt; 10 pt long when unspecified).
pub const DIVIDER_THICKNESS: f64 = 1.0;

/// Display scale used for pixel rounding (Retina).
pub const DEFAULT_SCALE: f64 = 2.0;

/// SwiftUI rounds the line box of each line to whole points: ascent and descent are rounded
/// separately (probe: Geist 13.5 → 14 + 4 = 18, Geist 9.5 → 10 + 3 = 13).
pub fn line_metrics(a: f64, d: f64, l: f64, _base: &FontMetrics) -> (f64, f64, f64) {
    (a.round(), d.round(), l.round())
}

pub fn line_height(ascent: f64, descent: f64, leading: f64) -> f64 {
    ascent.round() + descent.round() + leading.round()
}

pub fn baseline_in_line(ascent: f64, _descent: f64, _leading: f64) -> f64 {
    ascent.round()
}

/// Size a Text reports for its tight line box (width is rounded up to the pixel grid by layout).
pub fn text_size(width: f64, height: f64) -> Size {
    Size::new(width, height)
}

/// Number of lines that fit in `height` (SwiftUI truncates text to the height proposal).
pub fn lines_fitting_height(height: f64, line_height: f64, line_spacing: f64) -> usize {
    (((height + line_spacing) / (line_height + line_spacing)) + 1e-6).floor().max(0.0) as usize
}

pub fn align_line_x(x: f64) -> f64 {
    x
}

/// SwiftUI `.tracking()` → Core Text tracking attribute.
pub fn tracking_key(tracking: &'static CFString, _kern: &'static CFString) -> &'static CFString {
    tracking
}

/// Markdown inline code font = SwiftUI `.monospaced()` of the current font (probe): system fonts
/// become SF Mono with the same weight; custom families without a monospaced face (Geist) fall
/// back to the user fixed-pitch font (Menlo) at the same size — Menlo-Bold when the face is
/// heavier than regular (Geist-Medium/SemiBold/Bold, `**`code`**`), Menlo-Regular otherwise.
pub fn code_font(f: &Font) -> Font {
    match f.family {
        FontFamily::System => Font { family: FontFamily::SystemMono, ..f.clone() },
        FontFamily::SystemMono => f.clone(),
        FontFamily::Custom(_) => {
            let mono = Font::user_fixed_pitch(f.size);
            if f.weight_trait() > 0.0 {
                mono.bold()
            } else {
                mono
            }
        }
    }
}

/// Whether markdown links are underlined (SwiftUI: no, tint colour only).
pub const LINK_UNDERLINE: bool = false;

/// SwiftUI does not synthesise italics for families without an italic face (probe: Geist stays
/// upright), so the skew is 0.
pub const SYNTHETIC_ITALIC_SKEW: f64 = 0.0;

/// SwiftUI `.shadow(radius: r)` ≈ `CALayer.shadowRadius = r` (research §6.2).
pub const SHADOW_RADIUS_FACTOR: f64 = 1.0;

/// Sign applied to SwiftUI's shadow `y` for `CALayer.shadowOffset` in our flipped layer trees.
pub const SHADOW_Y_SIGN: f64 = 1.0;

/// SwiftUI `.blur(radius:)` → `CIGaussianBlur.inputRadius`.
pub const BLUR_RADIUS_FACTOR: f64 = 1.0;

/// Text rasterisation settings matching SwiftUI's renderer.
pub fn configure_text_context(ctx: &CGContext) {
    CGContext::set_should_antialias(Some(ctx), true);
    CGContext::set_allows_font_smoothing(Some(ctx), true);
    CGContext::set_should_smooth_fonts(Some(ctx), true);
}

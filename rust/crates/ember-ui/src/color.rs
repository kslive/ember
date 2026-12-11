//! Colors (sRGB, appearance-dependent), gradients and paints (`ShapeStyle`).

use std::hash::{Hash, Hasher};

use objc2::rc::Retained;
use objc2_app_kit::NSColor;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGColor;

use crate::geometry::{Angle, UnitPoint};

/// SwiftUI `ColorScheme`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ColorScheme {
    Light,
    #[default]
    Dark,
}

/// An sRGB color that may differ per appearance (`NSColor(name:dynamicProvider:)` in Ember's tokens).
/// Components are non-premultiplied `[r, g, b, a]` in 0…1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub light: [f64; 4],
    pub dark: [f64; 4],
}

impl Hash for Color {
    fn hash<H: Hasher>(&self, h: &mut H) {
        for v in self.light.iter().chain(self.dark.iter()) {
            v.to_bits().hash(h);
        }
    }
}

impl Color {
    pub const CLEAR: Color = Color { light: [0.0, 0.0, 0.0, 0.0], dark: [0.0, 0.0, 0.0, 0.0] };
    pub const WHITE: Color = Color { light: [1.0, 1.0, 1.0, 1.0], dark: [1.0, 1.0, 1.0, 1.0] };
    pub const BLACK: Color = Color { light: [0.0, 0.0, 0.0, 1.0], dark: [0.0, 0.0, 0.0, 1.0] };
    /// `Color.primary` = `NSColor.labelColor`: black 85 % in light, white 85 % in dark.
    pub const PRIMARY: Color = Color { light: [0.0, 0.0, 0.0, 0.85], dark: [1.0, 1.0, 1.0, 0.85] };
    /// `Color.secondary` = `NSColor.secondaryLabelColor`.
    pub const SECONDARY: Color = Color { light: [0.0, 0.0, 0.0, 0.5], dark: [1.0, 1.0, 1.0, 0.55] };

    pub const fn srgb(r: f64, g: f64, b: f64, a: f64) -> Color {
        Color { light: [r, g, b, a], dark: [r, g, b, a] }
    }

    pub const fn rgb8(r: u8, g: u8, b: u8) -> Color {
        Color::srgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, 1.0)
    }

    /// `Color(white:opacity:)` (sRGB grey).
    pub const fn white(w: f64, a: f64) -> Color {
        Color::srgb(w, w, w, a)
    }

    /// Ember's hex parser (`EmberColor.swift:7-26`): `#RRGGBB` or `#RRGGBBAA`, `#` optional.
    /// Invalid input yields opaque black, like `Scanner` failing to 0.
    pub fn hex(s: &str) -> Color {
        let t = s.trim().trim_start_matches('#');
        let v = u64::from_str_radix(t, 16).unwrap_or(0);
        let (r, g, b, a) = if t.len() == 8 {
            ((v >> 24) & 0xFF, (v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF)
        } else {
            ((v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF, 0xFF)
        };
        Color::srgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, a as f64 / 255.0)
    }

    pub const fn dynamic(light: Color, dark: Color) -> Color {
        Color { light: light.light, dark: dark.dark }
    }

    pub fn opacity(self, o: f64) -> Color {
        let mut c = self;
        c.light[3] *= o;
        c.dark[3] *= o;
        c
    }

    pub fn resolve(&self, scheme: ColorScheme) -> [f64; 4] {
        match scheme {
            ColorScheme::Light => self.light,
            ColorScheme::Dark => self.dark,
        }
    }

    pub fn is_clear(&self) -> bool {
        self.light[3] == 0.0 && self.dark[3] == 0.0
    }

    pub fn cg(&self, scheme: ColorScheme) -> CFRetained<CGColor> {
        let [r, g, b, a] = self.resolve(scheme);
        CGColor::new_srgb(r, g, b, a)
    }

    pub fn ns(&self, scheme: ColorScheme) -> Retained<NSColor> {
        let [r, g, b, a] = self.resolve(scheme);
        NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
    }

    /// Linear interpolation in sRGB (used by the window-frame animator and tests).
    pub fn mix(&self, o: &Color, t: f64) -> Color {
        let l = |a: [f64; 4], b: [f64; 4]| [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t);
        Color { light: l(self.light, o.light), dark: l(self.dark, o.dark) }
    }
}

#[derive(Clone, Debug, PartialEq, Hash)]
pub struct GradientStop {
    pub color: Color,
    pub location: f64Bits,
}

/// f64 wrapper that hashes by bits (gradient locations).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[allow(non_camel_case_types)]
pub struct f64Bits(pub f64);

impl Hash for f64Bits {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.to_bits().hash(h)
    }
}

/// SwiftUI `Gradient`.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Gradient {
    pub stops: Vec<GradientStop>,
}

impl Gradient {
    /// `Gradient(colors:)`: evenly spaced stops.
    pub fn colors(colors: Vec<Color>) -> Gradient {
        let n = colors.len();
        let stops = colors
            .into_iter()
            .enumerate()
            .map(|(i, c)| GradientStop { color: c, location: f64Bits(if n > 1 { i as f64 / (n - 1) as f64 } else { 0.0 }) })
            .collect();
        Gradient { stops }
    }
    /// `Gradient(stops:)`.
    pub fn stops(stops: Vec<(Color, f64)>) -> Gradient {
        Gradient { stops: stops.into_iter().map(|(c, l)| GradientStop { color: c, location: f64Bits(l) }).collect() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinearGradient {
    pub gradient: Gradient,
    pub start: UnitPoint,
    pub end: UnitPoint,
}

impl LinearGradient {
    pub fn new(gradient: Gradient, start: UnitPoint, end: UnitPoint) -> Self {
        LinearGradient { gradient, start, end }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RadialGradient {
    pub gradient: Gradient,
    pub center: UnitPoint,
    pub start_radius: f64,
    pub end_radius: f64,
}

impl RadialGradient {
    pub fn new(gradient: Gradient, center: UnitPoint, start_radius: f64, end_radius: f64) -> Self {
        RadialGradient { gradient, center, start_radius, end_radius }
    }
}

/// SwiftUI `AngularGradient(gradient:center:angle:)` — sweep starts at `angle` (0 = trailing/3 o'clock)
/// and runs clockwise in screen space.
#[derive(Clone, Debug, PartialEq)]
pub struct AngularGradient {
    pub gradient: Gradient,
    pub center: UnitPoint,
    pub start_angle: Angle,
    pub end_angle: Angle,
}

impl AngularGradient {
    pub fn new(gradient: Gradient, center: UnitPoint, angle: Angle) -> Self {
        AngularGradient {
            gradient,
            center,
            start_angle: angle,
            end_angle: Angle::radians(angle.radians + std::f64::consts::TAU),
        }
    }
    pub fn with_range(gradient: Gradient, center: UnitPoint, start: Angle, end: Angle) -> Self {
        AngularGradient { gradient, center, start_angle: start, end_angle: end }
    }
}

/// SwiftUI `ShapeStyle` subset used by Ember.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Color(Color),
    Linear(LinearGradient),
    Radial(RadialGradient),
    Angular(AngularGradient),
    /// The environment's foreground style (`.foregroundStyle` default for shapes / `Color.primary`).
    Foreground,
}

impl Paint {
    pub fn opacity(self, o: f64) -> Paint {
        match self {
            Paint::Color(c) => Paint::Color(c.opacity(o)),
            Paint::Linear(mut g) => {
                g.gradient.stops.iter_mut().for_each(|s| s.color = s.color.opacity(o));
                Paint::Linear(g)
            }
            Paint::Radial(mut g) => {
                g.gradient.stops.iter_mut().for_each(|s| s.color = s.color.opacity(o));
                Paint::Radial(g)
            }
            Paint::Angular(mut g) => {
                g.gradient.stops.iter_mut().for_each(|s| s.color = s.color.opacity(o));
                Paint::Angular(g)
            }
            Paint::Foreground => Paint::Foreground,
        }
    }

    /// Replaces `Foreground` with the concrete environment paint.
    pub(crate) fn resolved(&self, fg: &Paint) -> Paint {
        match self {
            Paint::Foreground => match fg {
                Paint::Foreground => Paint::Color(Color::PRIMARY),
                other => other.clone(),
            },
            o => o.clone(),
        }
    }

    pub fn as_color(&self) -> Option<Color> {
        match self {
            Paint::Color(c) => Some(*c),
            _ => None,
        }
    }
}

impl From<Color> for Paint {
    fn from(c: Color) -> Paint {
        Paint::Color(c)
    }
}
impl From<LinearGradient> for Paint {
    fn from(g: LinearGradient) -> Paint {
        Paint::Linear(g)
    }
}
impl From<RadialGradient> for Paint {
    fn from(g: RadialGradient) -> Paint {
        Paint::Radial(g)
    }
}
impl From<AngularGradient> for Paint {
    fn from(g: AngularGradient) -> Paint {
        Paint::Angular(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parses_like_ember() {
        assert_eq!(Color::hex("#F97316").light, [249.0 / 255.0, 115.0 / 255.0, 22.0 / 255.0, 1.0]);
        assert_eq!(Color::hex("FFFFFF80").light[3], 128.0 / 255.0);
        assert_eq!(Color::hex("zz").light, [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn gradient_colors_even() {
        let g = Gradient::colors(vec![Color::WHITE, Color::BLACK, Color::CLEAR]);
        let locs: Vec<f64> = g.stops.iter().map(|s| s.location.0).collect();
        assert_eq!(locs, vec![0.0, 0.5, 1.0]);
    }
}

//! SwiftUI `EnvironmentValues` subset: inherited text style, foreground, colour scheme, enabled.

use crate::color::{Color, ColorScheme, Paint};
use crate::font::Font;
use crate::text::{TextAlignment, TextCase, TruncationMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ControlSize {
    Mini,
    Small,
    #[default]
    Regular,
    Large,
}

/// Values inherited down the view tree.
#[derive(Clone, Debug)]
pub struct Env {
    pub font: Option<Font>,
    pub foreground: Paint,
    pub tracking: Option<f64>,
    pub kerning: Option<f64>,
    pub line_spacing: f64,
    pub line_limit: Option<usize>,
    pub multiline_alignment: TextAlignment,
    pub truncation: TruncationMode,
    pub text_case: Option<TextCase>,
    pub bold: bool,
    pub italic: bool,
    pub color_scheme: ColorScheme,
    pub enabled: bool,
    pub text_selection: bool,
    pub content_transition_opacity: bool,
    pub control_size: ControlSize,
    pub link_color: Color,
    pub display_scale: f64,
}

impl Env {
    pub fn new(scheme: ColorScheme) -> Env {
        Env {
            font: None,
            foreground: Paint::Foreground,
            tracking: None,
            kerning: None,
            line_spacing: 0.0,
            line_limit: None,
            multiline_alignment: TextAlignment::Leading,
            truncation: TruncationMode::Tail,
            text_case: None,
            bold: false,
            italic: false,
            color_scheme: scheme,
            enabled: true,
            text_selection: false,
            content_transition_opacity: false,
            control_size: ControlSize::Regular,
            link_color: crate::native::system_accent_color(),
            display_scale: crate::metrics::DEFAULT_SCALE,
        }
    }
    pub fn color_scheme(&self) -> ColorScheme {
        self.color_scheme
    }
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
    pub fn font(&self) -> Option<&Font> {
        self.font.as_ref()
    }
    /// Foreground resolved to a concrete paint (`Color.primary` when unset).
    pub fn foreground_paint(&self) -> Paint {
        Paint::Foreground.resolved(&self.foreground)
    }
}

//! `Animations/EmberAnimations.swift`, `Animations/Interactions.swift` and `emberAccentGlow`
//! (`Tokens/EmberTokens.swift`).

use ember_ui::prelude::*;

use crate::tokens::EmberColor;

/// `EmberPressStyle` press spring.
pub const PRESS_SPRING: (f64, f64) = (0.25, 0.72);
/// Press scale while pressed.
pub const PRESS_SCALE: f64 = 0.975;
/// Hover overlay / highlight animation (`easeOut(0.12)`).
pub const HOVER_DURATION: f64 = 0.12;

/// Hover/press override for previews and visual-diff cases. `None` = live state (normal use).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Interaction {
    pub hover: Option<bool>,
    pub pressed: Option<bool>,
}

impl Interaction {
    pub const LIVE: Interaction = Interaction { hover: None, pressed: None };
    pub const HOVER: Interaction = Interaction { hover: Some(true), pressed: None };
    pub const PRESSED: Interaction = Interaction { hover: Some(true), pressed: Some(true) };
}

/// `EmberPressStyle.makeBody` — label with rectangular content shape, scale 0.975 while pressed.
pub fn press_body(label: View, pressed: bool) -> View {
    label
        .content_shape(Rectangle::new())
        .scale_effect(if pressed { PRESS_SCALE } else { 1.0 })
        .animation(Animation::spring(PRESS_SPRING.0, PRESS_SPRING.1), pressed)
}

/// `.buttonStyle(EmberPressStyle())`; `forced` pins `isPressed` (previews).
pub fn press_style(forced: Option<bool>) -> ButtonStyle {
    ButtonStyle::custom(move |label, pressed| press_body(label, forced.unwrap_or(pressed)))
}

/// Linear gradient band used by `shimmerSweep`.
fn shimmer_band() -> LinearGradient {
    LinearGradient::new(
        Gradient::stops(vec![
            (Color::CLEAR, 0.0),
            (EmberColor::TEXT.opacity(0.05), 0.4),
            (EmberColor::TEXT.opacity(0.09), 0.5),
            (EmberColor::TEXT.opacity(0.05), 0.6),
            (Color::CLEAR, 1.0),
        ]),
        UnitPoint::LEADING,
        UnitPoint::TRAILING,
    )
}

/// Builds the shimmer overlay at a fixed `phase` (0…1).
pub fn shimmer_overlay(content: View, phase: f64) -> View {
    let band = GeometryReader::new(move |geo: &GeometryProxy| {
        let w = geo.size().width;
        shimmer_band().into_view_paint().width(w * 0.55).offset(-w * 0.55 + phase * w * 1.55, 0.0)
    });
    content.clone().overlay(band.mask(content).allows_hit_testing(false))
}

trait PaintView {
    fn into_view_paint(self) -> View;
}

impl PaintView for LinearGradient {
    /// A gradient used as a view fills its proposal (`LinearGradient` is a `View` in SwiftUI).
    fn into_view_paint(self) -> View {
        Rectangle::new().fill(self)
    }
}

/// Design-system modifiers, available on every view.
pub trait DesignExt: IntoView + Sized {
    /// `emberAccentGlow(opacity, radius, y)` — accent shadow under accent controls.
    fn ember_accent_glow(self, opacity: f64, radius: f64, y: f64) -> View {
        self.shadow(EmberColor::accent().opacity(opacity), radius, 0.0, y)
    }

    /// `emberAccentGlow()` with defaults (.3, 22, 8).
    fn ember_accent_glow_default(self) -> View {
        self.ember_accent_glow(0.3, 22.0, 8.0)
    }

    /// `recPulse()` — opacity 1 ↔ 0.35, easeInOut 0.7 autoreversing, starts on appear.
    fn rec_pulse(self) -> View {
        let content = self.into_view();
        stateful(move |scope| {
            let on = scope.state(|| false);
            let o = on.clone();
            content
                .clone()
                .opacity(if on.get() { 0.35 } else { 1.0 })
                .animation(Animation::ease_in_out(0.7).repeat_forever(true), on.get())
                .on_appear(move || o.set(true))
        })
    }

    /// `caretBlink()` — opacity 0 ↔ 1, easeInOut 0.5 autoreversing.
    fn caret_blink(self) -> View {
        let content = self.into_view();
        stateful(move |scope| {
            let on = scope.state(|| false);
            let o = on.clone();
            content
                .clone()
                .opacity(if on.get() { 1.0 } else { 0.0 })
                .animation(Animation::ease_in_out(0.5).repeat_forever(true), on.get())
                .on_appear(move || o.set(true))
        })
    }

    /// `softPulse()` — scale 0.94 ↔ 1.14, opacity 0.55 ↔ 1, easeInOut 1.5 autoreversing.
    fn soft_pulse(self) -> View {
        let content = self.into_view();
        stateful(move |scope| {
            let on = scope.state(|| false);
            let o = on.clone();
            let v = on.get();
            content
                .clone()
                .scale_effect(if v { 1.14 } else { 0.94 })
                .opacity(if v { 1.0 } else { 0.55 })
                .animation(Animation::ease_in_out(1.5).repeat_forever(true), v)
                .on_appear(move || o.set(true))
        })
    }

    /// `haloPulse(color:maxScale:)` — breathing circle behind the content (scale 1 → max, opacity
    /// 0.35 → 0), easeInOut 1.8 autoreversing.
    fn halo_pulse(self, color: Color, max_scale: f64) -> View {
        let content = self.into_view();
        content.background(stateful(move |scope| {
            let on = scope.state(|| false);
            let o = on.clone();
            let v = on.get();
            Circle::new()
                .fill(color)
                .scale_effect(if v { max_scale } else { 1.0 })
                .opacity(if v { 0.0 } else { 0.35 })
                .animation(Animation::ease_in_out(1.8).repeat_forever(true), v)
                .on_appear(move || o.set(true))
        }))
    }

    /// `haloPulse(color:)` with `maxScale` 1.6.
    fn halo_pulse_default(self, color: Color) -> View {
        self.halo_pulse(color, 1.6)
    }

    /// `shimmerSweep()` — highlight band sweeping left→right, linear 1.3 s loop, masked to content.
    fn shimmer_sweep(self) -> View {
        let content = self.into_view();
        stateful(move |scope| {
            let phase = scope.state(|| 0.0_f64);
            let p = phase.clone();
            shimmer_overlay(content.clone(), phase.get()).on_appear(move || {
                with_animation(Animation::linear(1.3).repeat_forever(false), || p.set(1.0))
            })
        })
    }

    /// `hoverCursor()` — pointing hand while hovered (balanced push/pop, popped on disappear).
    fn hover_cursor(self) -> View {
        self.cursor(Cursor::PointingHand)
    }

    /// `onHoverState(binding)`.
    fn on_hover_state(self, binding: Binding<bool>) -> View {
        self.on_hover(move |h| binding.set(h))
    }

    /// `emberHover(cornerRadius:intensity:)` — `Color.primary` overlay at `intensity` while hovered,
    /// rounded content shape, hand cursor, easeOut 0.12.
    fn ember_hover(self, corner_radius: f64, intensity: f64) -> View {
        self.ember_hover_forced(corner_radius, intensity, None)
    }

    /// `emberHover()` with defaults (9, 0.06).
    fn ember_hover_default(self) -> View {
        self.ember_hover(9.0, 0.06)
    }

    /// [`DesignExt::ember_hover`] with the hover state pinned (previews / visual diff).
    fn ember_hover_forced(self, corner_radius: f64, intensity: f64, forced: Option<bool>) -> View {
        let content = self.into_view();
        stateful(move |scope| {
            let hovering = scope.state(|| false);
            let h = forced.unwrap_or_else(|| hovering.get());
            let set = hovering.clone();
            content
                .clone()
                .overlay(
                    RoundedRectangle::new(corner_radius)
                        .fill(Color::PRIMARY.opacity(if h { intensity } else { 0.0 }))
                        .allows_hit_testing(false),
                )
                .content_shape(RoundedRectangle::new(corner_radius))
                .on_hover(move |v| set.set(v))
                .hover_cursor()
                .animation(Animation::ease_out(HOVER_DURATION), h)
        })
    }
}

impl<T: IntoView> DesignExt for T {}

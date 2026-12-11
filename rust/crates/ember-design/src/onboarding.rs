//! `Components/OnboardingIndicators.swift` and `Components/SageGlowButton.swift`.

use std::rc::Rc;

use ember_ui::prelude::*;

use crate::effects::{DesignExt, press_style};
use crate::icon::{EmberIcon, Glyph};
use crate::tokens::{EmberColor, EmberRadius, EmberType};

/// Dots spring (response, dampingFraction).
pub const DOTS_SPRING: (f64, f64) = (0.4, 0.85);

/// `OnboardingDots(active:total:label:)` — active dot elongated (18 pt) in accent.
pub fn onboarding_dots(active: usize, total: usize, label: Option<&str>) -> View {
    let mut items: Vec<View> = (0..total)
        .map(|i| {
            Capsule::new()
                .fill(if i == active { EmberColor::accent() } else { EmberColor::BORDER_STRONG })
                .frame(FrameSpec::fixed(if i == active { 18.0 } else { 6.0 }, 6.0))
                // `.id` inside the `.animation`: the dot's slide in the HStack belongs to the
                // animated subtree (SwiftUI `ForEach(0..<total, id: \.self)` + `.animation`).
                .id(i)
                .animation(Animation::spring(DOTS_SPRING.0, DOTS_SPRING.1), active)
        })
        .collect();
    if let Some(label) = label {
        items.push(
            Text::new(label)
                .font(EmberType::mono(11.0))
                .tracking(0.66)
                .foreground(EmberColor::TEXT3)
                .padding_edges(Edges::LEADING, 6.0),
        );
    }
    HStack::new(items).spacing(8.0).into_view()
}

/// `OnboardingCTA(title, onTap:)` — full-width accent button with trailing arrow and glow.
pub fn onboarding_cta(title: &str, on_tap: impl Fn() + 'static) -> View {
    onboarding_cta_forced(title, on_tap, None)
}

/// [`onboarding_cta`] with `isPressed` pinned (previews / visual diff).
pub fn onboarding_cta_forced(title: &str, on_tap: impl Fn() + 'static, pressed: Option<bool>) -> View {
    let label = HStack::new(views![
        Text::new(title).font(EmberType::medium(15.0)),
        EmberIcon::with(Glyph::ArrowRight, 16.0, 2.0, Color::WHITE),
    ])
    .spacing(9.0)
    .foreground(Color::WHITE)
    .max_width_infinity()
    .height(46.0)
    .background(EmberColor::accent())
    .clip_shape(RoundedRectangle::new(EmberRadius::MD))
    .ember_accent_glow(0.3, 24.0, 8.0);
    Button::new(on_tap, label).button_style(press_style(pressed)).hover_cursor()
}

/// `OnboardingFooter(...)` parameters.
#[derive(Clone)]
pub struct OnboardingFooter {
    pub back_title: String,
    pub on_back: Rc<dyn Fn()>,
    pub dots_active: usize,
    /// Default 3.
    pub dots_total: usize,
    pub next_title: String,
    pub next_is_finish: bool,
    /// Default true.
    pub next_enabled: bool,
    /// Default true.
    pub show_dots: bool,
    pub on_next: Rc<dyn Fn()>,
}

impl OnboardingFooter {
    /// Swift defaults: `dotsTotal 3, nextIsFinish false, nextEnabled true, showDots true`.
    pub fn new(
        back_title: &str,
        on_back: impl Fn() + 'static,
        dots_active: usize,
        next_title: &str,
        on_next: impl Fn() + 'static,
    ) -> OnboardingFooter {
        OnboardingFooter {
            back_title: back_title.into(),
            on_back: Rc::new(on_back),
            dots_active,
            dots_total: 3,
            next_title: next_title.into(),
            next_is_finish: false,
            next_enabled: true,
            show_dots: true,
            on_next: Rc::new(on_next),
        }
    }
}

impl IntoView for OnboardingFooter {
    fn into_view(self) -> View {
        let on_back = self.on_back.clone();
        let back = Button::new(
            move || on_back(),
            Text::new(self.back_title.as_str())
                .font(EmberType::medium(14.0))
                .foreground(EmberColor::TEXT2)
                .padding_edges(Edges::HORIZONTAL, 18.0)
                .height(42.0)
                .overlay(RoundedRectangle::new(EmberRadius::MD).stroke_border(EmberColor::BORDER, 1.0)),
        )
        .button_style(press_style(None))
        .hover_cursor();
        let on_next = self.on_next.clone();
        let next = Button::new(
            move || on_next(),
            HStack::new(views![
                Text::new(self.next_title.as_str()).font(EmberType::medium(14.0)),
                EmberIcon::with(if self.next_is_finish { Glyph::Check } else { Glyph::ArrowRight }, 15.0, 2.0, Color::WHITE),
            ])
            .spacing(8.0)
            .foreground(Color::WHITE)
            .padding_edges(Edges::HORIZONTAL, 22.0)
            .height(42.0)
            .background(EmberColor::accent())
            .clip_shape(RoundedRectangle::new(EmberRadius::MD))
            .opacity(if self.next_enabled { 1.0 } else { 0.45 }),
        )
        .button_style(press_style(None))
        .hover_cursor()
        .disabled(!self.next_enabled);
        HStack::new(views![
            back,
            Spacer::new(),
            self.show_dots.then(|| onboarding_dots(self.dots_active, self.dots_total, None)),
            Spacer::new(),
            next,
        ])
        .padding_edges(Edges::HORIZONTAL, 80.0)
        .padding_edges(Edges::VERTICAL, 18.0)
        .overlay_aligned(Rectangle::new().fill(EmberColor::BORDER).height(1.0), Alignment::TOP)
    }
}

/// Sage brand green (ignores Ember's accent).
pub const SAGE_BRAND: Color = Color::dynamic(Color::rgb8(0x16, 0x89, 0x5A), Color::rgb8(0x4C, 0xC3, 0x8A));

fn sage_sweep(scheme: ColorScheme, rotation_deg: f64) -> AngularGradient {
    let brand = SAGE_BRAND;
    let glint = match scheme {
        ColorScheme::Dark => Color::white(1.0, 0.95),
        ColorScheme::Light => brand.opacity(0.45),
    };
    AngularGradient::new(
        Gradient::stops(vec![
            (brand, 0.0),
            (brand.opacity(0.6), 0.22),
            (glint, 0.5),
            (brand.opacity(0.6), 0.78),
            (brand, 1.0),
        ]),
        UnitPoint::CENTER,
        Angle::degrees(rotation_deg),
    )
}

/// The Sage button body at a given rotation/hover (no state) — also used by the visual diff.
pub fn sage_glow_body(title: &str, scheme: ColorScheme, rotation_deg: f64, hovering: bool) -> View {
    let sweep = sage_sweep(scheme, rotation_deg);
    HStack::new(views![
        Circle::new().fill(SAGE_BRAND).frame(FrameSpec::fixed(6.0, 6.0)),
        Text::new(title).font(EmberType::medium(12.5)).foreground(SAGE_BRAND).line_limit(Some(1)).fixed_size(),
    ])
    .spacing(7.0)
    .padding_edges(Edges::HORIZONTAL, 13.0)
    .height(30.0)
    .background(Capsule::new().fill(EmberColor::SURFACE.opacity(if hovering { 1.0 } else { 0.65 })))
    .overlay(ZStack::new(views![
        Capsule::new().stroke(sweep.clone(), StrokeStyle::width(3.0)).blur(6.0).opacity(if hovering { 0.8 } else { 0.55 }),
        Capsule::new().stroke(sweep.clone(), StrokeStyle::width(1.6)).blur(2.0),
        Capsule::new().stroke_border(sweep, 1.0),
    ]))
    .content_shape(Capsule::new())
}

/// `SageGlowButton(title, action:)` — capsule with the rotating conic glow border (3 s linear loop),
/// hover: fill 0.65 → 1, outer glow 0.55 → 0.8 (easeInOut 0.2).
pub fn sage_glow_button(title: &str, action: impl Fn() + 'static) -> View {
    let title = title.to_string();
    let action = Rc::new(action);
    env_reader(move |env: &Env| {
        let scheme = env.color_scheme();
        let title = title.clone();
        let action = action.clone();
        stateful(move |scope| {
            let rotation = scope.state(|| 0.0_f64);
            let hovering = scope.state(|| false);
            let h = hovering.get();
            let r = rotation.clone();
            let hs = hovering.clone();
            let action = action.clone();
            Button::new(move || action(), sage_glow_body(&title, scheme, rotation.get(), h))
                .button_style(ButtonStyle::Plain)
                .hover_cursor()
                .on_hover(move |v| hs.set(v))
                .animation(Animation::ease_in_out(0.2), h)
                .on_appear(move || {
                    r.set(0.0);
                    with_animation(Animation::linear(3.0).repeat_forever(false), || r.set(360.0));
                })
        })
    })
}

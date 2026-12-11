//! Mirrors `rust/tools/swiftui-ref/Sources/CasesEffects.swift` (+ the static component copies it uses
//! from `Sources/Components.swift`). See primitives/mod.rs.

use ember_design::icon::{EmberIcon, Glyph};
use ember_ui::prelude::*;

use super::{dk, lt, rgb};
use crate::catalog::Case;

pub fn cases() -> Vec<Case> {
    vec![
        Case::new("shadow_card", 500.0, 316.0, shadow_card),
        Case::new("shadow_sweep", 470.0, 140.0, shadow_sweep),
        Case::new("shadow_sweep_light", 470.0, 140.0, shadow_sweep_light).light(),
        Case::new("shadow_dialog", 520.0, 260.0, shadow_dialog),
        Case::new("shadow_content", 320.0, 120.0, shadow_content),
        Case::new("blur", 360.0, 100.0, blur),
        Case::new("opacity_clip_mask", 420.0, 90.0, opacity_clip_mask),
        Case::new("transforms", 360.0, 110.0, transforms),
        Case::new("sf_symbols", 240.0, 60.0, sf_symbols),
        Case::new("toggle_on", 84.0, 64.0, toggle_on),
        Case::new("toggle_off", 84.0, 64.0, toggle_off),
        Case::new("card_light", 500.0, 316.0, card_light).light(),
        Case::new("model_card_ready", 480.0, 170.0, model_card_ready),
    ]
}

// MARK: - effects

fn shadow_card() -> View {
    prototype_card()
}

fn sweep(fill: Color) -> View {
    let sq = |r: f64| Rectangle::new().fill(fill).frame(FrameSpec::fixed(60.0, 60.0)).shadow(Color::BLACK, r, 0.0, 0.0);
    HStack::new(vec![sq(1.0), sq(5.0), sq(11.0), sq(22.0)]).spacing(50.0).padding(40.0)
}

fn shadow_sweep() -> View {
    sweep(dk::surface2())
}

fn shadow_sweep_light() -> View {
    sweep(lt::surface2())
}

fn shadow_dialog() -> View {
    RoundedRectangle::new(14.0)
        .fill(dk::surface2())
        .frame(FrameSpec::fixed(420.0, 120.0))
        .shadow(Color::BLACK.opacity(0.5), 35.0, 0.0, 24.0)
        .padding_edges(Edges::LEADING, 50.0)
        .padding_edges(Edges::TOP, 40.0)
}

fn shadow_content() -> View {
    HStack::new(vec![
        Text::new("Живой контекст").font(Font::custom("Geist-Medium", 14.0)).foreground(dk::text()).into_view(),
        ember_toggle_static(true),
    ])
    .spacing(12.0)
    .shadow(dk::accent().opacity(0.3), 22.0, 0.0, 8.0)
    .padding(40.0)
}

fn blur() -> View {
    HStack::new(vec![
        Capsule::new().stroke_width(dk::accent(), 3.0).frame(FrameSpec::fixed(80.0, 30.0)).blur(6.0),
        Capsule::new().stroke_width(dk::accent(), 3.0).frame(FrameSpec::fixed(80.0, 30.0)).blur(2.0),
        Text::new("Blur").font(Font::custom("Geist-SemiBold", 23.0)).foreground(dk::text()).blur(1.5),
    ])
    .spacing(30.0)
    .padding(30.0)
}

fn two_circles() -> View {
    ZStack::new(vec![
        Circle::new().fill(dk::accent()).frame(FrameSpec::fixed(40.0, 40.0)).offset(-10.0, 0.0),
        Circle::new().fill(dk::text()).frame(FrameSpec::fixed(40.0, 40.0)).offset(10.0, 0.0),
    ])
    .into_view()
}

fn opacity_clip_mask() -> View {
    HStack::new(vec![
        two_circles().opacity(0.5),
        two_circles().compositing_group().opacity(0.5),
        HStack::new(vec![
            dk::accent().frame(FrameSpec::fixed(40.0, 40.0)),
            dk::text2().frame(FrameSpec::fixed(40.0, 40.0)),
        ])
        .spacing(0.0)
        .clip_shape(RoundedRectangle::new(11.0)),
        // A gradient used as a view (`.mask(LinearGradient(..))`) fills its proposed frame; ember-ui's
        // `LinearGradient` is not a view, so it is wrapped as `Rectangle().fill(gradient)`.
        Text::new("Mask").font(Font::custom("Geist-SemiBold", 23.0)).foreground(dk::text()).mask(Rectangle::new().fill(
            LinearGradient::new(Gradient::colors(vec![Color::BLACK, Color::CLEAR]), UnitPoint::LEADING, UnitPoint::TRAILING),
        )),
    ])
    .spacing(24.0)
    .padding(25.0)
}

fn transforms() -> View {
    HStack::new(vec![
        Rectangle::new().fill(dk::accent()).frame(FrameSpec::fixed(40.0, 40.0)).scale_effect(1.07),
        Rectangle::new()
            .fill(dk::accent())
            .frame(FrameSpec::fixed(40.0, 40.0))
            .scale_effect_anchor(0.6, 0.6, UnitPoint::TOP_TRAILING)
            // `.border(c, width: 1)` == overlay of a strokeBorder'd Rectangle (no `.border` in ember-ui).
            .overlay(Rectangle::new().stroke_border(dk::text3(), 1.0)),
        EmberIcon::new(Glyph::ChevronRight).size(16.0).rotation_effect(Angle::degrees(90.0)),
        Rectangle::new().fill(dk::accent()).frame(FrameSpec::fixed(30.0, 30.0)).rotation_effect(Angle::degrees(45.0)),
    ])
    .spacing(30.0)
    .padding(30.0)
}

// MARK: - symbols

fn sf_symbols() -> View {
    let sym = |name: &str, size: f64, weight: FontWeight| Image::system(name).font(Font::system(size, weight));
    HStack::new(vec![
        sym("waveform", 12.0, FontWeight::Semibold),
        sym("waveform.circle.fill", 12.0, FontWeight::Semibold),
        sym("arrow.clockwise", 12.0, FontWeight::Semibold),
        sym("sun.max", 12.5, FontWeight::Medium),
        sym("moon", 12.5, FontWeight::Medium),
        sym("laptopcomputer", 12.5, FontWeight::Medium),
    ])
    .spacing(14.0)
    .foreground(dk::text2())
    .padding(20.0)
}

// MARK: - components

fn toggle_on() -> View {
    ember_toggle_static(true).padding(20.0)
}

fn toggle_off() -> View {
    ember_toggle_static(false).padding(20.0)
}

fn card_light() -> View {
    prototype_card_light()
}

fn model_card_ready() -> View {
    model_card_ready_view(
        "Whisper Large v3 Turbo",
        "Best accuracy for long meetings in English and Russian. Runs fully on device, no internet needed.",
        "1600 MB",
    )
    .frame(FrameSpec::new().width(440.0))
    .padding(20.0)
}

// MARK: - static component copies (Components.swift)

/// White 20pt knob with the toggle drop shadow, offset inside the 44×24 track.
fn knob(x: f64) -> View {
    Circle::new()
        .fill(Color::WHITE)
        .frame(FrameSpec::fixed(20.0, 20.0))
        .shadow(Color::BLACK.opacity(0.35), 1.0, 0.0, 1.0)
        .offset(x, 0.0)
}

/// `EmberToggleStatic`.
fn ember_toggle_static(is_on: bool) -> View {
    Button::new(
        || {},
        Capsule::new()
            .fill(if is_on { dk::accent() } else { dk::border_strong() })
            .frame(FrameSpec::fixed(44.0, 24.0))
            .overlay_aligned(knob(if is_on { 22.0 } else { 2.0 }), Alignment::LEADING),
    )
    .button_style(ButtonStyle::Plain)
}

/// `Toggle44`.
fn toggle44(is_on: bool) -> View {
    Capsule::new()
        .fill(if is_on { dk::accent() } else { Color::WHITE.opacity(0.13) })
        .frame(FrameSpec::fixed(44.0, 24.0))
        .overlay_aligned(knob(if is_on { 22.0 } else { 2.0 }), Alignment::LEADING)
}

struct CardColors {
    title: Color,
    meta: Color,
    body: Color,
    surface: Color,
    border: Color,
    glow: Color,
    bg: Color,
}

/// Shared body of `PrototypeCard` / `PrototypeCardLight` (identical structure, different colours + toggle).
fn card(c: CardColors, toggle: View) -> View {
    VStack::new(vec![
        Text::new("Планёрка · Sprint review").font(Font::custom("Geist-SemiBold", 23.0)).tracking(-0.46).foreground(c.title).into_view(),
        Text::new("12 ДЕК · 14:05 · 47 МИН")
            .font(Font::custom("GeistMono-Regular", 12.0))
            .foreground(c.meta)
            .padding_edges(Edges::TOP, 6.0),
        Text::new("Съешь же ещё этих мягких французских булок, да выпей чаю. The quick brown fox jumps over the lazy dog — 0123456789")
            .font(Font::custom("Geist-Regular", 13.5))
            .line_spacing(3.0)
            .foreground(c.body)
            .padding_edges(Edges::TOP, 12.0),
        HStack::new(vec![
            Text::new("Живой контекст").font(Font::custom("Geist-Medium", 14.0)).foreground(c.title).into_view(),
            Spacer::new(),
            toggle,
        ])
        .padding_edges(Edges::TOP, 18.0),
        RoundedRectangle::new(2.0)
            .fill(LinearGradient::new(
                Gradient::colors(vec![rgb(0xFDBA74, 1.0), rgb(0xEA580C, 1.0)]),
                UnitPoint::LEADING,
                UnitPoint::TRAILING,
            ))
            .height(4.0)
            .padding_edges(Edges::TOP, 26.0),
        Spacer::min_length(0.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)
    .padding_edges(Edges::HORIZONTAL, 24.0)
    .padding_edges(Edges::TOP, 22.0)
    .frame(FrameSpec::fixed(420.0, 236.0).alignment(Alignment::TOP_LEADING))
    .background(RoundedRectangle::new(14.0).continuous().fill(c.surface))
    .overlay(RoundedRectangle::new(14.0).continuous().stroke_width(c.border, 1.0))
    .shadow(c.glow, 22.0, 0.0, 8.0)
    .padding(40.0)
    .background(c.bg)
}

/// `PrototypeCard` (dark, literal colours).
fn prototype_card() -> View {
    card(
        CardColors {
            title: Color::white(0.96, 1.0),
            meta: rgb(0x6B6B6A, 1.0),
            body: rgb(0xA1A1A0, 1.0),
            surface: rgb(0x1C1C1F, 1.0),
            border: Color::WHITE.opacity(0.07),
            glow: dk::accent().opacity(0.3),
            bg: rgb(0x0E0E10, 1.0),
        },
        toggle44(true),
    )
}

/// `PrototypeCardLight`.
fn prototype_card_light() -> View {
    card(
        CardColors {
            title: lt::text(),
            meta: lt::text3(),
            body: lt::text2(),
            surface: lt::surface2(),
            border: lt::border(),
            glow: lt::accent().opacity(0.3),
            bg: lt::bg(),
        },
        Capsule::new()
            .fill(lt::accent())
            .frame(FrameSpec::fixed(44.0, 24.0))
            .overlay_aligned(knob(22.0), Alignment::LEADING),
    )
}

/// `ModelCardReadyView`.
fn model_card_ready_view(name: &str, desc: &str, meta: &str) -> View {
    HStack::new(vec![
        VStack::new(vec![
            HStack::new(vec![
                Text::new(name).font(Font::custom("Geist-SemiBold", 15.0)).tracking(-0.15).foreground(dk::text()).into_view(),
                HStack::new(vec![
                    Circle::new().fill(dk::good()).frame(FrameSpec::fixed(6.0, 6.0)),
                    Text::new("Ready").font(Font::custom("Geist-Regular", 11.0)).foreground(dk::good()).into_view(),
                ])
                .spacing(5.0)
                .into_view(),
                Spacer::min_length(0.0),
            ])
            .spacing(9.0)
            .into_view(),
            Text::new(desc)
                .font(Font::custom("Geist-Regular", 13.0))
                .line_spacing(2.0)
                .foreground(dk::text2())
                .fixed_size_axes(false, true),
            Text::new(meta)
                .font(Font::custom("GeistMono-Regular", 11.5))
                .foreground(dk::text3())
                .padding_edges(Edges::TOP, 2.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(7.0)
        .into_view(),
        Button::new(
            || {},
            Text::new("Select")
                .font(Font::custom("Geist-Medium", 13.0))
                .foreground(dk::text())
                .padding_edges(Edges::HORIZONTAL, 16.0)
                .height(34.0)
                .overlay(RoundedRectangle::new(11.0).stroke_border(dk::border_strong(), 1.0)),
        )
        // `EmberPressStyleStatic`: label.contentShape(Rectangle()).scaleEffect(1).
        .button_style(ButtonStyle::custom(|label, _pressed| {
            label.content_shape(Rectangle::new()).scale_effect(1.0)
        })),
    ])
    .alignment(VAlign::Top)
    .spacing(18.0)
    .padding_edges(Edges::HORIZONTAL, 20.0)
    .padding_edges(Edges::VERTICAL, 18.0)
    .background(dk::surface2())
    .overlay(RoundedRectangle::new(14.0).stroke_border(dk::border(), 1.0))
    .clip_shape(RoundedRectangle::new(14.0))
}

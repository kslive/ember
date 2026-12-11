//! `CasesShapes.swift` — shapes, path icons, trim, gradients. See primitives/mod.rs.

use ember_design::icon::{EmberIcon, Glyph};
use ember_ui::prelude::*;

use super::{dk, rgb};
use crate::catalog::Case;

pub fn cases() -> Vec<Case> {
    vec![
        Case::new("shapes_fill", 400.0, 90.0, shapes_fill),
        Case::new("shapes_stroke", 340.0, 90.0, shapes_stroke),
        Case::new("path_icons", 200.0, 100.0, path_icons),
        Case::new("shape_trim", 140.0, 80.0, shape_trim),
        Case::new("gradient_linear", 340.0, 130.0, gradient_linear),
        Case::new("gradient_radial", 160.0, 170.0, gradient_radial),
        Case::new("gradient_angular", 340.0, 150.0, gradient_angular),
    ]
}

fn shapes_fill() -> View {
    HStack::new(vec![
        Rectangle::new().fill(dk::accent()).frame(FrameSpec::fixed(48.0, 48.0)),
        RoundedRectangle::new(11.0).fill(dk::accent()).frame(FrameSpec::fixed(48.0, 48.0)),
        RoundedRectangle::new(14.0).continuous().fill(dk::accent()).frame(FrameSpec::fixed(48.0, 48.0)),
        Capsule::new().fill(dk::accent()).frame(FrameSpec::fixed(60.0, 24.0)),
        Circle::new().fill(dk::accent()).frame(FrameSpec::fixed(26.0, 26.0)),
        Ellipse::new().fill(dk::accent()).frame(FrameSpec::fixed(40.0, 20.0)),
    ])
    .spacing(12.0)
    .into_view()
    .padding(20.0)
}

fn shapes_stroke() -> View {
    HStack::new(vec![
        RoundedRectangle::new(11.0).stroke_border(dk::border_strong(), 1.0).frame(FrameSpec::fixed(60.0, 40.0)),
        RoundedRectangle::new(11.0).stroke_border(dk::accent(), 1.5).frame(FrameSpec::fixed(60.0, 40.0)),
        Capsule::new().stroke(dk::accent(), StrokeStyle::width(3.0)).frame(FrameSpec::fixed(60.0, 24.0)),
        RoundedRectangle::new(11.0)
            .stroke_border_style(dk::text2(), StrokeStyle { line_width: 1.0, dash: vec![4.0], ..Default::default() })
            .frame(FrameSpec::fixed(60.0, 40.0)),
    ])
    .spacing(12.0)
    .into_view()
    .padding(20.0)
}

/// `EmberIcon(glyph, size:)` with the Swift copy's default lineWidth 1.8 / `Dk.text`.
fn icon(glyph: Glyph, size: f64) -> View {
    EmberIcon::with(glyph, size, 1.8, dk::text()).into_view()
}

fn path_icons() -> View {
    let row = |size: f64| {
        HStack::new(vec![
            icon(Glyph::Mic, size),
            icon(Glyph::Waves, size),
            icon(Glyph::Search, size),
            icon(Glyph::Sparkle, size),
        ])
        .spacing(12.0)
        .into_view()
    };
    VStack::new(vec![row(24.0), row(16.0)]).alignment(HAlign::Leading).spacing(12.0).into_view().padding(20.0)
}

fn shape_trim() -> View {
    HStack::new(vec![
        Circle::new().trim(0.0, 0.7).stroke(dk::accent(), StrokeStyle::width(2.0)).frame(FrameSpec::fixed(20.0, 20.0)),
        Circle::new().trim(0.0, 0.7).stroke(dk::accent(), StrokeStyle::width(3.0)).frame(FrameSpec::fixed(40.0, 40.0)),
    ])
    .spacing(20.0)
    .into_view()
    .padding(20.0)
}

/// `ShimmerSweepStatic(phase:)` (Components.swift:31).
fn shimmer_sweep_static(content: impl Fn() -> View + 'static, phase: f64) -> View {
    let mask = content();
    content().overlay(
        GeometryReader::new(move |geo: &GeometryProxy| {
            let w = geo.size().width;
            // A `LinearGradient` used as a view fills its frame; ember-ui has no gradient `IntoView`.
            Rectangle::new().fill(LinearGradient::new(
                Gradient::stops(vec![
                    (Color::CLEAR, 0.0),
                    (dk::text().opacity(0.05), 0.4),
                    (dk::text().opacity(0.09), 0.5),
                    (dk::text().opacity(0.05), 0.6),
                    (Color::CLEAR, 1.0),
                ]),
                UnitPoint::LEADING,
                UnitPoint::TRAILING,
            ))
            .width(w * 0.55)
            .offset(-w * 0.55 + phase * w * 1.55, 0.0)
        })
        .mask(mask)
        .allows_hit_testing(false),
    )
}

fn skeleton_bar(fraction: f64) -> View {
    GeometryReader::new(move |geo: &GeometryProxy| {
        RoundedRectangle::new(5.0).into_view().frame(FrameSpec::fixed(geo.size().width * fraction, 10.0))
    })
    .height(10.0)
}

fn gradient_linear() -> View {
    let bars = || {
        VStack::new(vec![skeleton_bar(1.0), skeleton_bar(0.93), skeleton_bar(0.58)])
            .alignment(HAlign::Leading)
            .spacing(13.0)
            .into_view()
            .foreground(dk::surface())
    };
    VStack::new(vec![
        RoundedRectangle::new(2.0)
            .fill(LinearGradient::new(
                Gradient::colors(vec![rgb(0xFDBA74, 1.0), rgb(0xEA580C, 1.0)]),
                UnitPoint::LEADING,
                UnitPoint::TRAILING,
            ))
            .frame(FrameSpec::fixed(300.0, 4.0)),
        shimmer_sweep_static(bars, 0.5).width(300.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(20.0)
    .into_view()
    .padding(20.0)
}

fn gradient_radial() -> View {
    RoundedRectangle::new(18.0)
        .fill(RadialGradient::new(
            Gradient::colors(vec![rgb(0xFDBA74, 1.0), rgb(0xF97316, 1.0), rgb(0xEA580C, 1.0)]),
            UnitPoint { x: 0.36, y: 0.30 },
            1.0,
            64.0,
        ))
        .frame(FrameSpec::fixed(60.0, 60.0))
        .shadow(dk::accent().opacity(0.4), 18.0, 0.0, 12.0)
        .overlay(EmberIcon::with(Glyph::Mic, 30.0, 2.0, Color::WHITE))
        .padding(50.0)
}

/// `SageGlowButtonStatic` (Components.swift:58), dark scheme.
fn sage_glow_button_static(title: &str, rotation: f64, hovering: bool) -> View {
    let brand = rgb(0x4CC38A, 1.0);
    let glint = Color::white(1.0, 0.95);
    let sweep = || {
        AngularGradient::new(
            Gradient::stops(vec![
                (brand, 0.0),
                (brand.opacity(0.6), 0.22),
                (glint, 0.5),
                (brand.opacity(0.6), 0.78),
                (brand, 1.0),
            ]),
            UnitPoint::CENTER,
            Angle::degrees(rotation),
        )
    };
    Button::new(
        || {},
        HStack::new(vec![
            Circle::new().fill(brand).frame(FrameSpec::fixed(6.0, 6.0)),
            Text::new(title)
                .font(Font::custom("Geist-Medium", 12.5))
                .foreground(brand)
                .into_view()
                .line_limit(Some(1))
                .fixed_size(),
        ])
        .spacing(7.0)
        .into_view()
        .padding_edges(Edges::HORIZONTAL, 13.0)
        .height(30.0)
        .background(Capsule::new().fill(dk::surface().opacity(if hovering { 1.0 } else { 0.65 })))
        .overlay(ZStack::new(vec![
            Capsule::new().stroke(sweep(), StrokeStyle::width(3.0)).blur(6.0).opacity(if hovering { 0.8 } else { 0.55 }),
            Capsule::new().stroke(sweep(), StrokeStyle::width(1.6)).blur(2.0),
            Capsule::new().stroke_border(sweep(), 1.0),
        ]))
        .content_shape(Capsule::new()),
    )
    .button_style(ButtonStyle::Plain)
}

fn gradient_angular() -> View {
    let t = "Open in Sage";
    VStack::new(vec![
        HStack::new(vec![sage_glow_button_static(t, 0.0, false), sage_glow_button_static(t, 45.0, false)])
            .spacing(30.0)
            .into_view(),
        HStack::new(vec![sage_glow_button_static(t, 0.0, true), sage_glow_button_static(t, 45.0, true)])
            .spacing(30.0)
            .into_view(),
    ])
    .alignment(HAlign::Leading)
    .spacing(30.0)
    .into_view()
    .padding(30.0)
}

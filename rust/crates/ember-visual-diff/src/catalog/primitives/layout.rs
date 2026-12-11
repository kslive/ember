//! See primitives/mod.rs. Mirrors `rust/tools/swiftui-ref/Sources/CasesLayout.swift`.

use ember_ui::prelude::*;

use super::{copy, dk};
use crate::catalog::Case;

pub fn cases() -> Vec<Case> {
    vec![
        Case::new("vstack_default_spacing", 200.0, 140.0, vstack_default_spacing),
        Case::new("hstack_default_spacing", 240.0, 80.0, hstack_default_spacing),
        Case::new("vstack_text_text", 240.0, 100.0, vstack_text_text),
        Case::new("hstack_spacer", 340.0, 80.0, hstack_spacer),
        Case::new("hstack_flex", 300.0, 80.0, hstack_flex),
        Case::new("hstack_priority", 280.0, 80.0, hstack_priority),
        Case::new("frame_alignments", 460.0, 100.0, frame_alignments),
        Case::new("frame_flexible", 340.0, 140.0, frame_flexible),
        Case::new("padding_default", 260.0, 100.0, padding_default),
        Case::new("fixed_size_vertical", 480.0, 200.0, fixed_size_vertical),
        Case::new("zstack_overlay_alignment", 420.0, 120.0, zstack_overlay_alignment),
        Case::new("first_text_baseline", 280.0, 100.0, first_text_baseline),
        Case::new("hstack_top_alignment", 400.0, 200.0, hstack_top_alignment),
        Case::new("geometry_reader_bars", 340.0, 160.0, geometry_reader_bars),
        Case::new("offset_position", 260.0, 100.0, offset_position),
    ]
}

fn text(s: &str, font: &str, size: f64, c: Color) -> Text {
    Text::new(s).font(Font::custom(font, size)).foreground(c)
}

fn rect(c: Color, w: f64, h: f64) -> View {
    Rectangle::new().fill(c).frame(FrameSpec::fixed(w, h))
}

/// SwiftUI `.border(c, width: w)` == `.overlay(Rectangle().strokeBorder(c, lineWidth: w))`.
fn border(v: View, c: Color, w: f64) -> View {
    v.overlay(Rectangle::new().stroke_border(c, w))
}

fn vstack_default_spacing() -> View {
    VStack::new(vec![
        rect(dk::accent(), 40.0, 20.0),
        rect(dk::text2(), 60.0, 20.0),
        text("Text", "Geist-Regular", 13.0, dk::text()).into_view(),
    ])
    .padding(20.0)
}

fn hstack_default_spacing() -> View {
    HStack::new(vec![
        rect(dk::accent(), 20.0, 20.0),
        text("Ab", "Geist-Regular", 13.0, dk::text()).into_view(),
        text("Cd", "Geist-Regular", 13.0, dk::text()).into_view(),
        Circle::new().fill(dk::text2()).frame(FrameSpec::fixed(16.0, 16.0)),
    ])
    .padding(20.0)
}

fn vstack_text_text() -> View {
    VStack::new(vec![
        text("Заголовок", "Geist-SemiBold", 16.5, dk::text()).into_view(),
        text("Body text", "Geist-Regular", 13.5, dk::text2()).into_view(),
    ])
    .alignment(HAlign::Leading)
    .padding(20.0)
}

fn hstack_spacer() -> View {
    HStack::new(vec![
        text("Left", "Geist-Regular", 13.0, dk::text()).into_view(),
        Spacer::new(),
        text("Right", "Geist-Regular", 13.0, dk::text()).into_view(),
    ])
    .frame(FrameSpec::new().width(300.0))
    .background(dk::surface())
    .padding(20.0)
}

fn hstack_flex() -> View {
    HStack::new(vec![
        dk::accent().into_view(),
        dk::text2().frame(FrameSpec::new().max_width(50.0)),
        text(copy::SENTENCE, "Geist-Regular", 13.0, dk::text()).line_limit(Some(1)),
    ])
    .spacing(0.0)
    .frame(FrameSpec::fixed(260.0, 24.0))
    .padding(20.0)
}

fn hstack_priority() -> View {
    HStack::new(vec![
        text(copy::LONG_A, "Geist-Regular", 13.0, dk::text()).line_limit(Some(1)),
        text(copy::LONG_B, "Geist-Regular", 13.0, dk::text2()).line_limit(Some(1)).layout_priority(1.0),
    ])
    .frame(FrameSpec::new().width(240.0))
    .background(dk::surface())
    .padding(20.0)
}

fn frame_alignments() -> View {
    let cell = |a: Alignment| {
        border(rect(dk::accent(), 20.0, 20.0).frame(FrameSpec::fixed(120.0, 60.0).alignment(a)), dk::text3(), 1.0)
    };
    HStack::new(vec![cell(Alignment::TOP_LEADING), cell(Alignment::CENTER), cell(Alignment::BOTTOM_TRAILING)])
        .spacing(16.0)
        .padding(20.0)
}

fn frame_flexible() -> View {
    VStack::new(vec![
        text("Leading", "Geist-Regular", 13.0, dk::text())
            .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
            .background(dk::surface()),
        text("Min 50 max 200", "Geist-Regular", 13.0, dk::text())
            .frame(FrameSpec::new().min_width(50.0).max_width(200.0))
            .background(dk::surface2()),
        text("Trailing", "Geist-Regular", 13.0, dk::text())
            .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::TRAILING)),
    ])
    .frame(FrameSpec::new().width(300.0))
    .padding(20.0)
}

fn padding_default() -> View {
    HStack::new(vec![
        rect(dk::accent(), 40.0, 20.0).padding_default().background(dk::surface()),
        border(text("Pad", "Geist-Regular", 13.0, dk::text()).padding_default(), dk::text3(), 1.0),
    ])
    .alignment(VAlign::Top)
    .spacing(20.0)
    .padding(20.0)
}

fn fixed_size_vertical() -> View {
    HStack::new(vec![
        text(copy::THREE_SENTENCES, "Geist-Regular", 13.0, dk::text())
            .frame(FrameSpec::fixed(200.0, 40.0))
            .background(dk::surface()),
        VStack::new(vec![text(copy::THREE_SENTENCES, "Geist-Regular", 13.0, dk::text()).fixed_size_axes(false, true)])
            .frame(FrameSpec::fixed(200.0, 40.0))
            .background(dk::surface()),
    ])
    .alignment(VAlign::Top)
    .spacing(20.0)
    .padding(20.0)
}

fn zstack_overlay_alignment() -> View {
    HStack::new(vec![
        ZStack::new(vec![rect(dk::surface2(), 100.0, 80.0), rect(dk::accent(), 40.0, 20.0)])
            .alignment(Alignment::BOTTOM)
            .into_view(),
        rect(dk::surface2(), 100.0, 80.0).overlay_aligned(
            Rectangle::new().fill(dk::accent()).frame(FrameSpec::new().height(1.0)),
            Alignment::TOP,
        ),
        text("Label", "Geist-Regular", 13.0, dk::text())
            .frame(FrameSpec::fixed(100.0, 80.0))
            .background_aligned(rect(dk::accent(), 4.0, 40.0), Alignment::LEADING),
    ])
    .alignment(VAlign::Top)
    .spacing(24.0)
    .padding(20.0)
}

fn first_text_baseline() -> View {
    HStack::new(vec![
        text("14:05", "GeistMono-Regular", 10.0, dk::text3()).into_view(),
        text("Планёрка по спринту и обзор задач", "Geist-SemiBold", 13.0, dk::text())
            .frame(FrameSpec::new().width(160.0).alignment(Alignment::LEADING)),
        rect(dk::accent(), 2.0, 16.0),
    ])
    .alignment(VAlign::FirstTextBaseline)
    .spacing(8.0)
    .padding(20.0)
}

fn hstack_top_alignment() -> View {
    HStack::new(vec![
        text("00:12", "GeistMono-Regular", 12.0, dk::text3()).padding_edges(Edges::TOP, 2.0),
        text(copy::EN, "Geist-Regular", 14.5, dk::text())
            .line_spacing(8.0)
            .frame(FrameSpec::new().width(260.0).alignment(Alignment::LEADING)),
        Spacer::min_length(0.0),
    ])
    .alignment(VAlign::Top)
    .spacing(6.0)
    .frame(FrameSpec::new().width(360.0))
    .padding(20.0)
}

fn geometry_reader_bars() -> View {
    VStack::new(vec![
        GeometryReader::new(|geo: &GeometryProxy| {
            RoundedRectangle::new(9.5).frame(FrameSpec::fixed(geo.size().width * 0.52, 19.0))
        })
        .frame(FrameSpec::new().height(19.0)),
        RoundedRectangle::new(11.0).frame(FrameSpec::new().height(86.0)),
    ])
    .alignment(HAlign::Leading)
    .spacing(13.0)
    .foreground(dk::surface())
    .frame(FrameSpec::new().width(300.0))
    .padding(20.0)
}

fn offset_position() -> View {
    HStack::new(vec![
        ZStack::new(vec![rect(dk::surface2(), 60.0, 40.0), rect(dk::accent(), 30.0, 20.0).offset(10.0, 5.0)])
            .alignment(Alignment::TOP_LEADING)
            .into_view(),
        rect(dk::accent(), 20.0, 20.0)
            .position(50.0, 30.0)
            .frame(FrameSpec::fixed(100.0, 60.0))
            .background(dk::surface2()),
    ])
    .alignment(VAlign::Top)
    .spacing(30.0)
    .padding(20.0)
}

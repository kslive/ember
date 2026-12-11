//! See primitives/mod.rs. Mirrors `Sources/CasesText.swift`.

use ember_ui::prelude::*;

use super::{copy, dk};
use crate::catalog::Case;

pub fn cases() -> Vec<Case> {
    vec![
        Case::new("text_faces", 400.0, 220.0, text_faces),
        Case::new("text_wrap_ru", 340.0, 160.0, text_wrap_ru),
        Case::new("text_wrap_en", 300.0, 260.0, text_wrap_en),
        Case::new("text_truncate_tail", 220.0, 120.0, text_truncate_tail),
        Case::new("text_truncate_middle", 260.0, 60.0, text_truncate_middle),
        Case::new("text_tracking", 260.0, 120.0, text_tracking),
        Case::new("text_center_multiline", 340.0, 120.0, text_center_multiline),
        Case::new("text_markdown", 340.0, 80.0, text_markdown),
        Case::new("text_italic_modifier", 340.0, 80.0, text_italic_modifier),
        Case::new("text_height_limited", 240.0, 90.0, text_height_limited),
        Case::new("text_concat", 240.0, 60.0, text_concat),
        Case::new("text_emoji_flags", 240.0, 140.0, text_emoji_flags),
    ]
}

fn t(s: &str, face: &str, size: f64, c: Color) -> Text {
    Text::new(s).font(Font::custom(face, size)).foreground(c)
}

fn text_faces() -> View {
    VStack::new(vec![
        t("Ember Ёж", "Geist-Light", 36.0, dk::text()).into_view(),
        t("Regular 13.5 — Обычный текст", "Geist-Regular", 13.5, dk::text()).into_view(),
        t("Medium 14 — Средний", "Geist-Medium", 14.0, dk::text()).into_view(),
        t("SemiBold 23 — Жирный", "Geist-SemiBold", 23.0, dk::text()).into_view(),
        t("Bold 15 — Полужирный", "Geist-Bold", 15.0, dk::text()).into_view(),
        t("12 ДЕК · 14:05 · Mono", "GeistMono-Regular", 12.0, dk::text3()).into_view(),
        t("LIVE · ЭФИР", "GeistMono-Medium", 10.0, dk::accent()).into_view(),
    ])
    .alignment(HAlign::Leading)
    .spacing(4.0)
    .padding(20.0)
}

fn text_wrap_ru() -> View {
    t(copy::RU, "Geist-Regular", 13.5, dk::text2())
        .line_spacing(3.0)
        .frame(FrameSpec::new().width(300.0).alignment(Alignment::LEADING))
        .padding(20.0)
}

fn text_wrap_en() -> View {
    t(copy::EN, "Geist-Regular", 15.0, dk::text())
        .line_spacing(9.0)
        .frame(FrameSpec::new().width(260.0).alignment(Alignment::LEADING))
        .padding(20.0)
}

fn text_truncate_tail() -> View {
    VStack::new(vec![
        t(copy::EN, "Geist-Regular", 13.5, dk::text())
            .line_limit(Some(1))
            .frame(FrameSpec::new().width(160.0).alignment(Alignment::LEADING))
            .background(dk::surface()),
        t(copy::EN, "Geist-Regular", 13.5, dk::text())
            .line_limit(Some(2))
            .frame(FrameSpec::new().width(160.0).alignment(Alignment::LEADING))
            .background(dk::surface()),
    ])
    .alignment(HAlign::Leading)
    .spacing(12.0)
    .padding(20.0)
}

fn text_truncate_middle() -> View {
    t("/Users/someone/Library/Application Support/Ember/recordings", "GeistMono-Regular", 12.0, dk::text2())
        .line_limit(Some(1))
        .truncation_mode(TruncationMode::Middle)
        .frame(FrameSpec::new().width(220.0).alignment(Alignment::LEADING))
        .padding(20.0)
}

fn text_tracking() -> View {
    VStack::new(vec![
        t("Sprint review", "Geist-SemiBold", 23.0, dk::text()).tracking(-0.46).into_view(),
        t("LIVE", "GeistMono-Medium", 10.0, dk::accent()).tracking(1.2).into_view(),
        t("сегодня", "GeistMono-Regular", 10.5, dk::text3())
            .tracking(1.05)
            .text_case(Some(TextCase::Uppercase)),
    ])
    .alignment(HAlign::Leading)
    .spacing(10.0)
    .padding(20.0)
}

fn text_center_multiline() -> View {
    t("Ember records and summarizes your meetings. Всё остаётся на вашем Mac.", "Geist-Regular", 15.0, dk::text2())
        .line_spacing(3.0)
        .multiline_text_alignment(TextAlignment::Center)
        .frame(FrameSpec::new().max_width(300.0))
        .padding(20.0)
}

fn text_markdown() -> View {
    Text::markdown_inline("Plain **bold** and *italic* and `code` and [link](https://x.y) ~~strike~~")
        .font(Font::custom("Geist-Regular", 13.5))
        .foreground(dk::text())
        .frame(FrameSpec::new().width(300.0).alignment(Alignment::LEADING))
        .padding(20.0)
}

fn text_italic_modifier() -> View {
    VStack::new(vec![
        t("Upright — прямой текст", "Geist-Regular", 13.5, dk::text()).into_view(),
        t("Italic — курсивный текст", "Geist-Regular", 13.5, dk::text()).italic().into_view(),
    ])
    .alignment(HAlign::Leading)
    .spacing(8.0)
    .padding(20.0)
}

fn text_height_limited() -> View {
    t(copy::EN, "Geist-Regular", 13.5, dk::text())
        .frame(FrameSpec::new().width(200.0).height(50.0))
        .background(dk::surface())
        .padding(20.0)
}

fn text_concat() -> View {
    (Text::new("A ").font(Font::custom("GeistMono-Regular", 12.0))
        + Text::new("bold").font(Font::custom("Geist-SemiBold", 14.0)).foreground(dk::accent())
        + Text::new(" end").font(Font::custom("Geist-Regular", 13.0)))
    .foreground(dk::text())
    .padding(20.0)
}

fn flag_row(flag: &str, name: &str) -> View {
    HStack::new(vec![
        Text::new(flag).font(Font::system(22.0, FontWeight::Regular)).into_view(),
        t(name, "Geist-Regular", 14.0, dk::text()).into_view(),
    ])
    .spacing(8.0)
    .into_view()
}

fn text_emoji_flags() -> View {
    VStack::new(vec![flag_row("🇬🇧", "English"), flag_row("🇷🇺", "Русский"), flag_row("🇨🇳", "简体中文")])
        .alignment(HAlign::Leading)
        .spacing(8.0)
        .padding(20.0)
}

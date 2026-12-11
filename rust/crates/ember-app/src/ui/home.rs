//! `HomeIdleView` + `RecordButton` (`Modules/Features/Recording/Sources/HomeIdleView.swift`).

use std::rc::Rc;

use ember_core::{AppLanguage, LocaleManager};
use ember_design::prelude::*;
use ember_ui::prelude::*;

/// `LanguageChip()` bound to the shared `LocaleManager` (language switch animates easeInOut 0.3).
pub fn locale_chip(locale: &State<LocaleManager>) -> View {
    let current = locale.with(|l| l.language);
    let locale = locale.clone();
    language_chip(current, move |lang: AppLanguage| {
        with_animation(Animation::ease_in_out(0.3), || locale.update(|l| l.set_language(lang)))
    })
}

/// `HomeIdleView(isEmpty:updateBanner:onUpdate:onStart:)`.
pub fn home_idle_view(
    locale: &State<LocaleManager>,
    is_empty: bool,
    update_banner: Option<String>,
    on_update: Option<Rc<dyn Fn()>>,
    on_start: Rc<dyn Fn()>,
) -> View {
    let t = |k: &str| locale.with(|l| l.t(k));
    let pill = update_banner.map(|text| {
        let on_update = on_update.clone();
        Button::new(
            move || {
                if let Some(f) = &on_update {
                    f()
                }
            },
            HStack::new(views![
                EmberIcon::with(Glyph::Download, 13.0, 1.8, EmberColor::accent_text()),
                Text::new(text).font(EmberType::medium(12.5)).foreground(EmberColor::accent_text()),
            ])
            .spacing(7.0)
            .padding_edges(Edges::HORIZONTAL, 13.0)
            .height(34.0)
            .background(EmberColor::accent_weak())
            .clip_shape(RoundedRectangle::new(9.0))
            .content_shape(Rectangle::new()),
        )
        .button_style(press_style(None))
        .hover_cursor()
        .transition(Transition::opacity().combined(Transition::move_edge(Edge::Top)))
    });
    let header = HStack::new(views![Spacer::new(), pill, locale_chip(locale)])
        .spacing(8.0)
        .height(60.0)
        .padding_edges(Edges::HORIZONTAL, 26.0);

    let center = VStack::new(views![
        Text::new(t(if is_empty { "home.empty.title" } else { "home.ready.title" }))
            .font(EmberType::display(if is_empty { 36.0 } else { 38.0 }))
            .tracking(-0.76)
            .foreground(EmberColor::TEXT),
        Text::new(t(if is_empty { "home.empty.subtitle" } else { "home.ready.subtitle" }))
            .font(EmberType::regular(15.0))
            .foreground(EmberColor::TEXT2)
            .multiline_text_alignment(TextAlignment::Center)
            .frame(FrameSpec::new().max_width(440.0)),
        VStack::new(views![
            record_button(on_start, None),
            Text::new(t("home.shortcut")).font(EmberType::mono(12.0)).tracking(0.24).foreground(EmberColor::TEXT3),
        ])
        .spacing(20.0)
        .padding_edges(Edges::TOP, 32.0),
    ])
    .spacing(14.0);

    VStack::new(views![header, Spacer::new(), center, Spacer::new()])
        .spacing(0.0)
        .max_width_infinity()
        .max_height_infinity()
        .background(EmberColor::BG)
}

/// `RecordButton(onTap:)`; `forced_hover` pins the hover state (visual diff).
pub fn record_button(on_tap: Rc<dyn Fn()>, forced_hover: Option<bool>) -> View {
    stateful(move |scope| {
        let hovering = scope.state(|| false);
        let h = forced_hover.unwrap_or_else(|| hovering.get());
        let on_tap = on_tap.clone();
        let set = hovering.clone();
        Button::new(
            move || on_tap(),
            ZStack::new(views![
                Circle::new()
                    .fill(EmberColor::accent())
                    .frame(FrameSpec::fixed(76.0, 76.0))
                    .halo_pulse(EmberColor::accent(), 1.45),
                Circle::new().stroke_border(EmberColor::accent().opacity(0.3), 1.0).frame(FrameSpec::fixed(94.0, 94.0)),
                Circle::new()
                    .fill(EmberColor::accent())
                    .frame(FrameSpec::fixed(76.0, 76.0))
                    .shadow(EmberColor::accent().opacity(0.4), 30.0, 0.0, 10.0),
                EmberIcon::with(Glyph::Mic, 26.0, 2.0, Color::WHITE),
            ])
            .scale_effect(if h { 1.03 } else { 1.0 })
            .animation(Animation::ease_out(0.15), h)
            .frame(FrameSpec::fixed(94.0, 94.0))
            .content_shape(Circle::new()),
        )
        .button_style(ButtonStyle::Plain)
        .on_hover(move |v| set.set(v))
        .hover_cursor()
    })
}

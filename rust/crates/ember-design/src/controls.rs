//! Small components: `EmberToggle`, `RecordingBadge` (EmberStatusBadge.swift), `EmberToast`,
//! `Equalizer`, `LanguageChip`.

use std::rc::Rc;

use ember_core::{AppLanguage, ToastInfo, ToastTone};
use ember_ui::prelude::*;

use crate::effects::DesignExt;
use crate::tokens::{EmberColor, EmberType};

/// Toggle knob spring (response, dampingFraction).
pub const TOGGLE_SPRING: (f64, f64) = (0.32, 0.7);

/// `EmberToggle(isOn:)` — 44×24 capsule, white 20 pt knob, accent track when on.
pub fn ember_toggle(is_on: Binding<bool>) -> View {
    let on = is_on.get();
    let track = Capsule::new()
        .fill(if on { EmberColor::accent() } else { EmberColor::BORDER_STRONG })
        .frame(FrameSpec::fixed(44.0, 24.0))
        .overlay_aligned(
            Circle::new()
                .fill(Color::WHITE)
                .frame(FrameSpec::fixed(20.0, 20.0))
                .shadow(Color::BLACK.opacity(0.35), 1.0, 0.0, 1.0)
                .offset(if on { 22.0 } else { 2.0 }, 0.0),
            Alignment::LEADING,
        )
        .animation(Animation::spring(TOGGLE_SPRING.0, TOGGLE_SPRING.1), on);
    Button::new(move || is_on.set(!is_on.get()), track).button_style(ButtonStyle::Plain)
}

/// `RecordingBadge(label:timecode:)` — red capsule with a breathing dot.
pub fn recording_badge(label: &str, timecode: &str) -> View {
    HStack::new(views![
        Circle::new().fill(EmberColor::REC).frame(FrameSpec::fixed(9.0, 9.0)).rec_pulse(),
        Text::new(label).font(EmberType::medium(13.0)),
        Text::new(timecode).font(EmberType::mono(13.0)),
    ])
    .spacing(9.0)
    .foreground(EmberColor::REC)
    .padding_edges(Edges::HORIZONTAL, 14.0)
    .height(34.0)
    .background(EmberColor::REC.opacity(0.12))
    .clip_shape(Capsule::new())
}

/// Dot color of a toast tone.
pub fn toast_color(tone: ToastTone) -> Color {
    match tone {
        ToastTone::Info => EmberColor::accent(),
        ToastTone::Good => EmberColor::GOOD,
        ToastTone::Warn => EmberColor::WARN,
        ToastTone::Error => EmberColor::REC,
    }
}

/// `EmberToast(info:)` — the banner only (placement/transition/timer live in the app shell).
pub fn ember_toast(info: &ToastInfo) -> View {
    HStack::new(views![
        Circle::new().fill(toast_color(info.tone)).frame(FrameSpec::fixed(8.0, 8.0)),
        Text::new(info.text.as_str()).font(EmberType::medium(13.5)).foreground(EmberColor::TEXT),
    ])
    .spacing(10.0)
    .padding_edges(Edges::HORIZONTAL, 16.0)
    .padding_edges(Edges::VERTICAL, 12.0)
    .background(EmberColor::SURFACE2)
    .overlay(RoundedRectangle::new(12.0).stroke_border(EmberColor::BORDER, 1.0))
    .clip_shape(RoundedRectangle::new(12.0))
    .shadow(Color::BLACK.opacity(0.35), 22.0, 0.0, 10.0)
}

/// Toast slot spring (in/out) used by the shell.
pub const TOAST_SPRING: (f64, f64) = (0.4, 0.85);

/// `Equalizer.barCount`.
pub const EQUALIZER_BAR_COUNT: usize = 15;

/// `Equalizer(levels:paused:)` — 15 accent bars (6…40 pt); paused = thin amber line.
pub fn equalizer(levels: &[f64], paused: bool) -> View {
    let bars: Vec<View> = (0..EQUALIZER_BAR_COUNT)
        .map(|i| {
            let level = levels.get(i).copied().unwrap_or(0.0);
            let h = if paused { 4.0 } else { 6.0 + level.clamp(0.0, 1.0) * 34.0 };
            Capsule::new()
                .fill(if paused { EmberColor::WARN } else { EmberColor::accent() })
                .frame(FrameSpec::fixed(3.0, h))
                .opacity(if paused { 0.6 } else { 1.0 })
                .id(i)
        })
        .collect();
    HStack::new(bars).alignment(VAlign::Center).spacing(3.0).height(40.0)
}

/// `LanguageChip` — a borderless pull-down `Menu` (indicator hidden, fixed size) listing the 3 UI
/// languages by native name. `on_select` should run `LocaleManager::set_language` inside
/// `with_animation(Animation::ease_in_out(0.3), ..)`.
///
/// SwiftUI renders `.menuStyle(.borderlessButton)` as a borderless pull-down `NSPopUpButton` and drops
/// the custom label layout (padding, 34 pt frame, r9 border, hover overlay and the Canvas globe icon);
/// only the label text with its font and colour survives, so that is what is built here.
pub fn language_chip(current: AppLanguage, on_select: impl Fn(AppLanguage) + 'static) -> View {
    let on_select = Rc::new(on_select);
    Menu::new(
        MenuLabel::text(current.native_name()).font(EmberType::regular(13.0)).color(EmberColor::TEXT2),
        move || {
            AppLanguage::ALL_CASES
                .iter()
                .map(|&lang| {
                    let f = on_select.clone();
                    MenuItem::action(lang.native_name(), move || f(lang))
                })
                .collect()
        },
    )
    .menu_style(MenuStyle::BorderlessButton)
    .menu_indicator(false)
    .fixed_size()
}

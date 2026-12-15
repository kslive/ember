//! `WhatsNewOverlay` (native/App/Sources/WhatsNewView.swift): one-time post-update announcement,
//! modal over the whole app; notes hug their height up to 380 pt, then scroll.

use std::rc::Rc;

use ember_core::{AppLanguage, LocalizedStrings, TranscriptSource};
use ember_design::prelude::*;
use ember_ui::prelude::*;

/// Full overlay: dim backdrop (tap closes) + 560 pt card.
pub fn whats_new_overlay(version: &str, markdown: &str, on_close: impl Fn() + 'static) -> View {
    let on_close: Rc<dyn Fn()> = Rc::new(on_close);
    let tap = on_close.clone();
    ZStack::new(views![
        Color::BLACK.opacity(0.5).into_view().ignores_safe_area().on_tap(move || tap()),
        whats_new_card(version, markdown, on_close),
    ])
    .into_view()
}

/// The card alone (visual diff).
pub fn whats_new_card(version: &str, markdown: &str, on_close: Rc<dyn Fn()>) -> View {
    let show_transcript = version == "2.1.0";
    let notes = || {
        let copy = notes_markdown(markdown);
        let content = if show_transcript {
            VStack::new(views![copy, transcript_example(AppLanguage::current())])
                .alignment(HAlign::Leading)
                .spacing(17.)
                .into_view()
        } else {
            copy
        };
        content
            .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
            .padding_edges(Edges::HORIZONTAL, 24.0)
            .padding_edges(Edges::BOTTOM, 20.0)
    };
    VStack::new(views![
        HStack::new(views![
            EmberIcon::with(Glyph::Sparkle, 19.0, 1.8, EmberColor::accent_text())
                .into_view()
                .frame(FrameSpec::fixed(40.0, 40.0))
                .background(EmberColor::accent_weak())
                .clip_shape(RoundedRectangle::new(11.0)),
            Text::new(LocalizedStrings::current("whatsnew.title").replace("{v}", version))
                .font(EmberType::semibold(17.0))
                .tracking(-0.2)
                .foreground(EmberColor::TEXT),
            Spacer::new(),
        ])
        .spacing(14.0)
        .padding(24.0),
        ViewThatFits::new(Axes::VERTICAL, views![notes(), ScrollView::vertical(notes()).shows_indicators(false)])
            .frame(FrameSpec::new().max_height(380.0))
            .fixed_size_axes(false, show_transcript),
        Rectangle::new().fill(EmberColor::BORDER).height(1.0),
        HStack::new(views![
            Spacer::new(),
            EmberButton::new(LocalizedStrings::current("whatsnew.ok"), move || on_close())
                .kind(EmberButtonKind::Primary)
                .height(38.0),
        ])
        .padding_edges(Edges::HORIZONTAL, 24.0)
        .padding_edges(Edges::VERTICAL, 14.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)
    .width(560.0)
    .background(EmberColor::SURFACE2)
    .clip_shape(RoundedRectangle::new(14.0))
    .shadow(Color::BLACK.opacity(0.35), 70.0, 0.0, 30.0)
}

/// Use the actual transcript layout with a fixed, fictional exchange.
fn transcript_example(language: AppLanguage) -> View {
    let (question, answer) = match language {
        AppLanguage::Ru => ("Когда покажем новую версию?", "В пятницу. Я пришлю ссылку на встречу."),
        AppLanguage::En => ("When can we show the new version?", "Friday. I'll send the meeting link."),
    };
    VStack::new(views![
        super::transcript::turn(language, TranscriptSource::Mic, "00:12".into(), Text::new(question), None),
        super::transcript::turn(language, TranscriptSource::System, "00:15".into(), Text::new(answer), None),
    ])
    .alignment(HAlign::Leading)
    .spacing(0.)
    .padding_edges(Edges::HORIZONTAL, 18.)
    .padding_edges(Edges::TOP, 17.)
    .background(EmberColor::BG)
    .clip_shape(RoundedRectangle::new(12.))
    .overlay(RoundedRectangle::new(12.).stroke_border(EmberColor::BORDER, 1.))
}

/// Tiny release-note renderer: `##`/`###` headings, `- `/`* ` bullets, inline markdown,
/// plain paragraphs (`NotesMarkdown`).
fn notes_markdown(md: &str) -> View {
    let lines: Vec<View> = md
        .split('\n')
        .map(|raw| {
            let line = trim_whitespaces(raw);
            let line = line.as_str();
            if line.is_empty() {
                Color::CLEAR.into_view().height(3.0)
            } else if let Some(h) = line.strip_prefix("### ") {
                Text::markdown_inline(h)
                    .font(EmberType::semibold(13.5))
                    .foreground(EmberColor::TEXT)
                    .padding_edges(Edges::TOP, 5.0)
            } else if let Some(h) = line.strip_prefix("## ") {
                Text::markdown_inline(h)
                    .font(EmberType::semibold(14.5))
                    .foreground(EmberColor::TEXT)
                    .padding_edges(Edges::TOP, 7.0)
            } else if let Some(b) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                HStack::new(views![
                    Text::new("—").font(EmberType::regular(13.5)).foreground(EmberColor::accent_text()),
                    Text::markdown_inline(b)
                        .font(EmberType::regular(13.5))
                        .line_spacing(3.0)
                        .foreground(EmberColor::TEXT2),
                    Spacer::min_length(0.0),
                ])
                .alignment(VAlign::Top)
                .spacing(10.0)
                .into_view()
            } else {
                Text::markdown_inline(line).font(EmberType::regular(13.5)).line_spacing(3.0).foreground(EmberColor::TEXT2)
            }
        })
        .collect();
    VStack::new(lines).alignment(HAlign::Leading).spacing(7.0).into_view()
}

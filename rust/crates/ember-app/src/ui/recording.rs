//! `RecordingView` (`Modules/Features/Recording/Sources/RecordingView.swift`): badge + timer,
//! live transcript with the letter-by-letter (grapheme) reveal, equalizer, pause/resume/stop.

use std::cell::RefCell;
use std::rc::Rc;

use ember_core::{LocaleManager, SpeakerLabel, TranscriptSegment, swift_str};
use ember_design::prelude::*;
use ember_platform::format;
use ember_ui::prelude::*;

use super::home::locale_chip;

/// Plain data the screen renders (Swift reads `engine.status/elapsed/levels` + `segments`).
#[derive(Clone, Debug, PartialEq)]
pub struct RecordingProps {
    pub elapsed: f64,
    pub paused: bool,
    pub levels: Vec<f64>,
    pub segments: Vec<TranscriptSegment>,
    /// Previews / visual diff: start the live row fully revealed (the reference is captured after
    /// the 30 ms typewriter has settled). The app passes `false` (Swift `shownChars = 0`).
    pub preview_reveal_all: bool,
}

/// Reveal step of the 33 Hz typewriter (RecordingView.swift:191-194).
pub fn reveal_step(shown: usize, target: usize) -> usize {
    if shown < target { target.min(shown + 1.max((target - shown) / 8)) } else { shown }
}

/// `RecordingView(engine:segments:onStop:)`. `on_toggle_pause` = `isPaused ? resume : pause`.
pub fn recording_view(
    locale: &State<LocaleManager>,
    props: &RecordingProps,
    on_toggle_pause: Rc<dyn Fn()>,
    on_stop: Rc<dyn Fn()>,
) -> View {
    VStack::new(views![header(locale, props, on_toggle_pause), transcript(locale, props), footer(props, on_stop)])
        .spacing(0.0)
        .max_width_infinity()
        .max_height_infinity()
        .background(EmberColor::BG)
}

fn header(locale: &State<LocaleManager>, props: &RecordingProps, on_toggle_pause: Rc<dyn Fn()>) -> View {
    let label = locale.with(|l| l.t("recording.status"));
    HStack::new(views![
        recording_badge(&label, &format::timecode(props.elapsed)),
        Spacer::new(),
        Button::new(
            move || on_toggle_pause(),
            EmberIcon::with(if props.paused { Glyph::Play } else { Glyph::Pause }, 15.0, 1.8, EmberColor::TEXT2)
                .into_view()
                .frame(FrameSpec::fixed(34.0, 34.0))
                .overlay(RoundedRectangle::new(9.0).stroke_border(EmberColor::BORDER, 1.0)),
        )
        .button_style(press_style(None))
        .hover_cursor(),
        locale_chip(locale),
    ])
    .spacing(8.0)
    .height(60.0)
    .padding_edges(Edges::HORIZONTAL, 26.0)
    .overlay_aligned(Rectangle::new().fill(EmberColor::BORDER).height(1.0), Alignment::BOTTOM)
}

const BOTTOM_ID: &str = "transcript-bottom";

fn transcript(locale: &State<LocaleManager>, props: &RecordingProps) -> View {
    let (live_header, me, them) =
        locale.with(|l| (l.t("transcript.live"), l.t("speaker.me.short"), l.t("speaker.them.short")));
    let segments = props.segments.clone();
    let reveal_all = props.preview_reveal_all;
    stateful(move |scope| {
        let proxy = scope.scroll_proxy();
        let mut rows: Vec<View> = vec![
            Text::new(live_header.as_str())
                .font(EmberType::mono(10.5))
                .tracking(1.26)
                .text_case(Some(TextCase::Uppercase))
                .foreground(EmberColor::TEXT3)
                .padding_edges(Edges::BOTTOM, 22.0),
        ];
        if segments.is_empty() {
            rows.push(caret());
        }
        let n = segments.len();
        for seg in segments.iter().take(n.saturating_sub(1)) {
            rows.push(segment_row(seg, &me, &them).id(seg.id.as_str()));
        }
        if let Some(last) = segments.last() {
            rows.push(live_typewriter_row(last.clone(), n, me.clone(), them.clone(), reveal_all).id("live-row"));
        }
        rows.push(Color::CLEAR.height(1.0).id(BOTTOM_ID));
        let live_text = segments.last().map(|s| s.text.clone()).unwrap_or_default();
        let p1 = proxy.clone();
        let p2 = proxy.clone();
        ScrollView::vertical(
            LazyVStack::new(rows)
                .alignment(HAlign::Leading)
                .spacing(0.0)
                .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
                .padding_edges(Edges::HORIZONTAL, 40.0)
                .padding_edges(Edges::VERTICAL, 28.0),
        )
        .shows_indicators(false)
        .reader(&proxy)
        .on_change(n, move || with_animation(Animation::ease_out(0.25), || p1.scroll_to(BOTTOM_ID, Some(UnitPoint::BOTTOM))))
        .on_change(live_text, move || {
            with_animation(Animation::ease_out(0.25), || p2.scroll_to(BOTTOM_ID, Some(UnitPoint::BOTTOM)))
        })
    })
}

fn caret() -> View {
    Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(2.0, 16.0)).caret_blink()
}

/// `RowPrefix` — timecode + speaker-tag columns.
fn row_prefix(seg: &TranscriptSegment, me: &str, them: &str) -> Vec<View> {
    let tag: View = match SpeakerLabel::tag(seg.source, me, them) {
        Some(lbl) => Text::new(lbl).font(EmberType::mono(11.0)).foreground(EmberColor::accent_text()).fixed_size(),
        None => Color::CLEAR.into_view(),
    };
    vec![
        Text::new(seg.timecode()).font(EmberType::mono(12.0)).foreground(EmberColor::TEXT3).padding_edges(Edges::TOP, 2.0),
        tag.frame(FrameSpec::new().width(27.0).alignment(Alignment::LEADING)).padding_edges(Edges::TOP, 2.0),
    ]
}

/// `SegmentRow` — a confirmed row.
fn segment_row(seg: &TranscriptSegment, me: &str, them: &str) -> View {
    let mut items = row_prefix(seg, me, them);
    items.push(Text::new(seg.text.as_str()).font(EmberType::regular(15.0)).line_spacing(9.0).foreground(EmberColor::TEXT));
    items.push(Spacer::min_length(0.0).into_view());
    HStack::new(items).alignment(VAlign::Top).spacing(6.0).padding_edges(Edges::BOTTOM, 18.0)
}

/// `LiveTypewriterRow` — the last row; owns the 30 ms reveal timer and `shownChars` (graphemes).
/// State persists across hypothesis updates; resets when `segment_count` changes.
fn live_typewriter_row(seg: TranscriptSegment, segment_count: usize, me: String, them: String, reveal_all: bool) -> View {
    stateful(move |scope| {
        let initial = if reveal_all { swift_str::count(&seg.text) } else { 0 };
        let shown = scope.state(move || initial);
        let text_ref = scope.retained(|| RefCell::new(String::new()));
        text_ref.replace(seg.text.clone());
        let tick_shown = shown.clone();
        let tick_text = text_ref.clone();
        scope.retained(move || {
            Timer::repeating(0.03, move || {
                let target = swift_str::count(&tick_text.borrow());
                let cur = tick_shown.get();
                if cur < target {
                    tick_shown.set(reveal_step(cur, target));
                }
            })
        });
        let shown_now = shown.get();
        let mut items = row_prefix(&seg, &me, &them);
        items.push(
            HStack::new(views![
                Text::new(swift_str::prefix(&seg.text, shown_now))
                    .font(EmberType::regular(15.0))
                    .line_spacing(9.0)
                    .foreground(EmberColor::TEXT2),
                caret(),
            ])
            .alignment(VAlign::FirstTextBaseline)
            .spacing(3.0)
            .into_view(),
        );
        items.push(Spacer::min_length(0.0).into_view());
        let reset = shown.clone();
        let clamp = shown.clone();
        let new_text = seg.text.clone();
        HStack::new(items)
            .alignment(VAlign::Top)
            .spacing(6.0)
            .padding_edges(Edges::BOTTOM, 18.0)
            .on_change(segment_count, move || reset.set(0))
            .on_change(seg.text.clone(), move || {
                let c = swift_str::count(&new_text);
                if clamp.get() > c {
                    clamp.set(c);
                }
            })
    })
}

fn footer(props: &RecordingProps, on_stop: Rc<dyn Fn()>) -> View {
    let level_key: Vec<u64> = props.levels.iter().map(|v| v.to_bits()).collect();
    HStack::new(views![
        equalizer(&props.levels, props.paused).animation(Animation::linear(0.12), level_key),
        Button::new(
            move || on_stop(),
            ZStack::new(views![
                Circle::new()
                    .fill(EmberColor::REC)
                    .frame(FrameSpec::fixed(64.0, 64.0))
                    .shadow(Color::hex("#EF4444").opacity(0.4), 24.0, 0.0, 10.0),
                RoundedRectangle::new(6.0).fill(Color::WHITE).frame(FrameSpec::fixed(22.0, 22.0)),
            ]),
        )
        .button_style(press_style(None))
        .hover_cursor(),
        Text::new(format::timecode(props.elapsed))
            .font(EmberType::mono(15.0))
            .foreground(EmberColor::REC)
            .frame(FrameSpec::new().width(54.0).alignment(Alignment::LEADING)),
    ])
    .spacing(24.0)
    .height(104.0)
    .max_width_infinity()
    .overlay_aligned(Rectangle::new().fill(EmberColor::BORDER).height(1.0), Alignment::TOP)
}

#[cfg(test)]
mod tests {
    use super::reveal_step;

    #[test]
    fn reveal_math_matches_swift() {
        assert_eq!(reveal_step(0, 80), 10);
        assert_eq!(reveal_step(0, 5), 1);
        assert_eq!(reveal_step(79, 80), 80);
        assert_eq!(reveal_step(80, 80), 80);
        assert_eq!(reveal_step(70, 100), 73);
    }
}

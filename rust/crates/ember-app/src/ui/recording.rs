//! `RecordingView` (`Modules/Features/Recording/Sources/RecordingView.swift`): badge + timer,
//! live transcript with the letter-by-letter (grapheme) reveal, equalizer, pause/resume/stop.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ember_core::{AppLanguage, LocaleManager, TranscriptSegment, swift_str};
use ember_design::prelude::*;
use ember_platform::format;
use ember_platform::workspace;
use ember_ui::prelude::*;

use super::home::locale_chip;
use super::transcript::{self, Paragraph};

/// Plain data the screen renders (Swift reads `engine.status/elapsed/levels` + `segments`).
#[derive(Clone, Debug, PartialEq)]
pub struct RecordingProps<Segments = Vec<TranscriptSegment>> {
    pub elapsed: f64,
    pub paused: bool,
    pub levels: Vec<f64>,
    pub segments: Segments,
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
    // The preview API owns its fixture. The app already has a published state
    // and passes that directly, without copying an entire call on every tick.
    let live = RecordingProps {
        elapsed: props.elapsed,
        paused: props.paused,
        levels: props.levels.clone(),
        segments: State::new(props.segments.clone()),
        preview_reveal_all: props.preview_reveal_all,
    };
    live_recording_view(locale, &live, on_toggle_pause, on_stop)
}

type LiveSegments = State<Vec<TranscriptSegment>>;

pub(super) fn live_recording_view(
    locale: &State<LocaleManager>,
    props: &RecordingProps<LiveSegments>,
    on_toggle_pause: Rc<dyn Fn()>,
    on_stop: Rc<dyn Fn()>,
) -> View {
    VStack::new(views![header(locale, props, on_toggle_pause), transcript(locale, props), footer(props, on_stop)])
        .spacing(0.0)
        .max_width_infinity()
        .max_height_infinity()
        .background(EmberColor::BG)
}

fn header<T>(locale: &State<LocaleManager>, props: &RecordingProps<T>, on_toggle_pause: Rc<dyn Fn()>) -> View {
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

/// Keep a snapshot only while this recording is on screen. Equalizer, clock
/// and typewriter updates must not regroup (or clone) the entire transcript.
struct LiveRows {
    lines: Rc<[TranscriptSegment]>,
    language: AppLanguage,
    before: View,
    active: Option<Paragraph>,
    after: Option<View>,
}

impl LiveRows {
    fn new(segments: &[TranscriptSegment], language: AppLanguage) -> Self {
        let mut groups = transcript::paragraphs(segments);
        let lines: Rc<[TranscriptSegment]> = Rc::from(segments);
        // A simultaneous reply can start below a phrase that's still being
        // transcribed. Keep the caret on the phrase receiving the last words.
        let last = segments.iter().rposition(|line| !line.text.trim().is_empty());
        let current = groups.iter().rposition(|group| Some(group.last()) == last);
        let after = current.filter(|&i| i + 1 < groups.len()).map(|i| {
            transcript::rows(lines.clone(), groups.split_off(i + 1).into(), language)
        });
        let active = groups.pop();
        let before = transcript::rows(lines.clone(), groups.into(), language);
        Self { lines, language, before, active, after }
    }
}

fn transcript(locale: &State<LocaleManager>, props: &RecordingProps<LiveSegments>) -> View {
    let (heading, language) = locale.with(|l| (l.t("transcript.live"), l.language));
    let segments = props.segments.clone();
    let paused = props.paused;
    let reduce_motion = workspace::reduce_motion();
    let reveal_all = props.preview_reveal_all || paused || reduce_motion;
    stateful(move |scope| {
        let proxy = scope.scroll_proxy();
        let cache = scope.retained(|| RefCell::new(LiveRows::new(&[], language)));
        let mut cache = cache.borrow_mut();
        segments.with(|lines| {
            if cache.language != language || cache.lines.as_ref() != lines.as_slice() {
                *cache = LiveRows::new(lines, language);
            }
        });
        let mut rows = vec![cache.before.clone()];
        if let Some(group) = &cache.active {
            let last = &cache.lines[group.last()];
            let key = (&last.meeting_id, last.source, last.start_seconds.to_bits());
            let row = live_row(group, &cache.lines, language, reveal_all, paused, proxy.clone());
            rows.push(row.id(key));
            rows.extend(cache.after.clone());
        } else if !paused {
            rows.push(caret(reduce_motion));
        }
        // Leave one line of headroom while the new layout reaches the scroll view.
        rows.push(Color::CLEAR.height(22.0).id(BOTTOM_ID));
        let follow = proxy.clone();
        let initial = proxy.clone();
        let end = cache.lines.last().map(|line| (&line.id, &line.text));
        transcript::pane(heading.clone(), rows, Some(&proxy))
            .on_appear(move || initial.scroll_to(BOTTOM_ID, Some(UnitPoint::BOTTOM)))
            .on_change((cache.lines.len(), end), move || {
                let jump = || follow.scroll_to(BOTTOM_ID, Some(UnitPoint::BOTTOM));
                if reduce_motion { jump() } else { with_animation(Animation::ease_out(0.18), jump) }
            })
    })
}

fn caret(still: bool) -> View {
    let bar = Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(2.0, 16.0));
    if still { bar } else { bar.caret_blink() }
}

/// The recognizer can revise its last phrase. Keep confirmed words visible
/// and animate only the suffix, using graphemes rather than UTF-8 bytes.
fn live_row(
    group: &Paragraph,
    lines: &[TranscriptSegment],
    language: AppLanguage,
    reveal_all: bool,
    paused: bool,
    scroll: ScrollProxy,
) -> View {
    let first = lines[group.first()].clone();
    let (text, split) = group.text(lines);
    let target = swift_str::count(&text[split..]);
    stateful(move |scope| {
        let shown = scope.state(|| if reveal_all { target } else { 0 });
        let length = scope.retained(|| Cell::new(target));
        length.set(target);
        let tick = shown.clone();
        scope.retained(move || {
            Timer::repeating(0.03, move || {
                let goal = length.get();
                let cur = tick.get();
                if cur < goal {
                    tick.set(reveal_step(cur, goal));
                }
            })
        });
        let n = if reveal_all { target } else { shown.get().min(target) };
        let prefix = Text::new(&text[..split]);
        let body = if paused {
            Text::new(&text)
        } else {
            prefix + Text::new(swift_str::prefix(&text[split..], n)).foreground(EmberColor::TEXT2)
        };
        let p = scroll.clone();
        let clamp = shown.clone();
        let cursor = (!paused).then(|| caret(reveal_all));
        transcript::row(&first, language, body, cursor)
            .on_change((target, reveal_all), move || {
                if reveal_all || clamp.get() > target {
                    clamp.set(target);
                }
            })
            // The final phrase can wrap several times between ASR updates.
            // Follow actual height changes, not each keystroke or just the last.
            .on_geometry_change(move |_| p.scroll_to(BOTTOM_ID, Some(UnitPoint::BOTTOM)))
    })
}

fn footer<T>(props: &RecordingProps<T>, on_stop: Rc<dyn Fn()>) -> View {
    let level_key: Vec<u64> = props.levels.iter().map(|v| v.to_bits()).collect();
    HStack::new(views![
        equalizer(&props.levels, props.paused).animation(Animation::linear(0.12), level_key),
        Button::new(
            move || on_stop(),
            ZStack::new(views![
                Circle::new().fill(EmberColor::REC).frame(FrameSpec::fixed(64.0, 64.0)).shadow(
                    Color::hex("#EF4444").opacity(0.4),
                    24.0,
                    0.0,
                    10.0
                ),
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

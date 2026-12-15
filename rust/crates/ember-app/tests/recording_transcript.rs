//! Display live ASR revisions in a real, offscreen AppKit window. No capture devices.
use std::rc::Rc;
use std::time::{Duration, Instant};

use ember_app::ui::recording::{RecordingProps, recording_view};
use ember_core::TranscriptSource::{Mic, System, Unknown};
use ember_core::{AppLanguage, LocaleManager, TranscriptSegment, TranscriptSource};
use ember_design::prelude::EmberFonts;
use ember_ui::guard::contained_panics;
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;

fn line(source: TranscriptSource, text: &str, start: f64, end: f64) -> TranscriptSegment {
    TranscriptSegment::new("demo", text, start, end, source)
}

fn main() {
    // SAFETY: single-threaded, before any preference access.
    unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.Recording-tests") };
    EmberFonts::register().expect("bundled transcript fonts");
    let panics = contained_panics();
    let locale = State::new(LocaleManager::new(Some(AppLanguage::Ru)));
    let props = State::new(RecordingProps {
        elapsed: 24.,
        paused: false,
        levels: vec![0.4; 15],
        segments: Vec::new(),
        preview_reveal_all: true,
    });
    let lang = locale.clone();
    let data = props.clone();
    let host = Host::new(move || recording_view(&lang, &data.get(), Rc::new(|| {}), Rc::new(|| {})));
    let size = Size::new(699., 630.);
    host.set_color_scheme(Some(ColorScheme::Dark));
    let w = TestWindow::new(&host, size);
    let at = |s: &str| host.frame_of_text(s).unwrap_or_else(|| panic!("missing {s}"));
    w.pump(0.06);
    assert!(host.frame_of_text("Я").is_none());

    props.update(|p| {
        p.segments = vec![
            line(Mic, "Кто покажет сборку?", 0., 2.7),
            line(System, "Я могу показать", 3., 4.2),
            line(System, "демо.", 4.2, 4.6),
            line(Mic, "В", 6., 6.2),
            line(Mic, "общем, в среду.", 6.2, 9.),
        ];
    });
    w.pump(0.15);
    let speaker = at("Собеседник");
    let time = at("00:03");
    let body = at("Я могу показать демо.");
    assert!(speaker.max_y() < body.min_y());
    assert_eq!(speaker.min_x(), body.min_x());
    assert_eq!(at("Я").min_x(), at("Кто покажет сборку?").min_x());
    assert!((speaker.mid_y() - time.mid_y()).abs() <= 1.);
    assert!((time.max_x() - (size.width - 30.)).abs() < 1.);
    assert_eq!(host.frames_of_text("Я").len(), 2);
    assert_eq!(host.frames_of_text("Собеседник").len(), 1);
    assert_eq!(at("В общем, в среду.").min_x(), body.min_x());
    assert!(!host.texts().iter().any(|(s, _)| matches!(s.as_str(), "[Я]" | "[С]")));

    // A replacement may shorten the hypothesis without changing its ID or the number of segments.
    props.update(|p| {
        p.segments.last_mut().unwrap().text = "пятницу.".into();
        p.paused = true;
    });
    w.pump(0.08);
    assert_eq!(at("В пятницу.").min_x(), body.min_x());
    assert!(host.frame_of_text("В общем, в среду.").is_none());
    assert_eq!(at("Я могу показать демо."), body);

    locale.set(LocaleManager::new(Some(AppLanguage::En)));
    host.set_color_scheme(Some(ColorScheme::Light));
    props.update(|p| {
        p.paused = false;
        p.segments.push(line(Unknown, "Hello", 10., 11.));
    });
    w.pump(0.12);
    assert_eq!(at("Me").min_x(), at("Speaker").min_x());
    assert_eq!(at("Audio").min_x(), at("Speaker").min_x());
    assert_eq!(at("Hello").min_x(), at("Audio").min_x());
    assert_eq!(at("Hello").min_x(), body.min_x());

    // The most recent ASR update can belong to the earlier of two
    // simultaneous rows. Only its suffix should still be animating.
    props.update(|p| {
        p.preview_reveal_all = false;
        p.segments = vec![
            line(System, "I'll send", 12., 12.5),
            line(Mic, "I'll check the link.", 12.1, 13.8),
            line(System, "the release notes tomorrow.", 12.5, 14.),
        ];
    });
    w.pump(0.08);
    let response = at("I'll check the link.");
    assert!(at("Speaker").max_y() < response.min_y());
    assert_eq!(host.frames_of_text("Speaker").len(), 1);
    props.update(|p| p.paused = true);
    w.pump(0.08);
    assert!(at("I'll send the release notes tomorrow.").max_y() < response.min_y());

    // A long reply can wrap several times before the next recognizer update.
    // Sample while the graphemes appear, not only after scrolling settles.
    props.update(|p| {
        p.paused = false;
        p.preview_reveal_all = true;
        p.segments = (0..330)
            .map(|i| {
                let start = (i * 2) as f64;
                line(if i % 2 == 0 { Mic } else { System }, &format!("Line {i}"), start, start + 1.)
            })
            .collect();
    });
    w.pump(0.45);
    let header = at("TRANSCRIPT · LIVE");
    let previous = at("Line 329");
    assert!(previous.min_y() > header.max_y() && previous.max_y() < size.height - 104.);
    assert!(host.texts().len() < 150, "only rows near the viewport should be mounted");
    let reply = "Several words, ".repeat(18) + "END";
    props.update(|p| {
        p.preview_reveal_all = false;
        p.segments.last_mut().unwrap().text = reply.clone();
    });
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        w.pump(0.04);
        let Some((s, frame)) = host.texts().into_iter().find(|(s, _)| s.starts_with("Several")) else { continue };
        assert_eq!(frame.min_x(), speaker.min_x(), "wrapped live text should stay aligned with the name");
        assert!(frame.max_y() < size.height - 104., "live text under controls: {frame:?}");
        if s == reply {
            break;
        }
    }
    assert!(at(&reply).height() > previous.height());
    assert_eq!(at("TRANSCRIPT · LIVE"), header);
    assert_eq!(contained_panics(), panics);
    println!("test result: ok. 1 passed");
}

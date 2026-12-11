//! Real-UI click-through regression: the real root view (`root_view`, onboarded shell) in an
//! offscreen, never-shown 1328×901 window (the user's size), driven by synthesized `NSEvent`
//! mouse down/up through `hitTest:` (`ember_ui::testing::TestWindow`). Only the run loop renders
//! (no `render_now`), so a stalled render schedule fails.
//!
//! Settings nav → every tab → controls inside the settings ScrollView (theme segment, a toggle;
//! the prefs change) → Home → Record (a fake engine ticking elapsed/levels from a background
//! thread through the model's main-queue hop, like `RecordingEngine`) → the timecode advances on
//! screen → Stop → the delete dialog (shown by a state change) takes clicks right away.
//! Services are the flow-test doubles: no microphone, no permission prompt, no overlay panel.

mod support;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ember_app::lifecycle;
use ember_app::model::AppRoute;
use ember_app::services::{Listener, RecorderApi, Services};
use ember_app::ui::root::{RootCtx, root_view};
use ember_audio::{EngineEvent, LEVEL_BARS};
use ember_core::settings::keys;
use ember_core::{AppTheme, RecordingStatus, SettingsStore, TranscriptSource};
use ember_design::prelude::EmberFonts;
use ember_store::MeetingStore;
use ember_ui::guard::contained_panics;
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;
use objc2::MainThreadMarker;
use support::*;

const T: Duration = Duration::from_secs(10);

/// `SyntheticRecorder` plus the real engine's event stream: `Elapsed` / `Levels` every 0.1 s from
/// a background thread while recording.
struct TickingRecorder {
    inner: Arc<SyntheticRecorder>,
    listener: Mutex<Option<Listener<EngineEvent>>>,
    running: Arc<AtomicBool>,
}

impl RecorderApi for TickingRecorder {
    fn set_listener(&self, listener: Listener<EngineEvent>) {
        *self.listener.lock().unwrap() = Some(listener.clone());
        self.inner.set_listener(listener);
    }
    fn request_mic_permission(&self) -> bool {
        self.inner.request_mic_permission()
    }
    fn start(&self, meeting_id: &str) -> Result<(), String> {
        self.inner.start(meeting_id)?;
        let listener = self.listener.lock().unwrap().clone();
        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut n = 0u64;
            while running.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
                n += 1;
                if let Some(l) = &listener {
                    l(EngineEvent::Elapsed(t0.elapsed().as_secs_f64()));
                    let mut levels = [0.0; LEVEL_BARS];
                    for (i, v) in levels.iter_mut().enumerate() {
                        *v = ((n as usize + i) % 7) as f64 / 7.0;
                    }
                    l(EngineEvent::Levels(levels));
                }
            }
        });
        Ok(())
    }
    fn pause(&self) {
        self.inner.pause()
    }
    fn resume(&self) {
        self.inner.resume()
    }
    fn stop(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        self.running.store(false, Ordering::SeqCst);
        self.inner.stop()
    }
    fn reset(&self) {
        self.inner.reset()
    }
    fn status(&self) -> RecordingStatus {
        self.inner.status()
    }
    fn elapsed(&self) -> f64 {
        self.inner.elapsed()
    }
    fn levels(&self) -> [f64; LEVEL_BARS] {
        self.inner.levels()
    }
    fn live_samples(&self) -> Vec<f32> {
        self.inner.live_samples()
    }
    fn system_samples(&self) -> Vec<f32> {
        self.inner.system_samples()
    }
    fn live_count(&self, source: TranscriptSource) -> usize {
        self.inner.live_count(source)
    }
    fn live_slice(&self, source: TranscriptSource, from: usize) -> Vec<f32> {
        self.inner.live_slice(source, from)
    }
    fn recordings_dir(&self) -> PathBuf {
        self.inner.recordings_dir()
    }
    fn purge_recordings(&self) {
        self.inner.purge_recordings()
    }
}

fn main() {
    let home = isolate("click_through");
    let mtm = MainThreadMarker::new().expect("main thread");
    let prefs = ember_core::prefs::standard();
    prefs.set_string(keys::LANGUAGE, "en");
    prefs.set_bool(keys::ONBOARDED, true);
    prefs.set_bool(keys::LIVE_OVERLAY, false);
    prefs.set_string(keys::EXPORT_FOLDER, &home.join("export").to_string_lossy());
    let _ = EmberFonts::register();

    let journal = Journal::default();
    let synthetic = SyntheticRecorder::new(journal.clone(), home.join("rec"), tone(3.0), tone(3.0), 1.0);
    let rec = Arc::new(TickingRecorder { inner: synthetic, listener: Mutex::new(None), running: Arc::new(AtomicBool::new(false)) });
    let services = Services {
        store: MeetingStore::open_at(&home.join("click_through.sqlite")),
        recorder: rec.clone(),
        asr: FakeAsr::new(journal.clone()),
        summary: FakeSummary::new(journal.clone()),
        call_detect: FakeCallDetect::new(journal.clone()),
        live_context: Arc::new(FakeLiveContext { journal: journal.clone() }),
        platform: FakePlatform::new(journal.clone()),
    };
    let ctx = Rc::new(lifecycle::launch_with(mtm, services));
    ctx.onboarded.set(true);
    let model = ctx.model.clone();
    let t = |k: &str| ctx.locale.with(|l| l.t(k));

    let rc = RootCtx::new(&ctx);
    let host = Host::new(move || root_view(&rc));
    let w = TestWindow::new(&host, Size::new(1328.0, 901.0));
    let panics = contained_panics();
    let settle = || w.pump(0.3);
    let shows = |text: &str| host.frame_of_text(text).is_some() || host.frame_of_text(&text.to_uppercase()).is_some();
    let mut passed = 0;
    let mut ok = |name: &str| {
        println!("test {name} ... ok");
        passed += 1;
    };
    settle();
    assert_eq!(model.route.get(), AppRoute::Home);

    assert!(w.click_text(&t("nav.settings")), "sidebar Settings item");
    settle();
    assert_eq!(model.route.get(), AppRoute::Settings);
    assert!(shows(&t("settings.title")), "settings screen shown");
    ok("settings_nav");

    // Each tab: its label, then a text only that tab shows.
    let tabs = [
        ("settings.tab.recording", "settings2.deferred"),
        ("settings2.tab.speech", "settings2.group.speechModels"),
        ("settings.tab.summary", "settings2.autoSummary"),
        ("settings2.tab.integrations", "settings2.export"),
        ("settings.tab.updates", "settings.autoUpdate"),
        ("settings.tab.general", "settings.theme"),
    ];
    for (tab, probe) in tabs {
        assert!(w.click_text(&t(tab)), "tab label {tab}");
        settle();
        assert!(shows(&t(probe)), "{tab} content ({probe}) shown");
        ok(&format!("settings_tab {tab}"));
    }

    // Controls inside the settings ScrollView (a scroll document surface) inside cards whose
    // border is an `.overlay(RoundedRectangle.strokeBorder)`: the click reaches the button.
    let dark = host.frame_of_text(&t("settings.theme.dark")).expect("theme segment label");
    assert_eq!(host.hit_target_at(Point::new(dark.mid_x(), dark.mid_y())).as_deref(), Some("button"), "segment hit target");
    assert!(w.click_text(&t("settings.theme.dark")), "theme segment label");
    settle();
    assert_eq!(ctx.theme.with(|th| th.theme), AppTheme::Dark, "theme segment click applied");
    ok("settings_theme_segment");

    assert!(w.click_text(&t("settings.tab.recording")));
    settle();
    let title = host.frame_of_text(&t("settings2.deferred")).expect("deferred-processing row");
    // The row's toggle: the button right of the title on the same row.
    let toggle = host
        .button_frames()
        .into_iter()
        .filter(|b| b.min_x() > title.max_x() && b.mid_y() > title.min_y() - 30.0 && b.mid_y() < title.max_y() + 30.0)
        .min_by(|a, b| (a.mid_y() - title.mid_y()).abs().total_cmp(&(b.mid_y() - title.mid_y()).abs()))
        .expect("deferred-processing toggle");
    let before = SettingsStore::deferred_processing_on();
    w.click(Point::new(toggle.mid_x(), toggle.mid_y()));
    settle();
    assert_eq!(SettingsStore::deferred_processing_on(), !before, "toggle click changed ember.deferredProcessing");
    w.click(Point::new(toggle.mid_x(), toggle.mid_y()));
    settle();
    assert_eq!(SettingsStore::deferred_processing_on(), before, "second click restored it");
    ok("settings_toggle");

    assert!(w.click_text(&t("nav.home")), "sidebar Home item");
    settle();
    assert_eq!(model.route.get(), AppRoute::Home);
    let shortcut = host.frame_of_text(&t("home.shortcut")).expect("home idle view shown");
    ok("home_nav");

    // `RecordButton` is icon-only: the 94-pt circle sits 20 pt above the shortcut caption.
    w.click(Point::new(shortcut.mid_x(), shortcut.min_y() - 20.0 - 47.0));
    assert!(pump_until(T, || model.is_recording_active()), "recording started");
    // The header badge and the footer both show the elapsed timecode (footer = last in paint
    // order); it must advance on screen by itself, sampled for 4 s.
    let start = Instant::now();
    let mut stale = 0;
    let mut samples = 0;
    while start.elapsed() < Duration::from_secs(4) {
        w.pump(0.25);
        samples += 1;
        if host.frames_of_text(&ember_platform::format::timecode(model.elapsed())).is_empty() {
            stale += 1;
        }
    }
    assert!(model.elapsed() >= 3.0, "engine elapsed advanced ({})", model.elapsed());
    assert!(stale <= 1, "timecode on screen lagged the model in {stale}/{samples} samples");
    assert!(host.frame_of_text(&t("recording.status")).is_some(), "recording header shown");
    ok("record_and_live_timecode");

    // The "Recording started" toast floats over the footer until it times out (as in the app).
    assert!(pump_until(T, || model.toast.get().is_none()), "start toast dismissed");
    settle();
    // Footer: [equalizer, stop (64 pt), timecode] spaced 24 pt, vertically centred.
    let tc = host.frames_of_text(&ember_platform::format::timecode(model.elapsed())).pop().expect("footer timecode");
    w.click(Point::new(tc.min_x() - 24.0 - 32.0, tc.mid_y()));
    assert!(journal.contains("rec.stop"), "the stop button stopped the recorder");
    assert!(pump_until(T, || !model.is_recording_active()), "recording stopped");
    settle();
    assert_eq!(model.route.get(), AppRoute::Home);
    assert!(host.frame_of_text(&t("home.shortcut")).is_some(), "home idle view back");
    pump_until(T, || model.processing_ids().is_empty());
    ok("stop");

    // The delete dialog appears from a state change; its buttons take the very next click.
    let meeting = model.meetings().into_iter().next().expect("the recorded meeting");
    let (cancel, delete) = (t("common.cancel"), t("common.delete"));
    for round in 0..3 {
        model.deleting.set(Some(meeting.clone()));
        assert!(pump_until(T, || host.frame_of_text(&cancel).is_some()), "dialog shown ({round})");
        let b = host.frames_of_text(&cancel).pop().unwrap();
        w.click(Point::new(b.mid_x(), b.mid_y()));
        assert!(model.deleting.get().is_none(), "Cancel closed the dialog ({round})");
        assert!(pump_until(T, || host.frame_of_text(&cancel).is_none()), "dialog gone ({round})");
    }
    model.deleting.set(Some(meeting.clone()));
    assert!(pump_until(T, || host.frame_of_text(&cancel).is_some()), "dialog shown for delete");
    let d = host.frames_of_text(&delete).pop().expect("Delete button");
    w.click(Point::new(d.mid_x(), d.mid_y()));
    assert!(pump_until(T, || model.meetings().iter().all(|m| m.id != meeting.id)), "Delete removed the meeting");
    ok("delete_dialog");

    assert_eq!(contained_panics(), panics, "no AppKit entry point panicked during the click-through");
    println!("\ntest result: ok. {passed} passed");
    drop(w);
    let _ = std::fs::remove_dir_all(&home);
}

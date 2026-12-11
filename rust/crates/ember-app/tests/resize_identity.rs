//! Live window resize of the real UI (`root_view`, onboarded shell with a meeting list in the
//! sidebar) in an offscreen, never-shown window: on the Home screen and on Settings, 30
//! `setFrame:display:` steps inside `viewWillStartLiveResize` / `viewDidEndLiveResize` must keep
//! every reconciler layer (container, content, mask) of every node, add no animation to any
//! layer — not even in the display pass that redraws re-wrapped text — and keep the plane root
//! layers at the view's bounds. Services are the flow-test doubles (no microphone, no prompts).

mod support;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ember_app::lifecycle;
use ember_app::model::AppRoute;
use ember_app::services::Services;
use ember_app::ui::root::{RootCtx, root_view};
use ember_core::Meeting;
use ember_core::settings::keys;
use ember_design::prelude::EmberFonts;
use ember_store::MeetingStore;
use ember_ui::guard::contained_panics;
use ember_ui::prelude::*;
use ember_ui::testing::{LayerIdentity, TestWindow, animated_layers, display_layers};
use objc2::MainThreadMarker;
use objc2_app_kit::NSView;
use objc2_core_foundation::CGRect;
use support::*;

const T: Duration = Duration::from_secs(10);
const SIZE: Size = Size { width: 1100.0, height: 720.0 };
/// Fewer rows than the lazy list's visible window + margins: no row is culled at any step, so a
/// resize keeps exactly the same mounted set.
const MEETINGS: usize = 10;

type Ids = HashMap<(u64, u64, u32), LayerIdentity>;

fn identities(h: &Host) -> Ids {
    h.layer_identities().into_iter().map(|i| ((i.surface, i.key, i.plane), i)).collect()
}

fn assert_roots_track_bounds(view: &NSView, step: &str) {
    let b = view.bounds();
    let layer = view.layer().expect("host view is layer-backed");
    assert_eq!(layer.bounds().size, b.size, "{step}: host layer bounds != view bounds");
    for sub in view.subviews().iter() {
        if sub.class().name().to_string_lossy() != "EmberUIPlaneView" {
            continue;
        }
        let root = sub.layer().expect("plane root layer");
        assert_eq!(sub.frame(), b, "{step}: plane view frame != host bounds");
        assert_eq!(root.frame(), CGRect { origin: b.origin, size: b.size }, "{step}: plane root layer frame != host bounds");
    }
}

fn assert_no_animations(view: &NSView, what: &str) {
    display_layers(view);
    let animated = animated_layers(view);
    assert!(animated.is_empty(), "{what}: animations on {animated:?}");
}

/// 30 live-resize steps from `SIZE` (shrinking and growing, never below the shell's minimum).
fn resize_keeps_layers(w: &TestWindow, host: &Host, screen: &str) {
    print!("test resize_keeps_layers {screen} ... ");
    w.pump(0.3);
    let view = host.ns_view();
    assert_no_animations(&view, &format!("{screen} before resizing"));
    let before = identities(host);
    assert!(before.len() > 50, "{screen}: layers mounted ({})", before.len());
    let sizes: Vec<Size> = (1..=30).map(|i| Size::new(SIZE.width - 5.0 * i as f64, SIZE.height - 3.0 * i as f64 + if i % 2 == 0 { 9.0 } else { 0.0 })).collect();
    let mut step = 0;
    w.live_resize(sizes, |size| {
        step += 1;
        let label = format!("{screen} resize step {step} to {size:?}");
        assert_eq!(host.root_frame().map(|r| r.size), Some(size), "{label}: laid out synchronously");
        assert_roots_track_bounds(&view, &label);
        assert_no_animations(&view, &label);
        let now = identities(host);
        let mut lost: Vec<_> = before.keys().filter(|k| !now.contains_key(k)).collect();
        let mut new: Vec<_> = now.keys().filter(|k| !before.contains_key(k)).collect();
        lost.sort();
        new.sort();
        assert!(lost.is_empty() && new.is_empty(), "{label}: mounted set changed (lost {lost:?}, new {new:?})");
        for (k, b) in &before {
            assert_eq!(now[k], *b, "{label}: layer of node {k:?} re-created");
        }
    });
    w.pump(0.1);
    assert_no_animations(&view, &format!("{screen} after the live resize"));
    // Back to the original size for the next screen.
    w.live_resize([SIZE], |_| {});
    w.pump(0.1);
    println!("ok");
}

fn main() {
    let home = isolate("resize_identity");
    let mtm = MainThreadMarker::new().expect("main thread");
    let prefs = ember_core::prefs::standard();
    prefs.set_string(keys::LANGUAGE, "en");
    prefs.set_bool(keys::ONBOARDED, true);
    prefs.set_bool(keys::LIVE_OVERLAY, false);
    prefs.set_string(keys::EXPORT_FOLDER, &home.join("export").to_string_lossy());
    let _ = EmberFonts::register();

    let journal = Journal::default();
    let rec = SyntheticRecorder::new(journal.clone(), home.join("rec"), tone(3.0), tone(3.0), 1.0);
    let mut store = MeetingStore::open_at(&home.join("resize_identity.sqlite"));
    let titles: Vec<String> = (0..MEETINGS).map(|i| format!("Sync {i}: roadmap review with the platform team")).collect();
    for (i, t) in titles.iter().enumerate() {
        let mut m = Meeting::new(t);
        m.duration_seconds = Some(600.0 + 60.0 * i as f64);
        store.upsert(&m);
    }
    let services = Services {
        store,
        recorder: rec,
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
    let w = TestWindow::new(&host, SIZE);
    let panics = contained_panics();
    assert!(pump_until(T, || model.meetings().len() == MEETINGS), "meetings loaded");
    w.pump(0.3);
    assert_eq!(model.route.get(), AppRoute::Home);
    // Rows read "HH:MM — title".
    let listed = host.texts().iter().filter(|(s, _)| titles.iter().any(|t| s.ends_with(t.as_str()))).count();
    assert_eq!(listed, MEETINGS, "the sidebar lists every meeting");

    resize_keeps_layers(&w, &host, "home");

    assert!(w.click_text(&t("nav.settings")), "sidebar Settings item");
    w.pump(0.3);
    assert_eq!(model.route.get(), AppRoute::Settings);
    resize_keeps_layers(&w, &host, "settings");

    assert_eq!(contained_panics(), panics, "no AppKit entry point panicked");
    println!("\ntest result: ok. 2 passed");
    drop(w);
    let _ = std::fs::remove_dir_all(&home);
}

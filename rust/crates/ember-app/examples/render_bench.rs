//! Render benchmark: the real shell (`root_view`) in an offscreen, never-shown 1328×901 window
//! over a copy of a realistic store, driven like a user (clicks through `hitTest:`), timing every
//! host render by phase (`ember_ui::host::RenderStats`). Prompt-free service doubles; isolated
//! home and defaults. Never opens menus, never activates anything.
//!
//! `EMBER_BENCH_DB=<copy of ember.sqlite> cargo run --release -p ember-app --example render_bench`
//! (default DB: /Users/kslff/ember-rs-lab/CrashFix/bench/ember.sqlite — a copy, opened read-write).

#[path = "../tests/support/mod.rs"]
mod support;

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ember_app::lifecycle;
use ember_app::model::AppRoute;
use ember_app::services::Services;
use ember_app::ui::root::{RootCtx, root_view};
use ember_core::settings::keys;
use ember_design::prelude::EmberFonts;
use ember_store::MeetingStore;
use ember_ui::host::{record_render_stats, take_render_stats, RenderStats};
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;
use objc2::MainThreadMarker;
use support::*;

const RUNS: usize = 12;

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(qos: u32, relative_priority: i32) -> i32;
}
/// `QOS_CLASS_USER_INTERACTIVE`: a foreground app's main thread runs at it (P-cores); this
/// accessory-less test process would otherwise start on efficiency cores and read 2–3× slower.
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

#[derive(Default, Clone, Copy)]
struct Sample {
    wall: Duration,
    /// The click / state change itself (hit test, action, model work).
    action: Duration,
    /// Flushes minus the host renders: after-render (lifecycle) callbacks and scheduling.
    callbacks: Duration,
    renders: usize,
    phases: RenderStats,
}

fn add(a: &mut RenderStats, b: &RenderStats) {
    a.build += b.build;
    a.layout += b.layout;
    a.reconcile += b.reconcile;
    a.commit += b.commit;
    a.finish += b.finish;
    a.accessibility += b.accessibility;
    a.total += b.total;
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Renders everything an action invalidated, synchronously, until settled (lifecycle callbacks may
/// invalidate again), and returns the main-thread time of those renders.
fn settle_timed(w: &TestWindow, action: &dyn Fn()) -> Sample {
    take_render_stats();
    let t = Instant::now();
    action();
    let action_t = t.elapsed();
    for _ in 0..4 {
        render_now();
    }
    let wall = t.elapsed();
    w.pump(0.02);
    let log = take_render_stats();
    let mut s = Sample { wall, action: action_t, renders: log.len(), ..Sample::default() };
    for r in &log {
        add(&mut s.phases, r);
    }
    s.callbacks = wall.saturating_sub(action_t).saturating_sub(s.phases.total);
    s
}

fn report(name: &str, samples: &mut [Sample]) {
    samples.sort_by_key(|s| s.wall);
    let m = samples[samples.len() / 2];
    let worst = samples[samples.len() - 1];
    let p = m.phases;
    // Median and best of RUNS: the best is the least disturbed by other processes on the machine.
    println!(
        "{name:<28} median {:>7.2} ms (min {:>6.2}, worst {:>7.2})  action {:>6.2}  callbacks {:>6.2}  renders {}  build {:>5.2}  layout {:>6.2}  reconcile {:>6.2}  commit {:>6.2}  finish {:>5.2}  ax {:>5.2}",
        ms(m.wall),
        ms(samples[0].wall),
        ms(worst.wall),
        ms(m.action),
        ms(m.callbacks),
        m.renders,
        ms(p.build),
        ms(p.layout),
        ms(p.reconcile),
        ms(p.commit),
        ms(p.finish),
        ms(p.accessibility),
    );
    if worst.wall > m.wall * 2 {
        let w = worst.phases;
        println!(
            "{:<28}   worst run: action {:.2}  callbacks {:.2}  renders {}  layout {:.2}  reconcile {:.2}  commit {:.2}",
            "",
            ms(worst.action),
            ms(worst.callbacks),
            worst.renders,
            ms(w.layout),
            ms(w.reconcile),
            ms(w.commit)
        );
    }
}

/// `NSScrollView`s under `v` in subview order (the sidebar list comes first).
fn scroll_views(v: &objc2_app_kit::NSView) -> Vec<objc2::rc::Retained<objc2_app_kit::NSScrollView>> {
    let mut out = Vec::new();
    for s in v.subviews().iter() {
        if let Ok(sv) = s.clone().downcast::<objc2_app_kit::NSScrollView>() {
            out.push(sv);
        } else {
            out.extend(scroll_views(&s));
        }
    }
    out
}

/// `NSTextField`s under `v` (document views included).
fn text_fields(v: &objc2_app_kit::NSView) -> Vec<objc2::rc::Retained<objc2_app_kit::NSTextField>> {
    let mut out = Vec::new();
    for s in v.subviews().iter() {
        if let Ok(f) = s.clone().downcast::<objc2_app_kit::NSTextField>() {
            out.push(f);
        } else {
            out.extend(text_fields(&s));
        }
    }
    out
}

fn main() {
    // SAFETY: plain libpthread call on the current thread.
    unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
    let home = isolate("render_bench");
    let mtm = MainThreadMarker::new().expect("main thread");
    let prefs = ember_core::prefs::standard();
    prefs.set_string(keys::LANGUAGE, "ru");
    prefs.set_bool(keys::ONBOARDED, true);
    prefs.set_bool(keys::LIVE_OVERLAY, false);
    let _ = EmberFonts::register();

    let src = std::env::var_os("EMBER_BENCH_DB").map(std::path::PathBuf::from).unwrap_or_else(|| "/Users/kslff/ember-rs-lab/CrashFix/bench/ember.sqlite".into());
    let db = home.join("bench.sqlite");
    std::fs::copy(&src, &db).expect("copy the benchmark store");
    let journal = Journal::default();
    let services = Services {
        store: MeetingStore::open_at(&db),
        recorder: SyntheticRecorder::new(journal.clone(), home.join("rec"), tone(1.0), tone(1.0), 1.0),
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
    println!("store: {} meetings", model.meetings().len());

    let rc = RootCtx::new(&ctx);
    let host = Host::new(move || root_view(&rc));
    let w = TestWindow::new(&host, Size::new(1328.0, 901.0));
    w.pump(0.5);
    record_render_stats(true);
    // `EMBER_BENCH_LOOP=<secs>`: re-render the Home screen in a loop (profile with `sample`);
    // with `EMBER_BENCH_LOOP_MEETING=<id>` that meeting's details instead, with
    // `EMBER_BENCH_LOOP_TAB=<tab title key>` that Settings tab.
    if let Some(secs) = std::env::var("EMBER_BENCH_LOOP").ok().and_then(|s| s.parse::<f64>().ok()) {
        if let Ok(id) = std::env::var("EMBER_BENCH_LOOP_MEETING") {
            model.selected_meeting_id.set(Some(id));
            model.route.set(AppRoute::Meetings);
            w.pump(0.5);
        }
        if let Ok(tab) = std::env::var("EMBER_BENCH_LOOP_TAB") {
            model.route.set(AppRoute::Settings);
            w.pump(0.5);
            assert!(w.click_text(&t(&tab)), "tab {tab}");
            w.pump(0.5);
        }
        println!("looping idle renders for {secs} s (pid {})", std::process::id());
        let t = Instant::now();
        let mut n = 0;
        while t.elapsed().as_secs_f64() < secs {
            invalidate();
            render_now();
            n += 1;
        }
        println!("{n} renders, {:.2} ms each", t.elapsed().as_secs_f64() * 1000.0 / n as f64);
        return;
    }
    // `EMBER_BENCH_FIRST_TAB=<title key>`: Settings, wait 4 s (attach `sample`), then the first
    // visit of that tab, timed.
    if let Ok(tab) = std::env::var("EMBER_BENCH_FIRST_TAB") {
        model.route.set(AppRoute::Settings);
        w.pump(4.0);
        let t0 = Instant::now();
        assert!(w.click_text(&t(&tab)), "tab {tab}");
        render_now();
        println!("first visit of {tab}: {:.2} ms; renders {:?}", ms(t0.elapsed()), take_render_stats());
        w.pump(1.0);
        return;
    }

    let click = |text: String| {
        let w = &w;
        move || {
            assert!(w.click_text(&text), "click target {text:?}");
        }
    };
    // `SettingsTab::ALL` order (keys of the sidebar tab titles).
    let tabs = ["settings.tab.general", "settings.tab.recording", "settings2.tab.speech", "settings.tab.summary", "settings2.tab.integrations", "settings.tab.updates"];
    let first = model.meetings().first().map(|m| m.id.clone());

    let mut results: Vec<(String, Vec<Sample>)> = Vec::new();
    let mut run = |name: &str, setup: &dyn Fn(), action: &dyn Fn()| {
        let mut v = Vec::new();
        for _ in 0..RUNS {
            setup();
            render_now();
            w.pump(0.02);
            v.push(settle_timed(&w, action));
        }
        results.push((name.to_string(), v));
    };

    let m1 = model.clone();
    let to_home = move || m1.route.set(AppRoute::Home);
    let m2 = model.clone();
    let to_settings = move || m2.route.set(AppRoute::Settings);
    run("idle re-render (invalidate)", &|| {}, &invalidate);
    run("Home → Settings (click)", &to_home, &click(t("nav.settings")));
    run("Settings → Home (click)", &to_settings, &click(t("nav.home")));
    for (i, tab) in tabs.iter().enumerate() {
        let from = t(tabs[(i + tabs.len() - 1) % tabs.len()]);
        let c = click(from);
        let to_settings = to_settings.clone();
        run(&format!("tab → {}", tab.rsplit('.').next().unwrap_or(tab)), &move || {
            to_settings();
            render_now();
            c();
            render_now();
        }, &click(t(tab)));
    }
    if let Some(id) = first {
        let m3 = model.clone();
        let open = move || {
            m3.selected_meeting_id.set(Some(id.clone()));
            m3.route.set(AppRoute::Meetings);
        };
        run("Home → meeting", &to_home, &open);
        run("meeting → Home", &open, &to_home);
    }
    // The longest transcript (lazy rows) and its idle re-render.
    let longest = std::env::var("EMBER_BENCH_MEETING").ok().or_else(|| model.meetings().first().map(|m| m.id.clone()));
    if let Some(id) = longest {
        let m4 = model.clone();
        let open = move || {
            m4.selected_meeting_id.set(Some(id.clone()));
            m4.route.set(AppRoute::Meetings);
        };
        run("Home → long meeting", &to_home, &open);
        run("long meeting idle re-render", &open, &invalidate);
    }
    // Scrolling: every 40-pt step of the sidebar list and of the transcript, incl. the re-layout
    // a step may trigger (lazy rows) — one frame's main-thread work.
    let scrolls = scroll_views(&host.ns_view());
    for (label, sv) in [("sidebar", scrolls.first().cloned()), ("transcript", scrolls.iter().max_by(|a, b| a.frame().origin.x.total_cmp(&b.frame().origin.x)).cloned())] {
        let Some(sv) = sv else { continue };
        let y = std::cell::Cell::new(0.0);
        let step = move || {
            let clip = sv.contentView();
            let doc_h = sv.documentView().map(|d| d.frame().size.height).unwrap_or(0.0);
            let max = (doc_h - clip.bounds().size.height).max(0.0);
            let ny = if y.get() + 40.0 > max { 0.0 } else { y.get() + 40.0 };
            y.set(ny);
            clip.scrollToPoint(objc2_foundation::NSPoint::new(0.0, ny));
            sv.reflectScrolledClipView(&clip);
        };
        let mut v = Vec::new();
        for _ in 0..(RUNS * 6) {
            v.push(settle_timed(&w, &step));
        }
        results.push((format!("scroll step: {label}"), v));
    }
    // Typing in the sidebar search field (each keystroke filters the list).
    if let Some(field) = text_fields(&host.ns_view()).into_iter().next() {
        let n = std::cell::Cell::new(0usize);
        let word = "встреча";
        let type_key = move || {
            let k = n.get() % (word.chars().count() + 1);
            n.set(n.get() + 1);
            let s: String = word.chars().take(k).collect();
            field.setStringValue(&objc2_foundation::NSString::from_str(&s));
            // SAFETY: AppKit's notification name constant.
            let name = unsafe { objc2_app_kit::NSControlTextDidChangeNotification };
            unsafe { objc2_foundation::NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(&field)) };
        };
        let m5 = model.clone();
        let mut v = Vec::new();
        m5.route.set(AppRoute::Home);
        render_now();
        for _ in 0..(RUNS * 4) {
            v.push(settle_timed(&w, &type_key));
        }
        results.push(("search keystroke".to_string(), v));
    }
    record_render_stats(false);
    println!("\n{RUNS} runs per action, 1328×901, main-thread render time (ms):");
    for (name, mut v) in results {
        report(&name, &mut v);
    }
    drop(w);
    let _ = std::fs::remove_dir_all(&home);
}

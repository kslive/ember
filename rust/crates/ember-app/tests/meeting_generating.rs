//! The meeting's summary pane while the summary is being generated, end to end with the REAL
//! AppModel pipeline and root view (test-double services, a gated fake summarizer), in an
//! offscreen test window ordered in off-screen (never key, never on a display).
//!
//! Flow: record → stop (Swift: route back to Home) → open the new meeting from the sidebar
//! selection → stage "transcribe 1/2" while the ASR gate is closed → stage "summarize 2/2" while
//! the summarizer gate is closed → summary ready. Checks, like MeetingDetailsView.swift:
//! * while processing the pane shows the processing state (stage title, "step N of M", dots), not
//!   the editor, and the `Spinner` keeps rotating: its layer carries a repeating rotation
//!   animation AND its presentation transform actually changes between samples (a 0→360°
//!   `transform` interpolation would be a visual no-op);
//! * the step change re-keys the step block (spring transition);
//! * once ready: the skeleton's shimmer sweeps (repeating 1.3 s, band position changes) while the
//!   editor settles, and the summary label's sparkle `softPulse` pulses (repeating scale + opacity
//!   whose presentation values change).

mod support;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ember_app::lifecycle;
use ember_app::model::AppRoute;
use ember_app::services::Services;
use ember_app::ui::root::{root_view, RootCtx};
use ember_core::settings::keys;
use ember_core::{AppLanguage, ProcessingProgress, ProcessingStage, TranscriptSource};
use ember_design::prelude::EmberFonts;
use ember_store::MeetingStore;
use ember_ui::prelude::*;
use ember_ui::testing::{layer_tree, TestWindow};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::NSView;
use objc2_foundation::NSString;
use support::*;

const T: Duration = Duration::from_secs(10);
const SIZE: Size = Size { width: 1100.0, height: 720.0 };

/// One repeating animation found on the layer tree.
#[derive(Debug, Clone)]
#[allow(dead_code)] // `key_path` / `duration` are printed via Debug.
struct Repeating {
    layer: usize,
    key_path: String,
    duration: f64,
}

fn repeating_animations(view: &NSView) -> Vec<Repeating> {
    let mut out = Vec::new();
    for l in layer_tree(view) {
        let Some(keys) = l.animationKeys() else { continue };
        for k in keys.iter() {
            // SAFETY: CALayer/CAAnimation getters on the main thread.
            unsafe {
                let Some(a) = l.animationForKey(&k) else { continue };
                let a: &AnyObject = &a;
                let repeat: f32 = objc2::msg_send![a, repeatCount];
                if repeat < 1.0e6 {
                    continue;
                }
                let responds: bool = objc2::msg_send![a, respondsToSelector: objc2::sel!(keyPath)];
                let key_path = if responds {
                    let p: Option<Retained<NSString>> = objc2::msg_send![a, keyPath];
                    p.map(|p| p.to_string()).unwrap_or_default()
                } else {
                    k.to_string()
                };
                let duration: f64 = objc2::msg_send![a, duration];
                out.push(Repeating { layer: Retained::as_ptr(&l) as usize, key_path, duration });
            }
        }
    }
    out
}

/// (transform m11, m12, m41, m42, opacity, position x, y) of the presentation layer of `layer_ptr`.
fn presentation(view: &NSView, layer_ptr: usize) -> Option<[f64; 7]> {
    let l = layer_tree(view).into_iter().find(|l| Retained::as_ptr(l) as usize == layer_ptr)?;
    // SAFETY: main-thread read of the presentation copy.
    let p = unsafe { l.presentationLayer() }.unwrap_or(l);
    let t = p.transform();
    let pos = p.position();
    Some([t.m11, t.m12, t.m41, t.m42, p.opacity() as f64, pos.x, pos.y])
}

/// Samples `layer_ptr`'s presentation values every 70 ms for ~0.7 s: how many distinct samples.
fn distinct_samples(w: &TestWindow, view: &NSView, layer_ptr: usize) -> usize {
    distinct_samples_n(w, view, layer_ptr, 10)
}

fn distinct_samples_n(w: &TestWindow, view: &NSView, layer_ptr: usize, samples: usize) -> usize {
    let mut seen: Vec<[f64; 7]> = Vec::new();
    for _ in 0..samples {
        w.pump(0.07);
        if let Some(v) = presentation(view, layer_ptr)
            && !seen.iter().any(|s| s.iter().zip(v.iter()).all(|(a, b)| (a - b).abs() < 1e-3))
        {
            seen.push(v);
        }
    }
    seen.len()
}

fn check(failures: &mut Vec<String>, name: &str, ok: bool) {
    println!("{} {name}", if ok { "ok  " } else { "FAIL" });
    if !ok {
        failures.push(name.to_string());
    }
}

fn main() {
    let home = isolate("meeting_generating");
    let mtm = MainThreadMarker::new().expect("main thread");
    let prefs = ember_core::prefs::standard();
    prefs.set_string(keys::LANGUAGE, "ru");
    prefs.set_bool(keys::ONBOARDED, true);
    prefs.set_bool(keys::LIVE_OVERLAY, false);
    prefs.set_string(keys::EXPORT_FOLDER, &home.join("export").to_string_lossy());
    let _ = EmberFonts::register();

    let journal = Journal::default();
    let rec = SyntheticRecorder::new(journal.clone(), home.join("rec"), tone(3.0), tone(3.0), 1.0);
    let asr = FakeAsr::new(journal.clone());
    asr.final_text.lock().unwrap().insert(TranscriptSource::Mic, "Наблюдаем за поведением участников на встрече.".into());
    let sum = FakeSummary::new(journal.clone());
    let services = Services {
        store: MeetingStore::open_at(&home.join("meeting_generating.sqlite")),
        recorder: rec.clone(),
        asr: asr.clone(),
        summary: sum.clone(),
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
    w.window().setFrameOrigin(objc2_foundation::NSPoint::new(-30000.0, -30000.0));
    w.window().orderBack(None);
    let view = host.ns_view();
    let mut failures = Vec::new();

    // Record a few seconds, then stop with both gates closed (model load + generation pending).
    model.start_recording(false);
    assert!(pump_until(T, || model.is_recording_active()), "recording");
    w.pump(1.2);
    asr.gate.close();
    sum.gate.close();
    model.stop_recording(AppLanguage::Ru, false);
    let id = model.meetings().first().expect("meeting").id.clone();
    check(&mut failures, "stop routes Home (Swift stopRecording)", model.route.get() == AppRoute::Home);
    // The user opens the meeting from the sidebar.
    model.selected_meeting_id.set(Some(id.clone()));
    model.route.set(AppRoute::Meetings);
    assert!(pump_until(T, || model.processing_stage(&id).is_some_and(|p| p.stage == ProcessingStage::Transcribe)));
    w.pump(0.4);

    let has = |s: &str| host.texts().iter().any(|(x, _)| x == s);
    let step1 = t("processing.step").replace("{n}", "1").replace("{t}", "2").to_uppercase();
    check(&mut failures, &format!("transcribe stage title shown ({})", t("processing.stage.transcribe")), has(&t("processing.stage.transcribe")));
    check(&mut failures, &format!("step line shown ({step1})"), has(&step1));
    check(&mut failures, "editor/summary label not shown while processing", !has(&t("meeting.summary").to_uppercase()));
    let reps = repeating_animations(&view);
    println!("     repeating animations (transcribe): {reps:?}");
    let spinner = reps.iter().find(|r| (r.duration - 0.8).abs() < 0.01).cloned();
    check(&mut failures, "spinner: repeating 0.8 s animation present", spinner.is_some());
    if let Some(s) = &spinner {
        let n = distinct_samples(&w, &view, s.layer);
        println!("     spinner presentation: {n} distinct samples of 10 over 0.7 s");
        check(&mut failures, "spinner visibly rotates (presentation transform changes)", n >= 5);
    }

    // Transcription done → summarize 2/2 (model load + generation).
    asr.gate.release();
    assert!(pump_until(T, || model.processing_stage(&id) == Some(ProcessingProgress { stage: ProcessingStage::Summarize, step: 2, total: 2 })));
    w.pump(0.6);
    let step2 = t("processing.step").replace("{n}", "2").replace("{t}", "2").to_uppercase();
    check(&mut failures, &format!("summarize stage title shown ({})", t("processing.stage.summarize")), has(&t("processing.stage.summarize")));
    check(&mut failures, &format!("step line advanced ({step2})"), has(&step2));
    let reps = repeating_animations(&view);
    println!("     repeating animations (summarize): {reps:?}");
    let spinner = reps.iter().find(|r| (r.duration - 0.8).abs() < 0.01).cloned();
    check(&mut failures, "spinner still repeating during generation", spinner.is_some());
    if let Some(s) = &spinner {
        let n = distinct_samples(&w, &view, s.layer);
        println!("     spinner presentation: {n} distinct samples of 10 over 0.7 s");
        check(&mut failures, "spinner visibly rotates during generation", n >= 5);
    }

    // Generation finishes → ready state with the pulsing sparkle.
    sum.gate.release();
    assert!(pump_until(T, || model.processing_ids().is_empty()));
    assert!(pump_until(T, || model.summary(&id).is_some()));
    // The skeleton covers the editor for its settle window (≥ 550 ms): its shimmer must sweep.
    w.pump(0.08);
    let reps = repeating_animations(&view);
    let shimmer = reps.iter().find(|r| (r.duration - 1.3).abs() < 0.01).cloned();
    println!("     repeating animations (skeleton): {reps:?}");
    check(&mut failures, "skeleton shimmer: repeating 1.3 s animation present", shimmer.is_some());
    if let Some(s) = &shimmer {
        let n = distinct_samples_n(&w, &view, s.layer, 5);
        println!("     shimmer band presentation: {n} distinct samples of 5 over 0.35 s");
        check(&mut failures, "skeleton shimmer visibly sweeps", n >= 4);
    }
    w.pump(1.0);
    check(&mut failures, "summary label shown once ready", has(&t("meeting.summary").to_uppercase()));
    let reps = repeating_animations(&view);
    println!("     repeating animations (ready): {reps:?}");
    let pulse = reps.iter().find(|r| (r.duration - 1.5).abs() < 0.01).cloned();
    check(&mut failures, "sparkle softPulse: repeating 1.5 s animation present", pulse.is_some());
    if let Some(s) = &pulse {
        let n = distinct_samples(&w, &view, s.layer);
        println!("     sparkle presentation: {n} distinct samples of 10 over 0.7 s");
        check(&mut failures, "sparkle visibly pulses", n >= 4);
    }

    w.window().orderOut(None);
    if failures.is_empty() {
        println!("meeting_generating: all checks passed");
    } else {
        eprintln!("meeting_generating: {} failed: {failures:?}", failures.len());
        std::process::exit(1);
    }
}

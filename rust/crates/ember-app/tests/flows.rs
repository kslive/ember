//! AppModel flow tests (specs/04 behavioral checklist): state transitions, deferred queue incl.
//! interruption, phantom discard, auto-start gating, quit drain — plus the app-level parts of
//! `native/Tests/MainFlowTests.swift` (ProcessingStageTests, SageIntegrationTests).
//!
//! Runs on the real main thread (harness = false): the model's tasks hop through the GCD main
//! queue exactly as in the app. Home and defaults are redirected to a scratch dir.

mod support;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use ember_app::lifecycle::{self, TerminateReply};
use ember_app::model::{AppModel, AppRoute, MenuBarState};
use ember_app::services::{RecorderApi, Services};
use ember_audio::CallEvent;
use ember_core::settings::keys;
use ember_core::{
    AppLanguage, LocalizedStrings, Meeting, ProcessingProgress, ProcessingStage, RecordingStatus, ToastTone, TranscriptSegment,
    TranscriptSource,
};
use ember_store::MeetingStore;
use support::*;

const T: Duration = Duration::from_secs(10);

struct Rig {
    model: Rc<AppModel>,
    journal: Journal,
    rec: Arc<SyntheticRecorder>,
    asr: Arc<FakeAsr>,
    sum: Arc<FakeSummary>,
    calls: Arc<FakeCallDetect>,
    platform: Arc<FakePlatform>,
    rec_dir: PathBuf,
}

fn prefs() -> Arc<dyn ember_core::prefs::PrefsBackend> {
    ember_core::prefs::standard()
}

fn reset_prefs(home: &std::path::Path) {
    let p = prefs();
    for k in [keys::DEFERRED_PROCESSING, keys::AUTO_SUMMARY, keys::NOTIFY_ON_START, keys::CALENDAR_TITLES, keys::LIVE_OVERLAY] {
        p.remove(k);
    }
    p.set_string(keys::LANGUAGE, "en");
    p.set_string(keys::EXPORT_FOLDER, &home.join("export").to_string_lossy());
}

fn rig(home: &std::path::Path, name: &str) -> Rig {
    rig_with_store(home, name, |_| {})
}

fn rig_with_store(home: &std::path::Path, name: &str, prepare: impl FnOnce(&mut MeetingStore)) -> Rig {
    reset_prefs(home);
    let journal = Journal::default();
    let rec_dir = home.join("rec").join(name);
    let rec = SyntheticRecorder::new(journal.clone(), rec_dir.clone(), tone(3.0), tone(3.0), 1.0);
    let asr = FakeAsr::new(journal.clone());
    asr.final_text.lock().unwrap().insert(TranscriptSource::Mic, "это финальный текст первого канала гораздо длиннее".into());
    asr.final_text.lock().unwrap().insert(TranscriptSource::System, "а это второй канал собеседника".into());
    let sum = FakeSummary::new(journal.clone());
    let calls = FakeCallDetect::new(journal.clone());
    let platform = FakePlatform::new(journal.clone());
    let mut store = MeetingStore::open_at(&home.join(format!("{name}.sqlite")));
    prepare(&mut store);
    let services = Services {
        store,
        recorder: rec.clone(),
        asr: asr.clone(),
        summary: sum.clone(),
        call_detect: calls.clone(),
        live_context: Arc::new(FakeLiveContext { journal: journal.clone() }),
        platform: platform.clone(),
    };
    let model = AppModel::new(services);
    Rig { model, journal, rec, asr, sum, calls, platform, rec_dir }
}

fn toast_text(m: &AppModel) -> Option<(String, ToastTone)> {
    m.toast.get().map(|t| (t.text, t.tone))
}

fn tr(key: &str) -> String {
    LocalizedStrings::current(key)
}

fn wait_recording(r: &Rig) {
    assert!(pump_until(T, || r.model.is_recording_active() && r.journal.entries().iter().any(|e| e.starts_with("asr.live_loop"))));
}

fn wait_idle(r: &Rig) {
    assert!(pump_until(T, || r.model.processing_ids().is_empty() && ember_app::model::runtime::pending_tasks() <= 1));
}

fn spill_files(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains("16k")).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------

fn startup_sequence(home: &std::path::Path) {
    prefs().remove("ember.purgedDemo");
    prefs().remove("ember.launchAtLoginDefaulted");
    let r = rig_with_store(home, "startup", |s| {
        let mut demo = Meeting::new("demo");
        demo.id = "demo-1".into();
        s.upsert(&demo);
        s.upsert(&Meeting::new("real"));
    });
    let j = r.journal.entries();
    let pos = |s: &str| j.iter().position(|e| e == s).unwrap_or_else(|| panic!("missing {s}: {j:?}"));
    // AM:114-116 order: callDetect.start → purgeRecordings → notification authorization.
    assert!(pos("calldetect.start") < pos("rec.purge") && pos("rec.purge") < pos("notify.request_auth"));
    assert_eq!(prefs().bool("ember.purgedDemo"), Some(true));
    assert_eq!(r.model.meetings().len(), 1, "demo meetings purged once");
    assert_eq!(prefs().bool("ember.launchAtLoginDefaulted"), Some(true));
    let registers = ember_platform::flavor::identity().register_login_item_on_first_launch;
    assert_eq!(r.journal.contains("login_item true"), registers, "login item default follows the flavor rule");
    assert!(!r.journal.contains("calendar.request"), "calendar titles off → no re-request");
    drop(r);
    // Second launch: one-shots are not repeated.
    let r2 = rig_with_store(home, "startup", |s| {
        let mut demo = Meeting::new("demo again");
        demo.id = "demo-2".into();
        s.upsert(&demo);
    });
    assert_eq!(r2.model.meetings().len(), 2, "demo purge runs only once");
    assert!(!r2.journal.contains("login_item true"));
    assert_eq!(r2.model.route.get(), AppRoute::Home);
    assert_eq!(r2.model.menu_bar_state(false), MenuBarState::NotOnboarded);
    assert_eq!(r2.model.menu_bar_state(true), MenuBarState::Idle);
    assert_eq!(r2.model.menu_bar_symbol(), "waveform");
}

fn start_failures(home: &std::path::Path) {
    let r = rig(home, "startfail");
    r.rec.mic_permission.store(false, Ordering::SeqCst);
    r.model.start_recording(false);
    r.model.start_recording(false); // guarded by isStarting
    assert!(pump_until(T, || toast_text(&r.model).is_some()));
    assert_eq!(toast_text(&r.model), Some((tr("toast.micDenied"), ToastTone::Error)));
    assert_eq!(r.journal.count("rec.mic_permission"), 1, "second start ignored while starting");
    assert!(!r.model.is_recording_active());

    r.rec.mic_permission.store(true, Ordering::SeqCst);
    r.rec.fail_start.store(true, Ordering::SeqCst);
    r.model.route.set(AppRoute::Settings);
    r.model.start_recording(false);
    assert_eq!(r.model.route.get(), AppRoute::Home, "start routes home synchronously");
    assert!(pump_until(T, || toast_text(&r.model).map(|t| t.0) == Some(tr("toast.recFailed"))));
    assert!(!r.model.is_recording_active());
    assert!(r.platform.notifications().is_empty());
    // Toast auto-dismisses after 2.6 s.
    assert!(pump_until(Duration::from_secs(4), || r.model.toast.get().is_none()));
}

fn manual_pipeline(home: &std::path::Path) {
    let r = rig(home, "manual");
    *r.asr.live_rows.lock().unwrap() = vec![TranscriptSegment::new("", "живой текст", 0.0, 1.0, TranscriptSource::Mic)];
    r.model.start_recording(false);
    wait_recording(&r);
    let started = SystemTime::now();
    assert_eq!(toast_text(&r.model), Some((tr("toast.recReminder"), ToastTone::Warn)), "notifyOnStart default → reminder");
    assert!(pump_until(T, || r.platform.notifications().iter().any(|n| n.ends_with("Recording started"))));
    assert!(matches!(r.model.menu_bar_state(true), MenuBarState::Recording { paused: false }));
    assert_eq!(r.model.menu_bar_symbol(), "waveform.circle.fill");
    assert!(pump_until(T, || !r.model.live_segments.get().is_empty()));

    r.asr.gate.close();
    r.sum.gate.close();
    pump_for(Duration::from_millis(1200));
    let before_stop = SystemTime::now();
    r.model.stop_recording(AppLanguage::En, false);
    // Synchronous part of stopRecording.
    assert!(r.model.live_segments.get().is_empty());
    let meetings = r.model.meetings();
    assert_eq!(meetings.len(), 1);
    let m = meetings[0].clone();
    assert_eq!(m.title, "New recording");
    assert!(m.created_at <= started, "createdAt = START time");
    assert!(m.updated_at >= before_stop, "updatedAt = stop time (Meeting init default Date())");
    assert!(r.model.is_processing(&m.id));
    assert_eq!(toast_text(&r.model), Some((tr("toast.recStopped"), ToastTone::Info)));
    assert!(!r.model.is_recording_active());

    // Stage transcribe 1/2 with the live transcript saved instantly.
    assert!(pump_until(T, || r.journal.contains(&format!("asr.final Mic {}", m.id))));
    assert_eq!(r.model.processing_stage(&m.id), Some(ProcessingProgress { stage: ProcessingStage::Transcribe, step: 1, total: 2 }));
    assert_eq!(r.model.transcript(&m.id).iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["живой текст"]);
    assert!(r.journal.position("asr.live_loop_end").unwrap() < r.journal.position(&format!("asr.final Mic {}", m.id)).unwrap(),
        "final pass waits for the live loop to unwind");
    r.asr.gate.release();

    assert!(pump_until(T, || r.journal.entries().iter().any(|e| e.starts_with("sum.summarize"))));
    assert_eq!(r.model.processing_stage(&m.id), Some(ProcessingProgress { stage: ProcessingStage::Summarize, step: 2, total: 2 }));
    let finals: Vec<String> = r.model.transcript(&m.id).into_iter().map(|s| s.text).collect();
    assert_eq!(finals.len(), 2, "longer re-pass replaces live text: {finals:?}");
    r.sum.gate.release();

    wait_idle(&r);
    let m2 = r.model.meeting(&m.id).unwrap();
    assert_eq!(m2.title, "Квартальный план", "AI title rename");
    assert_eq!(m2.template_id, "standard", "template pinned");
    let summary = r.model.summary(&m.id).unwrap();
    assert!(summary.markdown.starts_with("# Квартальный план") && summary.edited_at.is_none());
    let export = r.model.exported_summary_url(&m2).unwrap();
    let body = std::fs::read_to_string(&export).expect("exported markdown");
    assert!(body.starts_with("---\ndate: ") && body.contains("tags: [meeting]") && body.contains("# Квартальный план"));
    assert_eq!(toast_text(&r.model), Some((tr("toast.summaryReady"), ToastTone::Good)));
    assert!(r.platform.notifications().iter().any(|n| n.ends_with("Summary ready")));
    let j = r.journal.entries();
    let p = |s: &str| j.iter().rposition(|e| e == s).unwrap_or_else(|| panic!("missing {s}"));
    assert!(p("asr.clear_abort") < j.iter().position(|e| e.starts_with("asr.final Mic")).unwrap());
    assert!(p("sum.unload") > j.iter().position(|e| e.starts_with("sum.summarize")).unwrap(), "MLX freed right after");
    assert!(p("asr.unload") > p("sum.unload") || j.iter().filter(|e| *e == "asr.unload").count() >= 2);
    assert!(spill_files(&r.rec_dir).is_empty() && std::fs::read_dir(&r.rec_dir).map(|d| d.count()).unwrap_or(0) == 0,
        "capture files deleted");

    // Editor write-through: DB editedAt + export file, no revision bump.
    let rev = r.model.revision();
    r.model.save_edited_summary(&m.id, "# Квартальный план\n\nправка");
    assert!(r.model.summary(&m.id).unwrap().edited_at.is_some());
    assert!(std::fs::read_to_string(&export).unwrap().contains("правка"));
    assert_eq!(r.model.revision(), rev);

    // Regenerate: summarize 1/1, toast, no notification.
    let notes = r.platform.notifications().len();
    r.sum.gate.close();
    r.model.regenerate(&m.id);
    assert_eq!(r.model.processing_stage(&m.id), Some(ProcessingProgress { stage: ProcessingStage::Summarize, step: 1, total: 1 }));
    r.model.regenerate(&m.id); // guarded while processing
    r.sum.gate.release();
    wait_idle(&r);
    assert_eq!(r.journal.entries().iter().filter(|e| e.starts_with("sum.summarize")).count(), 2);
    assert_eq!(r.platform.notifications().len(), notes);

    // Rename / delete.
    r.model.renaming.set(Some(m2.clone()));
    r.model.rename(&m.id, "  Новое имя \n");
    assert_eq!(r.model.meeting(&m.id).unwrap().title, "Новое имя");
    assert!(r.model.renaming.get().is_none());
    r.model.selected_meeting_id.set(Some(m.id.clone()));
    r.model.request_delete_selected();
    assert_eq!(r.model.deleting.get().map(|d| d.id), Some(m.id.clone()));
    r.model.route.set(AppRoute::Meetings);
    r.model.confirm_delete(&m.id);
    assert!(r.model.meetings().is_empty() && r.model.selected_meeting_id.get().is_none());
    assert_eq!(r.model.route.get(), AppRoute::Home);
    assert!(r.model.deleting.get().is_none());
}

fn auto_start_gating_and_phantom(home: &std::path::Path) {
    let r = rig(home, "auto");
    // Manual recording: call start ignored, call end does not stop it.
    r.model.start_recording(false);
    wait_recording(&r);
    r.calls.fire(CallEvent::CallStart);
    r.calls.fire(CallEvent::CallEnd);
    pump_for(Duration::from_millis(300));
    assert!(r.model.is_recording_active(), "call end never stops a manual recording");
    assert_eq!(r.journal.entries().iter().filter(|e| e.starts_with("rec.start ")).count(), 1);
    r.model.stop_recording(AppLanguage::En, false);
    wait_idle(&r);
    let base = r.model.meetings().len();

    // Detector-ended auto session < 25 s → discarded.
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    r.rec.set_elapsed(10.0);
    r.calls.fire(CallEvent::CallEnd);
    assert!(pump_until(T, || toast_text(&r.model).map(|t| t.0) == Some(tr("toast.autoDiscarded"))));
    assert_eq!(r.model.meetings().len(), base, "phantom not saved");
    assert_eq!(r.rec.status(), RecordingStatus::Idle);
    assert!(std::fs::read_dir(&r.rec_dir).map(|d| d.count()).unwrap_or(0) == 0, "phantom capture files deleted");
    assert!(r.journal.entries().last().is_some());

    // User-stopped short auto session is saved.
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    r.rec.set_elapsed(10.0);
    r.model.stop_recording(AppLanguage::En, false);
    assert_eq!(r.model.meetings().len(), base + 1, "manual stop of a short auto session is saved");
    wait_idle(&r);

    // Long auto session ended by the detector is saved and processed.
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    r.rec.set_elapsed(30.0);
    r.calls.fire(CallEvent::CallEnd);
    assert!(pump_until(T, || r.model.meetings().len() == base + 2));
    wait_idle(&r);
    // Pause / resume pass through to the engine.
    r.model.start_recording(false);
    wait_recording(&r);
    r.model.pause_recording();
    assert!(pump_until(T, || r.model.engine_status() == RecordingStatus::Paused));
    assert_eq!(r.model.menu_bar_state(true), MenuBarState::Recording { paused: true });
    r.model.resume_recording();
    assert!(pump_until(T, || r.model.engine_status() == RecordingStatus::Recording));
    r.model.stop_recording(AppLanguage::Ru, false);
    let newest = r.model.meetings()[0].clone();
    assert_eq!(newest.title, "Новая запись", "default title uses the passed UI language");
    wait_idle(&r);
}

fn deferred_queue_with_interruption(home: &std::path::Path) {
    let r = rig(home, "deferred");
    prefs().set_bool(keys::DEFERRED_PROCESSING, true);
    // Call A ends → queued, spilled, drained; held inside the final pass.
    r.asr.gate.close();
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    r.rec.set_elapsed(40.0);
    r.calls.fire(CallEvent::CallEnd);
    assert!(pump_until(T, || !r.model.meetings().is_empty()));
    let a = r.model.meetings()[0].id.clone();
    assert_eq!(toast_text(&r.model), Some((tr("toast.recQueued"), ToastTone::Info)));
    assert!(r.platform.notifications().iter().any(|n| n.ends_with("Recording queued — processing after your calls")));
    assert!(pump_until(T, || r.journal.contains(&format!("asr.final Mic {a}"))), "{:?}", r.journal.entries());
    assert_eq!(spill_files(&r.rec_dir).len(), 2, "aligned 16k spill files written");
    assert!(!r.rec_dir.join(format!("{a}-mic.caf")).exists(), "48k engine files deleted at enqueue");
    assert_eq!(r.model.processing_stage(&a).map(|p| p.stage), Some(ProcessingStage::Transcribe));

    // Call B starts mid-drain → A flips back to queued instantly, abort requested.
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    assert_eq!(r.model.processing_stage(&a), Some(ProcessingProgress { stage: ProcessingStage::Queued, step: 1, total: 1 }));
    assert!(r.journal.contains("asr.request_abort") && r.journal.contains("sum.request_abort"));
    assert!(r.model.is_processing(&a));
    // The interrupted compute unwinds without saving a final transcript or re-queuing twice.
    r.asr.gate.release();
    pump_for(Duration::from_millis(500));
    assert!(r.model.transcript(&a).is_empty(), "interrupted job saved nothing");
    assert!(r.model.summary(&a).is_none());
    assert_eq!(r.model.processing_stage(&a), Some(ProcessingProgress { stage: ProcessingStage::Queued, step: 1, total: 1 }));

    // Call B ends → queued behind A; the queue drains A (front) then B.
    r.rec.set_elapsed(40.0);
    r.calls.fire(CallEvent::CallEnd);
    assert!(pump_until(T, || r.model.meetings().len() == 2));
    let b = r.model.meetings().iter().find(|m| m.id != a).unwrap().id.clone();
    wait_idle(&r);
    for id in [&a, &b] {
        assert!(r.model.summary(id).is_some(), "summary for {id}");
        assert_eq!(r.model.transcript(id).len(), 2);
    }
    assert_eq!(r.journal.count(&format!("asr.final Mic {a}")), 2, "A re-ran from the queue once");
    let j = r.journal.entries();
    let second_a = j.iter().rposition(|e| *e == format!("asr.final Mic {a}")).unwrap();
    let first_b = j.iter().position(|e| *e == format!("asr.final Mic {b}")).unwrap();
    assert!(second_a < first_b, "interrupted job re-queued at the FRONT");
    assert!(spill_files(&r.rec_dir).is_empty(), "spill files consumed");
    let tail: Vec<&str> = j.iter().rev().take(2).map(String::as_str).collect();
    assert_eq!(tail, ["sum.unload", "asr.unload"], "drained & idle → both models freed");
}

fn delete_queued_meeting(home: &std::path::Path) {
    let r = rig(home, "delqueued");
    prefs().set_bool(keys::DEFERRED_PROCESSING, true);
    r.asr.gate.close();
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    r.rec.set_elapsed(40.0);
    r.calls.fire(CallEvent::CallEnd);
    assert!(pump_until(T, || r.journal.entries().iter().any(|e| e.starts_with("asr.final Mic"))));
    let e = r.model.meetings()[0].id.clone();
    r.calls.fire(CallEvent::CallStart); // interrupt: E back in the queue
    wait_recording(&r);
    assert_eq!(spill_files(&r.rec_dir).len(), 2);
    r.model.confirm_delete(&e);
    assert!(spill_files(&r.rec_dir).is_empty(), "delete removes the queued job's spill files");
    assert!(r.model.meeting(&e).is_none());
    r.asr.gate.release();
    r.rec.set_elapsed(40.0);
    r.calls.fire(CallEvent::CallEnd);
    // Swift quirk kept: the deleted, interrupted meeting's id stays in processingIds (its bailed
    // process() counts as "requeued"); only the other meeting finishes.
    assert!(pump_until(T, || r.model.processing_ids().iter().all(|id| *id == e) && r.model.meetings().len() == 1
        && r.model.summary(&r.model.meetings()[0].id).is_some()));
    pump_for(Duration::from_millis(300));
    assert_eq!(r.journal.count(&format!("asr.final Mic {e}")), 1, "deleted job never re-ran");
    assert_eq!(r.model.meetings().len(), 1);
}

fn summary_only_requeue(home: &std::path::Path) {
    // Deferred mode, a call starts while the drained job is SUMMARIZING: the transcript stays,
    // the interrupted job goes back to the queue and finishes after the call.
    let r = rig(home, "sumonly");
    prefs().set_bool(keys::DEFERRED_PROCESSING, true);
    r.sum.gate.close();
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    r.rec.set_elapsed(40.0);
    r.calls.fire(CallEvent::CallEnd);
    assert!(pump_until(T, || r.journal.entries().iter().any(|e| e.starts_with("sum.summarize"))));
    let c = r.model.meetings()[0].id.clone();
    assert_eq!(r.model.transcript(&c).len(), 2, "final transcript saved before summarizing");
    r.calls.fire(CallEvent::CallStart);
    wait_recording(&r);
    r.sum.gate.release(); // aborted generation returns ""
    pump_for(Duration::from_millis(500));
    assert!(r.model.summary(&c).is_none());
    assert_eq!(r.model.processing_stage(&c).map(|p| p.stage), Some(ProcessingStage::Queued));
    assert!(toast_text(&r.model).map(|t| t.1) != Some(ToastTone::Error), "abort is not an error");
    // Toggle turned off with a non-empty queue: still drains. The second call is a phantom.
    prefs().set_bool(keys::DEFERRED_PROCESSING, false);
    r.rec.set_elapsed(10.0);
    r.calls.fire(CallEvent::CallEnd);
    wait_idle(&r);
    assert!(r.model.summary(&c).is_some());
    assert_eq!(r.model.meetings().len(), 1);
}

/// Summary routing to the active cloud provider (2.0): explicit GLM (China region) → GLM;
/// a 1.x install (no `ember.summaryEngine`) with a DeepSeek key → DeepSeek; explicit `local`
/// → never the cloud. Every cloud failure falls back to the local model with the provider's toast.
fn cloud_provider_routing(home: &std::path::Path) {
    let r = rig(home, "cloudroute");
    let p = prefs();
    let record_once = |r: &Rig| {
        let before = r.model.meetings().len();
        r.calls.fire(CallEvent::CallStart);
        wait_recording(r);
        r.rec.set_elapsed(40.0);
        r.calls.fire(CallEvent::CallEnd);
        assert!(pump_until(T, || r.model.meetings().len() == before + 1));
        wait_idle(r);
    };
    let cloud_calls = |r: &Rig| r.journal.entries().into_iter().filter(|e| e.starts_with("sum.cloud")).collect::<Vec<_>>();
    *r.platform.key.lock().unwrap() = Some("ds-k".into());
    *r.platform.glm_key.lock().unwrap() = Some("glm-k".into());

    // Explicit GLM with a BigModel (China) key.
    p.set_string(keys::SUMMARY_ENGINE, "glm");
    p.set_string(keys::GLM_REGION, "cn");
    record_once(&r);
    assert_eq!(cloud_calls(&r), ["sum.cloud glm China key=glm-k"]);
    let j = r.journal.entries();
    let cloud_at = j.iter().position(|e| e.starts_with("sum.cloud")).unwrap();
    assert!(j.iter().rposition(|e| e.starts_with("sum.summarize")).unwrap() > cloud_at, "local fallback after the cloud failure");
    assert!(r.model.summary(&r.model.meetings()[0].id).is_some(), "fallback summary saved");

    // 1.x defaults: no engine stored, DeepSeek key present → DeepSeek, zero migration writes.
    p.remove(keys::SUMMARY_ENGINE);
    p.remove(keys::GLM_REGION);
    record_once(&r);
    assert_eq!(cloud_calls(&r).last().map(String::as_str), Some("sum.cloud deepseek Global key=ds-k"));
    assert_eq!(p.string(keys::SUMMARY_ENGINE), None);

    // Explicit local: keys are ignored.
    p.set_string(keys::SUMMARY_ENGINE, "local");
    let n = cloud_calls(&r).len();
    record_once(&r);
    assert_eq!(cloud_calls(&r).len(), n, "local engine never calls the cloud");

    // Chosen provider without a key → local, not the other provider.
    p.set_string(keys::SUMMARY_ENGINE, "glm");
    *r.platform.glm_key.lock().unwrap() = None;
    record_once(&r);
    assert_eq!(cloud_calls(&r).len(), n, "no silent switch to DeepSeek");
    p.remove(keys::SUMMARY_ENGINE);
}

fn quit_drain(home: &std::path::Path) {
    let r = rig(home, "quit");
    assert_eq!(lifecycle::should_terminate(&r.model, |_| panic!("no reply when idle")), TerminateReply::Now);
    *r.asr.live_rows.lock().unwrap() = vec![TranscriptSegment::new("", "сказано до выхода", 0.0, 1.0, TranscriptSource::System)];
    r.model.start_recording(false);
    wait_recording(&r);
    assert!(pump_until(T, || !r.model.live_segments.get().is_empty()));
    let replied = Rc::new(std::cell::Cell::new(false));
    let rp = replied.clone();
    let before_quit = SystemTime::now();
    assert_eq!(lifecycle::should_terminate(&r.model, move |ok| rp.set(ok)), TerminateReply::Later);
    assert!(!r.model.is_recording_active());
    let m = r.model.meetings();
    assert_eq!(m.len(), 1, "live transcript saved as a meeting");
    assert!(m[0].updated_at >= before_quit && m[0].created_at < before_quit, "updatedAt = quit time, createdAt = start");
    assert_eq!(r.model.transcript(&m[0].id)[0].text, "сказано до выхода");
    assert!(r.model.summary(&m[0].id).is_none());
    assert!(r.journal.contains("asr.request_abort") && r.journal.contains("sum.request_abort"));
    assert!(pump_until(T, || replied.get()), "drain replies once no decode is in flight");
    assert!(std::fs::read_dir(&r.rec_dir).map(|d| d.count()).unwrap_or(0) == 0);
    lifecycle::will_terminate(&r.model);
    assert!(r.journal.entries().last().map(String::as_str) == Some("rec.purge"));
}

fn select_adjacent(home: &std::path::Path) {
    let r = rig_with_store(home, "nav", |s| {
        for (i, t) in ["a", "b", "c"].iter().enumerate() {
            let mut m = Meeting::new(*t);
            m.created_at = SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i as u64);
            s.upsert(&m);
        }
    });
    let ids: Vec<String> = r.model.meetings().into_iter().map(|m| m.id).collect();
    r.model.select_adjacent_meeting(1);
    assert_eq!(r.model.route.get(), AppRoute::Meetings);
    assert_eq!(r.model.selected_meeting_id.get().as_ref(), Some(&ids[0]), "nil current → first");
    r.model.select_adjacent_meeting(99);
    assert_eq!(r.model.selected_meeting_id.get().as_ref(), Some(&ids[2]), "clamped, no wrap");
}

// ----- MainFlowTests.swift (app-level parts) -----

fn processing_stage_tests() {
    assert_eq!(ProcessingStage::plan(true), [ProcessingStage::Transcribe, ProcessingStage::Summarize]);
    assert_eq!(ProcessingStage::plan(false), [ProcessingStage::Transcribe]);
    for stage in [ProcessingStage::Queued, ProcessingStage::Transcribe, ProcessingStage::Summarize] {
        for lang in AppLanguage::ALL_CASES {
            assert!(LocalizedStrings::get(lang, &stage.title_key()).is_some(), "{lang:?} {}", stage.title_key());
        }
    }
}

fn sage_integration_tests() {
    let path = "/Users/kslff/Documents/kslff-space/Работа встреча.md";
    let url = ember_platform::sage::open_url(path, None).unwrap();
    assert!(url.starts_with("sage://open?"));
    assert!(!url.contains(' '));
    assert!(!url.contains("root="));
    let q = |u: &str, k: &str| -> Option<String> {
        let comps = objc2_foundation::NSURLComponents::componentsWithString(&objc2_foundation::NSString::from_str(u))?;
        let items = comps.queryItems()?;
        items.iter().find(|i| i.name().to_string() == k).and_then(|i| i.value()).map(|v| v.to_string())
    };
    assert_eq!(q(&url, "path").as_deref(), Some(path));
    let path2 = "/Users/kslff/Vault/15.07.2026/Тема.md";
    let url2 = ember_platform::sage::open_url(path2, Some("/Users/kslff/Vault")).unwrap();
    assert_eq!(q(&url2, "root").as_deref(), Some("/Users/kslff/Vault"));
    assert!(q(&ember_platform::sage::open_url(path2, Some("")).unwrap(), "root").is_none());
}

type Case = (&'static str, Box<dyn Fn()>);

fn main() {
    let home = isolate("flows");
    let filter: Option<String> = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let cases: Vec<Case> = vec![
        ("processing_stage_tests", Box::new(processing_stage_tests)),
        ("sage_integration_tests", Box::new(sage_integration_tests)),
        ("startup_sequence", Box::new({ let h = home.clone(); move || startup_sequence(&h) })),
        ("start_failures", Box::new({ let h = home.clone(); move || start_failures(&h) })),
        ("manual_pipeline", Box::new({ let h = home.clone(); move || manual_pipeline(&h) })),
        ("auto_start_gating_and_phantom", Box::new({ let h = home.clone(); move || auto_start_gating_and_phantom(&h) })),
        ("deferred_queue_with_interruption", Box::new({ let h = home.clone(); move || deferred_queue_with_interruption(&h) })),
        ("delete_queued_meeting", Box::new({ let h = home.clone(); move || delete_queued_meeting(&h) })),
        ("summary_only_requeue", Box::new({ let h = home.clone(); move || summary_only_requeue(&h) })),
        ("cloud_provider_routing", Box::new({ let h = home.clone(); move || cloud_provider_routing(&h) })),
        ("quit_drain", Box::new({ let h = home.clone(); move || quit_drain(&h) })),
        ("select_adjacent", Box::new({ let h = home.clone(); move || select_adjacent(&h) })),
    ];
    let mut ran = 0;
    for (name, case) in &cases {
        if filter.as_deref().is_some_and(|f| !name.contains(f)) {
            continue;
        }
        print!("test {name} ... ");
        case();
        // Let the previous model's timers (toasts) settle before the next scenario.
        pump_until(Duration::from_secs(5), || ember_app::model::runtime::pending_tasks() == 0);
        println!("ok");
        ran += 1;
    }
    println!("\ntest result: ok. {ran} passed");
    let _ = std::fs::remove_dir_all(&home);
}

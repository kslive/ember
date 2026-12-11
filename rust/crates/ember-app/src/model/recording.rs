//! Recording state machine (specs/04 §4-5, §7.1): start/stop, auto start/stop from call
//! detection, phantom discard, the live transcription loop host and live-overlay sync.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ember_asr::live::LiveHost;
use ember_asr::Cancel;
use ember_core::{AppLanguage, RecordingStatus, SettingsStore, ToastTone, TranscriptSegment, TranscriptSource};
use ember_summary::Phase;

use super::runtime::{self, run_blocking};
use super::{AppModel, log, post_to_model, tr};
use crate::services::RecorderApi;

/// An AUTO session shorter than this is a phantom (AM:475).
pub const PHANTOM_AUTO_SECONDS: f64 = 25.0;

/// `OverlayController` (LiveOverlay.swift:85-…) as the model sees it. The UI implements it with
/// the real `OverlayPanel`; until then (and headless) [`HeadlessOverlay`] keeps the same flags.
pub trait OverlayApi {
    /// `isVisible`.
    fn is_visible(&self) -> bool;
    /// `dismissedForSession`.
    fn dismissed_for_session(&self) -> bool;
    /// `show(engine:)`: no-op when dismissed; every show starts collapsed at the top-right.
    fn show(&self);
    /// `hide()` (0.18 s fade).
    fn hide(&self);
    /// `end()`: hide + re-arm ✕ (`dismissedForSession = false`).
    fn end(&self);
    /// ✕ pressed: `dismissedForSession = true` (the model then hides and stops the engine).
    fn dismiss_for_session(&self);
}

/// Panel-less overlay bookkeeping (headless runs, before the UI installs its controller).
#[derive(Default)]
pub struct HeadlessOverlay {
    visible: Cell<bool>,
    dismissed: Cell<bool>,
}

impl OverlayApi for HeadlessOverlay {
    fn is_visible(&self) -> bool {
        self.visible.get()
    }
    fn dismissed_for_session(&self) -> bool {
        self.dismissed.get()
    }
    fn show(&self) {
        if !self.dismissed.get() {
            self.visible.set(true);
        }
    }
    fn hide(&self) {
        self.visible.set(false);
    }
    fn end(&self) {
        self.hide();
        self.dismissed.set(false);
    }
    fn dismiss_for_session(&self) {
        self.dismissed.set(true);
    }
}

/// The app side of the live loops (`ember_asr::live::LiveHost`), called on the loop thread.
/// UI writes hop to main and are dropped once the live session was cancelled — Swift checked
/// `Task.isCancelled` on main right before assigning `liveSegments`.
struct AppLiveHost {
    model_key: u64,
    recorder: Arc<dyn RecorderApi>,
    recording_id: Arc<Mutex<Option<String>>>,
    session: u64,
}

impl AppLiveHost {
    fn post(&self, f: impl FnOnce(&Rc<AppModel>) + Send + 'static) {
        let session = self.session;
        post_to_model(self.model_key, move |m| {
            if m.live_generation.load(Ordering::SeqCst) == session {
                f(m);
            }
        });
    }
}

impl LiveHost for AppLiveHost {
    fn is_recording_active(&self) -> bool {
        matches!(self.recorder.status(), RecordingStatus::Recording | RecordingStatus::Paused | RecordingStatus::Starting)
    }
    fn is_capturing(&self) -> bool {
        self.recorder.status() == RecordingStatus::Recording
    }
    fn is_current_recording(&self, meeting_id: &str) -> bool {
        self.recording_id.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(meeting_id)
    }
    fn live_count(&self, source: TranscriptSource) -> usize {
        self.recorder.live_count(source)
    }
    fn live_slice(&self, source: TranscriptSource, from: usize) -> Vec<f32> {
        self.recorder.live_slice(source, from)
    }
    fn set_live_segments(&self, segments: Vec<TranscriptSegment>) {
        self.post(move |m| m.live_segments.set(segments));
    }
    fn update_live_overlay(&self) {
        self.post(|m| m.update_live_overlay());
    }
    fn report_tinyasr_live_failure(&self, message: &str) {
        let message = message.to_string();
        self.post(move |m| {
            // `reportTinyASRLiveFailure` (AM:390-395); once per session (flag kept by ember-asr).
            log().error_private(&format!("TinyASR live stream failed: {message}"));
            m.show_toast(tr("toast.tinyASRLiveFailed"), ToastTone::Error);
        });
    }
}

impl AppModel {
    pub(super) fn set_recording_id(&self, id: Option<String>) {
        *self.shared_recording_id.lock().unwrap_or_else(|e| e.into_inner()) = id.clone();
        self.inner.borrow_mut().recording_id = id;
    }

    /// `autoStartFromCall()` (AM:179-182).
    pub(super) fn auto_start_from_call(self: &Rc<Self>) {
        if self.is_recording_active() {
            return;
        }
        self.start_recording(true);
    }

    /// `autoStopFromCall()` (AM:184-187).
    pub(super) fn auto_stop_from_call(self: &Rc<Self>) {
        if !self.is_recording_active() || !self.inner.borrow().auto_started {
            return;
        }
        self.stop_recording(AppLanguage::current(), true);
    }

    /// `startRecording(auto:)` (AM:196-234). `auto` marks a call-detect session; it is committed
    /// only after the engine actually started.
    pub fn start_recording(self: &Rc<Self>, auto: bool) {
        if self.inner.borrow().is_starting || self.is_recording_active() {
            return;
        }
        self.route.set(super::AppRoute::Home);
        self.inner.borrow_mut().is_starting = true;
        let m = self.clone();
        runtime::spawn(async move {
            m.start_recording_body(auto).await;
            m.inner.borrow_mut().is_starting = false; // `defer { isStarting = false }`
        });
    }

    async fn start_recording_body(self: &Rc<Self>, auto: bool) {
        let recorder = self.recorder.clone();
        if !run_blocking("mic-permission", move || recorder.request_mic_permission()).await {
            self.inner.borrow_mut().auto_started = false;
            self.show_toast(tr("toast.micDenied"), ToastTone::Error);
            return;
        }
        let id = ember_core::models::new_uuid_string();
        self.set_recording_id(Some(id.clone()));
        if self.recorder.start(&id).is_err() {
            self.set_recording_id(None);
            self.inner.borrow_mut().auto_started = false;
            self.show_toast(tr("toast.recFailed"), ToastTone::Error);
            return;
        }
        self.inner.borrow_mut().auto_started = auto;
        if Self::deferred_active() {
            // A call just started: stop the heavy pipeline NOW and flip the in-flight meeting
            // back to "queued" immediately.
            let drain = self.inner.borrow().drain_task.clone();
            if let Some(t) = drain {
                t.cancel();
            }
            self.summary.request_abort();
            self.asr.request_abort();
            self.interrupt_draining();
        }
        let now = SystemTime::now();
        let title = if SettingsStore::calendar_titles_on() { self.platform.calendar_event_title(now) } else { None };
        {
            let mut inner = self.inner.borrow_mut();
            inner.recording_started_at = Some(now);
            inner.recording_calendar_title = title;
        }
        log().notice(&format!("recording started (auto={auto}, engine={})", SettingsStore::current_whisper_model_id()));
        self.start_live_loop(&id);
        self.sync_live_overlay();
        self.notify("Recording started", "Запись началась", "开始录音");
        if SettingsStore::notify_on_start_on() {
            self.show_toast(tr("toast.recReminder"), ToastTone::Warn);
        } else {
            self.show_toast(tr("toast.recStarted"), ToastTone::Info);
        }
    }

    /// Cancels the live task and its loop (`liveTask?.cancel()`); returns the task to await.
    pub(super) fn cancel_live(&self) -> Option<runtime::Task> {
        self.live_generation.fetch_add(1, Ordering::SeqCst);
        let (task, cancel) = {
            let mut inner = self.inner.borrow_mut();
            (inner.live_task.take(), inner.live_cancel.take())
        };
        if let Some(c) = cancel {
            c.cancel();
        }
        if let Some(t) = &task {
            t.cancel();
        }
        task
    }

    /// `startLiveLoop(_:)` (AM:264-298): the loop itself runs on a worker thread
    /// (`ember_asr::live::run_live_loop`); UI updates hop back through [`AppLiveHost`].
    fn start_live_loop(self: &Rc<Self>, meeting_id: &str) {
        self.live_segments.set(Vec::new());
        self.cancel_live();
        let session = self.live_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = Cancel::new();
        let host: Arc<dyn LiveHost> = Arc::new(AppLiveHost {
            model_key: self.key,
            recorder: self.recorder.clone(),
            recording_id: self.shared_recording_id.clone(),
            session,
        });
        let asr = self.asr.clone();
        let id = meeting_id.to_string();
        let loop_cancel = cancel.clone();
        let task = runtime::spawn(async move {
            let started = std::time::Instant::now();
            let lid = id.clone();
            run_blocking("live", move || asr.run_live_loop(host, &lid, &loop_cancel)).await;
            ember_platform::log::Logger::new("live")
                .notice(&format!("live loop ended after {:.1}s", started.elapsed().as_secs_f64()));
        });
        let mut inner = self.inner.borrow_mut();
        inner.live_task = Some(task);
        inner.live_cancel = Some(cancel);
    }

    /// `updateLiveOverlay()` (AM:397-402).
    pub(super) fn update_live_overlay(self: &Rc<Self>) {
        self.sync_live_overlay();
        if SettingsStore::live_overlay_on() {
            let text = Self::speaker_transcript(&self.live_segments.get());
            self.live_context.ingest(&text);
        }
    }

    /// `syncLiveOverlay()` (AM:456-469). Also call it when the live-overlay toggle changes.
    pub fn sync_live_overlay(self: &Rc<Self>) {
        if !self.is_recording_active() {
            return;
        }
        let overlay = self.overlay.borrow();
        if SettingsStore::live_overlay_on() && self.live_context.can_serve() {
            if !overlay.is_visible() && !overlay.dismissed_for_session() {
                overlay.show();
                if self.live_context.phase() == Phase::Idle {
                    let lc = self.live_context.clone();
                    runtime::spawn(async move {
                        run_blocking("live-context-start", move || lc.start()).await;
                    });
                }
            }
        } else if overlay.is_visible() {
            overlay.hide();
            self.live_context.stop();
        }
    }

    /// Overlay ✕ (LiveOverlay.swift `onClose`): dismissed for the session, hide, free the model.
    pub fn close_live_overlay(&self) {
        let overlay = self.overlay.borrow();
        overlay.dismiss_for_session();
        overlay.hide();
        self.live_context.stop();
    }

    /// Menu bar / recording screen pause (`engine.pause()`; no AppModel logic).
    pub fn pause_recording(&self) {
        self.recorder.pause();
    }

    /// `engine.resume()`.
    pub fn resume_recording(&self) {
        self.recorder.resume();
    }

    /// `stopRecording(language:discardIfPhantom:)` (AM:480-541). `language` = UI language
    /// (menu bar / stop button pass `locale.language`; auto-stop passes `AppLanguage.current`).
    pub fn stop_recording(self: &Rc<Self>, language: AppLanguage, discard_if_phantom: bool) {
        self.overlay.borrow().end();
        self.live_context.stop();
        let live = self.cancel_live();
        let live_final = self.live_segments.get();
        self.live_segments.set(Vec::new());
        let (mic, system) = self.recorder.stop();
        let elapsed = self.recorder.elapsed();
        if discard_if_phantom && self.inner.borrow().auto_started && elapsed < PHANTOM_AUTO_SECONDS {
            log().notice(&format!("phantom auto session ({elapsed:.1}s) — discarded"));
            for f in [&mic, &system].into_iter().flatten() {
                let _ = std::fs::remove_file(f);
            }
            self.recorder.reset();
            self.set_recording_id(None);
            {
                let mut inner = self.inner.borrow_mut();
                inner.recording_started_at = None;
                inner.recording_calendar_title = None;
                inner.auto_started = false;
            }
            self.asr.unload();
            self.show_toast(tr("toast.autoDiscarded"), ToastTone::Info);
            return;
        }
        let mic_samples = self.recorder.live_samples();
        let system_samples = self.recorder.system_samples();
        log().notice(&format!(
            "stop: elapsed={elapsed:.1}s live rows={} files mic={} system={} 16k mic={:.1}s system={:.1}s",
            live_final.len(),
            mic.is_some(),
            system.is_some(),
            mic_samples.len() as f64 / 16000.0,
            system_samples.len() as f64 / 16000.0
        ));
        let (id, calendar_title, started_at) = {
            let mut inner = self.inner.borrow_mut();
            let id = inner.recording_id.clone().unwrap_or_else(ember_core::models::new_uuid_string);
            let title = inner.recording_calendar_title.take();
            if let Some(t) = &title {
                inner.calendar_meeting_titles.insert(id.clone(), t.clone());
            }
            (id, title, inner.recording_started_at)
        };
        let mut meeting = ember_core::Meeting::new(calendar_title.unwrap_or_else(|| Self::default_title(language).to_string()));
        meeting.id = id.clone();
        let created = started_at.unwrap_or_else(SystemTime::now);
        meeting.created_at = created;
        meeting.duration_seconds = Some(self.recorder.elapsed());
        self.store.borrow_mut().upsert(&meeting);
        self.recorder.reset();
        self.set_recording_id(None);
        {
            let mut inner = self.inner.borrow_mut();
            inner.recording_started_at = None;
            inner.auto_started = false;
        }
        self.route.set(super::AppRoute::Home);
        if mic.is_none() && system.is_none() {
            self.asr.unload();
            return;
        }
        self.processing_ids.update(|s| {
            s.insert(id.clone());
        });
        let m = self.clone();
        if Self::deferred_active() {
            self.notify(
                "Recording queued — processing after your calls",
                "Запись в очереди — обработаю после звонков",
                "录音已排队——通话结束后处理",
            );
            self.show_toast(tr("toast.recQueued"), ToastTone::Info);
            runtime::spawn(async move {
                if let Some(t) = live {
                    t.join().await;
                }
                m.enqueue_deferred(&id, live_final, mic_samples, system_samples, mic, system).await;
                m.drain_if_idle();
            });
        } else {
            self.notify("Recording stopped — processing…", "Запись остановлена — обработка…", "录音已停止——处理中…");
            self.show_toast(tr("toast.recStopped"), ToastTone::Info);
            runtime::spawn(async move {
                if let Some(t) = live {
                    t.join().await;
                }
                m.process(id, live_final, mic_samples, system_samples, mic, system, false, None).await;
            });
        }
    }
}


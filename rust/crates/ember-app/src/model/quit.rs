//! Quit drain (AM:1048-1097): abort the pipeline so the in-flight native decode is the last one,
//! save the live transcript when quitting mid-recording, then wait (bounded) for the decode.

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use ember_core::AppLanguage;

use super::{AppModel, runtime};

impl AppModel {
    /// `beginQuitDrain()` — from `applicationShouldTerminate`. `false` = safe to exit right now.
    pub fn begin_quit_drain(self: &Rc<Self>) -> bool {
        let must_drain = self.asr.has_in_flight_work() || !self.processing_ids.with(|s| s.is_empty()) || self.is_recording_active();
        if !must_drain {
            return false;
        }
        if self.inner.borrow().is_quitting {
            return true;
        }
        self.inner.borrow_mut().is_quitting = true;
        self.cancel_live();
        let drain = self.inner.borrow().drain_task.clone();
        if let Some(t) = drain {
            t.cancel();
        }
        self.overlay.borrow().end();
        self.live_context.stop();
        self.summary.request_abort();
        self.asr.request_abort();
        if self.is_recording_active() {
            let live_final: Vec<_> =
                self.live_segments.get().into_iter().filter(|s| ember_asr::TranscriptionService::has_speech(&s.text)).collect();
            self.live_segments.set(Vec::new());
            let (mic, system) = self.recorder.stop();
            for f in [&mic, &system].into_iter().flatten() {
                let _ = std::fs::remove_file(f);
            }
            if !live_final.is_empty() {
                let (id, title, started) = {
                    let inner = self.inner.borrow();
                    (
                        inner.recording_id.clone().unwrap_or_else(ember_core::models::new_uuid_string),
                        inner.recording_calendar_title.clone(),
                        inner.recording_started_at,
                    )
                };
                let mut meeting =
                    ember_core::Meeting::new(title.unwrap_or_else(|| Self::default_title(AppLanguage::current()).to_string()));
                meeting.id = id.clone();
                let created = started.unwrap_or_else(SystemTime::now);
                meeting.created_at = created;
                meeting.duration_seconds = Some(self.recorder.elapsed());
                self.store.borrow_mut().upsert(&meeting);
                self.store.borrow_mut().save_transcript(&id, &live_final);
            }
            self.recorder.reset();
            self.set_recording_id(None);
        }
        true
    }

    /// `awaitQuitDrain()`: ≤ 80 × 100 ms until 3 consecutive samples see no native decode.
    pub async fn await_quit_drain(&self) {
        let mut clear = 0;
        for _ in 0..80 {
            clear = if self.asr.has_in_flight_work() { 0 } else { clear + 1 };
            if clear >= 3 {
                return;
            }
            runtime::sleep(Duration::from_millis(100)).await;
        }
    }

    /// `applicationWillTerminate` part owned by the model: `RecordingEngine.purgeRecordings()`.
    pub fn purge_recordings(&self) {
        self.recorder.purge_recordings();
    }
}

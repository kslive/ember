//! Post-recording pipeline (specs/04 §6): `process`, `makeSummary`, `persistSummary`,
//! regenerate and the deferred queue (AM:543-984). Await points match Swift exactly; work that
//! Swift awaited off-main runs through `run_blocking`.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use ember_asr::TranscriptionStatus;
use ember_asr::final_pass::choose_final;
use ember_audio::AudioMixer;
use ember_core::{
    MeetingSummary, ProcessingProgress, ProcessingStage, SettingsStore, SummaryMarkdown, SummaryTemplates, ToastTone,
    TranscriptSegment, TranscriptSource, TranscriptionCatalog, TranscriptionEngine,
};
use ember_summary::{CloudCredential, CloudProvider, SummaryStatus};

use super::runtime::{self, run_blocking};
use super::{AppModel, QueuedJob, QueuedWork, log, summary_repo, tr, ui_lang};

fn has_speech(text: &str) -> bool {
    ember_asr::TranscriptionService::has_speech(text)
}

fn remove(path: &Option<PathBuf>) {
    if let Some(p) = path {
        let _ = std::fs::remove_file(p);
    }
}

impl AppModel {
    fn set_stage(&self, id: &str, stage: ProcessingStage, step: i64, total: i64) {
        self.processing_stages.update(|s| {
            s.insert(id.to_string(), ProcessingProgress { stage, step, total });
        });
    }

    fn clear_processing(&self, id: &str) {
        self.processing_ids.update(|s| {
            s.remove(id);
        });
        self.processing_stages.update(|s| {
            s.remove(id);
        });
    }

    /// `enqueueDeferred(...)` (AM:547-567).
    pub(super) async fn enqueue_deferred(
        self: &Rc<Self>,
        id: &str,
        live_final: Vec<TranscriptSegment>,
        mic_samples: Vec<f32>,
        system_samples: Vec<f32>,
        mic: Option<PathBuf>,
        system: Option<PathBuf>,
    ) {
        let segs: Vec<_> = live_final.into_iter().filter(|s| has_speech(&s.text)).collect();
        if !segs.is_empty() {
            self.store.borrow_mut().save_transcript(id, &segs);
        }
        self.set_stage(id, ProcessingStage::Queued, 1, 1);
        self.bump_revision();
        let dir = self.recorder.recordings_dir();
        let mic_url = dir.join(format!("{id}-mic16k.caf"));
        let sys_url = dir.join(format!("{id}-sys16k.caf"));
        let (w_mic, w_sys) = run_blocking("spill16k", move || {
            (AudioMixer::write_samples_16k(&mic_samples, &mic_url), AudioMixer::write_samples_16k(&system_samples, &sys_url))
        })
        .await;
        remove(&mic);
        remove(&system);
        self.inner.borrow_mut().deferred_queue.push(QueuedJob {
            meeting_id: id.to_string(),
            work: QueuedWork::Full { mic16k: w_mic, sys16k: w_sys },
        });
        self.refresh_queued_stages();
    }

    /// `refreshQueuedStages()` (AM:570-576).
    fn refresh_queued_stages(&self) {
        let ids: Vec<String> = self.inner.borrow().deferred_queue.iter().map(|j| j.meeting_id.clone()).collect();
        let total = ids.len() as i64;
        for (i, id) in ids.iter().enumerate() {
            self.set_stage(id, ProcessingStage::Queued, i as i64 + 1, total);
        }
        self.bump_revision();
    }

    /// `drainIfIdle()` (AM:583-601).
    pub(super) fn drain_if_idle(self: &Rc<Self>) {
        {
            let inner = self.inner.borrow();
            if inner.is_quitting || inner.is_draining || inner.deferred_queue.is_empty() || self.is_recording_active() {
                return;
            }
        }
        self.inner.borrow_mut().is_draining = true;
        let m = self.clone();
        let task = runtime::spawn(async move {
            loop {
                let job = {
                    let mut inner = m.inner.borrow_mut();
                    if inner.deferred_queue.is_empty() || m.is_recording_active() || runtime::is_cancelled() {
                        break;
                    }
                    inner.deferred_queue.remove(0)
                };
                m.refresh_queued_stages();
                m.run_deferred(job).await;
            }
            m.inner.borrow_mut().is_draining = false;
            if m.inner.borrow().deferred_queue.is_empty() && !m.is_recording_active() {
                m.asr.unload();
                m.summary.unload();
            }
        });
        self.inner.borrow_mut().drain_task = Some(task);
    }

    /// `runDeferred(_:)` (AM:603-635).
    async fn run_deferred(self: &Rc<Self>, job: QueuedJob) {
        let id = job.meeting_id.clone();
        self.processing_ids.update(|s| {
            s.insert(id.clone());
        });
        self.inner.borrow_mut().draining_job = Some(job.clone());
        match job.work {
            QueuedWork::Full { mic16k, sys16k } => {
                let (m16, s16) = (mic16k.clone(), sys16k.clone());
                let (mic_s, sys_s) = run_blocking("decode16k", move || {
                    (
                        m16.as_deref().and_then(AudioMixer::decode_16k_mono).unwrap_or_default(),
                        s16.as_deref().and_then(AudioMixer::decode_16k_mono).unwrap_or_default(),
                    )
                })
                .await;
                let live_final = self.store.borrow().transcript(&id);
                self.process(id.clone(), live_final, mic_s, sys_s, mic16k, sys16k, true).await;
            }
            QueuedWork::SummaryOnly => {
                let mut requeued = false;
                let text = Self::speaker_transcript(&self.store.borrow().transcript(&id));
                if !text.is_empty()
                    && SettingsStore::auto_summary_on()
                    && let Some(repo) = summary_repo()
                {
                    self.set_stage(&id, ProcessingStage::Summarize, 1, 1);
                    if self.make_summary(&id, &text, &repo).await {
                        self.notify("Summary ready", "Саммари готово");
                        self.show_toast(tr("toast.summaryReady"), ToastTone::Good);
                    } else if self.requeue_if_interrupted(&id, QueuedWork::SummaryOnly) {
                        requeued = true;
                    }
                }
                if !requeued {
                    self.clear_processing(&id);
                }
                self.bump_revision();
            }
        }
        let mut inner = self.inner.borrow_mut();
        if inner.draining_job.as_ref().is_some_and(|j| j.meeting_id == id) {
            inner.draining_job = None;
        }
    }

    /// `interruptDraining()` (AM:641-650).
    pub(super) fn interrupt_draining(&self) {
        let Some(job) = self.inner.borrow_mut().draining_job.take() else { return };
        {
            let mut inner = self.inner.borrow_mut();
            inner.interrupted_ids.insert(job.meeting_id.clone());
            if !inner.deferred_queue.iter().any(|j| j.meeting_id == job.meeting_id) {
                inner.deferred_queue.insert(0, job);
            }
        }
        self.refresh_queued_stages();
    }

    /// `requeueIfInterrupted(id:work:)` (AM:656-667).
    fn requeue_if_interrupted(&self, id: &str, work: QueuedWork) -> bool {
        if self.inner.borrow_mut().interrupted_ids.remove(id) {
            return true;
        }
        if self.is_recording_active() || runtime::is_cancelled() {
            self.inner.borrow_mut().deferred_queue.push(QueuedJob { meeting_id: id.to_string(), work });
            self.refresh_queued_stages();
            return true;
        }
        false
    }

    /// `removeDeferred(meetingId:)` (AM:670-676).
    pub(super) fn remove_deferred(&self, id: &str) {
        self.inner.borrow_mut().deferred_queue.retain(|j| j.meeting_id != id);
        self.refresh_queued_stages();
        let dir = self.recorder.recordings_dir();
        let _ = std::fs::remove_file(dir.join(format!("{id}-mic16k.caf")));
        let _ = std::fs::remove_file(dir.join(format!("{id}-sys16k.caf")));
    }

    /// `process(...)` (AM:678-792) with its `defer`.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn process(
        self: &Rc<Self>,
        id: String,
        live_final: Vec<TranscriptSegment>,
        mic_samples: Vec<f32>,
        system_samples: Vec<f32>,
        mic: Option<PathBuf>,
        system: Option<PathBuf>,
        from_queue: bool,
    ) {
        let requeued = self.process_body(&id, live_final, mic_samples, system_samples, mic, system, from_queue).await;
        if !requeued {
            self.clear_processing(&id);
        }
        self.bump_revision();
    }

    /// Returns `requeued`.
    #[allow(clippy::too_many_arguments)]
    async fn process_body(
        self: &Rc<Self>,
        id: &str,
        live_final: Vec<TranscriptSegment>,
        mic_samples: Vec<f32>,
        system_samples: Vec<f32>,
        mic: Option<PathBuf>,
        system: Option<PathBuf>,
        from_queue: bool,
    ) -> bool {
        let plan = ProcessingStage::plan(SettingsStore::auto_summary_on() && summary_repo().is_some());
        let enter_stage = |stage: ProcessingStage| {
            if let Some(i) = plan.iter().position(|s| *s == stage) {
                self.set_stage(id, stage, i as i64 + 1, plan.len() as i64);
            }
        };
        enter_stage(ProcessingStage::Transcribe);

        // 1. Instant: persist the full live transcript right away.
        let mut segs: Vec<_> = live_final.into_iter().filter(|s| has_speech(&s.text)).collect();
        if !segs.is_empty() {
            self.store.borrow_mut().save_transcript(id, &segs);
            self.bump_revision();
        }
        let full = || QueuedWork::Full { mic16k: mic.clone(), sys16k: system.clone() };
        if from_queue && self.requeue_if_interrupted(id, full()) {
            return true;
        }

        // 2. Re-pass both complete capture tracks (`ensureLoaded`, `clearAbort`, `async let` × 2).
        let model_id = SettingsStore::current_whisper_model_id();
        // `currentWhisperModelId()` only yields catalog ids.
        let engine = TranscriptionCatalog::engine(&model_id).unwrap_or(TranscriptionEngine::TinyASR);
        let (mic_segs, sys_segs) = {
            let asr = self.asr.clone();
            let (model, mid) = (model_id.clone(), id.to_string());
            let samples = (mic_samples.clone(), system_samples.clone());
            run_blocking("final-pass", move || {
                asr.ensure_loaded(&model);
                asr.clear_abort();
                std::thread::scope(|s| {
                    let mic = s.spawn(|| asr.transcribe_channel(&samples.0, &mid, TranscriptSource::Mic, engine));
                    let sys = asr.transcribe_channel(&samples.1, &mid, TranscriptSource::System, engine);
                    (mic.join().unwrap_or_default(), sys)
                })
            })
            .await
        };
        if from_queue && self.requeue_if_interrupted(id, full()) {
            return true;
        }
        Self::log_channels(&mic_samples, &system_samples, &mic_segs, &sys_segs);

        // 3. Final transcript choice.
        let choice = choose_final(engine, segs, &mic_segs, &sys_segs);
        log().notice(&format!("final source={} live={} repass={}", choice.final_source, choice.live_len, choice.repass_len));
        segs = choice.segments;

        // 4. File-mix fallback only if both live and re-pass produced nothing.
        if segs.is_empty() {
            log().notice("final transcript empty → mixed-file fallback");
            let mixed = self.recorder.recordings_dir().join(format!("{id}.m4a"));
            let (m, s) = (mic.clone(), system.clone());
            let audio = run_blocking("mix", move || AudioMixer::mix(m.as_deref(), s.as_deref(), &mixed)).await;
            if let Some(url) = audio.or_else(|| mic.clone()).or_else(|| system.clone()) {
                let asr = self.asr.clone();
                let (mid, u) = (id.to_string(), url.clone());
                segs = run_blocking("transcribe-file", move || asr.transcribe_url(&u, &mid)).await;
                let _ = std::fs::remove_file(&url);
            }
        }
        if model_id == TranscriptionCatalog::TINY_ASR_ID
            && let TranscriptionStatus::Error(message) = self.asr.status()
        {
            self.show_toast(message, ToastTone::Error);
        }
        log().notice(&format!("transcript saved: {} segments (engine={model_id})", segs.len()));
        self.store.borrow_mut().save_transcript(id, &segs);
        self.bump_revision();
        remove(&mic);
        remove(&system);
        let text = Self::speaker_transcript(&segs);
        if !text.is_empty()
            && SettingsStore::auto_summary_on()
            && let Some(repo) = summary_repo()
        {
            if Self::deferred_active() && self.requeue_if_interrupted(id, QueuedWork::SummaryOnly) {
                return true;
            }
            enter_stage(ProcessingStage::Summarize);
            if self.make_summary(id, &text, &repo).await {
                self.notify("Summary ready", "Саммари готово");
                self.show_toast(tr("toast.summaryReady"), ToastTone::Good);
            } else if Self::deferred_active() && self.requeue_if_interrupted(id, QueuedWork::SummaryOnly) {
                return true;
            }
        }
        if !self.is_recording_active() {
            self.asr.unload();
        }
        false
    }

    /// `logChannels(...)` (AM:944-954).
    fn log_channels(mic: &[f32], sys: &[f32], mic_segs: &[TranscriptSegment], sys_segs: &[TranscriptSegment]) {
        fn rng(segs: &[TranscriptSegment]) -> String {
            let lo = segs.iter().map(|s| s.start_seconds).fold(f64::INFINITY, f64::min);
            let hi = segs.iter().map(|s| s.end_seconds).fold(f64::NEG_INFINITY, f64::max);
            if segs.is_empty() { "—".into() } else { format!("{lo:.1}–{hi:.1}s") }
        }
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        log().notice(&format!(
            "channels mic={:.1}s ({} segs {}) system={:.1}s ({} segs {}) peak mic={:.4} system={:.4}",
            mic.len() as f64 / 16000.0,
            mic_segs.len(),
            rng(mic_segs),
            sys.len() as f64 / 16000.0,
            sys_segs.len(),
            rng(sys_segs),
            peak(mic),
            peak(sys)
        ));
    }

    /// `makeSummary(meetingId:text:repo:)` (AM:799-844) — single-flight.
    async fn make_summary(self: &Rc<Self>, id: &str, text: &str, repo: &str) -> bool {
        if self.inner.borrow().is_summarizing {
            return false;
        }
        self.inner.borrow_mut().is_summarizing = true;
        let r = self.make_summary_body(id, text, repo).await;
        self.inner.borrow_mut().is_summarizing = false;
        r
    }

    async fn make_summary_body(self: &Rc<Self>, id: &str, text: &str, repo: &str) -> bool {
        let lang = ui_lang();
        let template_id = self
            .meeting(id)
            .map(|m| m.template_id)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(SettingsStore::current_summary_template_id);
        let system_override = SummaryTemplates::rendered_system(&template_id, &lang);

        if let Some(md) = self.cloud_summary(text, &lang, system_override.clone()).await {
            self.persist_summary(id, &md, &template_id);
            return true;
        }

        if !self.is_recording_active() {
            self.asr.unload();
        }
        runtime::yield_now().await;
        runtime::sleep(Duration::from_millis(200)).await;

        let summary = self.summary.clone();
        let r = repo.to_string();
        let cancel = runtime::cancel_token();
        run_blocking("summary-load", move || summary.ensure_loaded(&r, &cancel)).await;
        if !self.summary.is_ready() {
            return self.summary_failed();
        }
        let summary = self.summary.clone();
        let (t, l, so) = (text.to_string(), lang.clone(), system_override);
        let md = run_blocking("summarize", move || summary.summarize(&t, &l, so.as_deref())).await;
        if md.is_empty() {
            return self.summary_failed();
        }
        self.summary.unload();
        self.persist_summary(id, &md, &template_id);
        true
    }

    /// Shared not-ready / empty exit of `makeSummary`: an abort is not an error (no toast).
    fn summary_failed(self: &Rc<Self>) -> bool {
        if runtime::is_cancelled() || self.summary.abort_requested() {
            self.summary.unload();
            return false;
        }
        self.show_toast(self.summary_error_message(), ToastTone::Error);
        self.summary.unload();
        false
    }

    /// `cloudSummary(text:lang:systemOverride:)` (AM:848-864) on the active cloud provider
    /// (`ember.summaryEngine`; 1.x installs: DeepSeek iff it has a key). Any failure → toast +
    /// `None` (the caller falls back to the local model).
    async fn cloud_summary(self: &Rc<Self>, text: &str, lang: &str, system_override: Option<String>) -> Option<String> {
        let provider = SettingsStore::active_cloud_provider(|p| self.platform.cloud_key(p).is_some())?;
        let cred = CloudCredential {
            provider,
            key: self.platform.cloud_key(provider)?,
            region: SettingsStore::cloud_region_static(provider),
        };
        let summary = self.summary.clone();
        let stored = SettingsStore::cloud_model_id(provider);
        let (t, l) = (text.to_string(), lang.to_string());
        let cancel = runtime::cancel_token();
        let result = run_blocking("cloud-summary", move || -> Result<Option<String>, String> {
            let Some(model) = summary.resolve_cloud_model(&cred, stored.as_deref(), false, &cancel)? else { return Ok(None) };
            summary.summarize_cloud(&cred, &model, &t, &l, system_override.as_deref(), &cancel).map(Some)
        })
        .await;
        match result {
            Ok(md) => md,
            Err(e) => {
                log().error(&format!("{} failed → local fallback: {e}", provider.id()));
                let toast = match provider {
                    CloudProvider::DeepSeek => "toast.deepseekFellBack",
                    CloudProvider::Glm => "toast.glmFellBack",
                };
                self.show_toast(tr(toast), ToastTone::Warn);
                None
            }
        }
    }

    /// `persistSummary(meetingId:markdown:templateId:)` (AM:891-903).
    fn persist_summary(&self, id: &str, md: &str, template_id: &str) {
        self.store.borrow_mut().save_summary(id, &MeetingSummary { markdown: md.to_string(), ..Default::default() });
        self.store.borrow_mut().set_meeting_template(id, template_id);
        let calendar = self.inner.borrow().calendar_meeting_titles.get(id).cloned();
        if let Some(title) = calendar {
            self.export_summary(id, md, Some(&title));
            return;
        }
        let topic = SummaryMarkdown::title(md);
        if let Some(t) = &topic {
            self.store.borrow_mut().rename(id, t);
        }
        self.export_summary(id, md, topic.as_deref());
    }

    /// `summaryErrorMessage()` (AM:907-913).
    fn summary_error_message(&self) -> String {
        if let SummaryStatus::Error(reason) = self.summary.status() {
            if reason == "low-memory" {
                return tr("toast.summaryLowMemory");
            }
            if !reason.is_empty() && reason != "empty" {
                return reason;
            }
        }
        tr("toast.summaryFailed")
    }

    /// `regenerate(meetingId:)` (AM:970-984). Ignores the auto-summary toggle and deferred mode.
    pub fn regenerate(self: &Rc<Self>, id: &str) {
        if self.is_processing(id) {
            return;
        }
        let text = Self::speaker_transcript(&self.store.borrow().transcript(id));
        if text.is_empty() {
            return;
        }
        let Some(repo) = summary_repo() else { return };
        self.processing_ids.update(|s| {
            s.insert(id.to_string());
        });
        self.set_stage(id, ProcessingStage::Summarize, 1, 1);
        let m = self.clone();
        let id = id.to_string();
        runtime::spawn(async move {
            if m.make_summary(&id, &text, &repo).await {
                m.show_toast(tr("toast.summaryReady"), ToastTone::Good);
            }
            m.clear_processing(&id);
            m.bump_revision();
        });
    }
}

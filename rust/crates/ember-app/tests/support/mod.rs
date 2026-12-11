//! Shared harness for the headless flow tests and the end-to-end run: isolated home/defaults,
//! main-queue pumping and service doubles. These binaries own `main` (harness = false) so the
//! model runs on the real main thread and `run_on_main` is serviced by the CFRunLoop.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use ember_app::services::{AsrApi, CallDetectApi, Listener, LiveContextApi, PlatformApi, RecorderApi, SummaryApi};
use ember_asr::live::LiveHost;
use ember_asr::{Cancel, TranscriptionEvent, TranscriptionStatus};
use ember_audio::{CallEvent, EngineEvent, LEVEL_BARS};
use ember_core::{ModelDownloadState, RecordingStatus, TranscriptSegment, TranscriptSource, TranscriptionEngine};
use ember_platform::calendar::Access;
use ember_platform::http::CancelToken;
use ember_platform::notify::AuthStatus;
use ember_summary::{CloudCredential, CloudProvider, LiveContextEntry, LiveEvent, Phase, SummaryEvent, SummaryStatus};

/// Redirects `~` (NSFileManager / NSUserDefaults) and the defaults domain into a scratch dir.
/// Must be the first thing `main` does — before any Foundation call.
pub fn isolate(name: &str) -> PathBuf {
    let home = std::env::temp_dir().join(format!("ember-app-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: single-threaded at this point (first statement of main).
    unsafe {
        std::env::set_var("CFFIXED_USER_HOME", &home);
        std::env::set_var("EMBER_DEFAULTS_SUITE", format!("com.kslff.ember.rs.appmodel-{name}-{}", std::process::id()));
    }
    assert!(ember_platform::paths::app_support().starts_with(&home), "home isolation failed");
    home
}

/// Runs the main run loop (and so the GCD main queue) until `cond` or `timeout`.
pub fn pump_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        unsafe {
            objc2_core_foundation::CFRunLoop::run_in_mode(objc2_core_foundation::kCFRunLoopDefaultMode, 0.01, true);
        }
    }
}

pub fn pump_for(d: Duration) {
    pump_until(d, || false);
}

/// Blocks a worker until released (models a long native decode / generation).
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    pub fn closed() -> Gate {
        Gate::default()
    }
    pub fn open() -> Gate {
        let g = Gate::default();
        g.release();
        g
    }
    pub fn release(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }
    pub fn close(&self) {
        *self.0.0.lock().unwrap() = false;
    }
    pub fn wait(&self) {
        let mut open = self.0.0.lock().unwrap();
        while !*open {
            open = self.0.1.wait(open).unwrap();
        }
    }
}

/// A call log shared by all doubles: lets tests assert cross-service ordering.
#[derive(Clone, Default)]
pub struct Journal(Arc<Mutex<Vec<String>>>);

impl Journal {
    pub fn push(&self, s: impl Into<String>) {
        self.0.lock().unwrap().push(s.into());
    }
    pub fn entries(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    pub fn count(&self, s: &str) -> usize {
        self.0.lock().unwrap().iter().filter(|e| e.as_str() == s).count()
    }
    pub fn contains(&self, s: &str) -> bool {
        self.count(s) > 0
    }
    pub fn position(&self, s: &str) -> Option<usize> {
        self.0.lock().unwrap().iter().position(|e| e == s)
    }
}

// ---------------------------------------------------------------------------------------------
// Recorder: capture from in-memory 16 kHz tracks, fed at `speed` × real time.

pub struct SyntheticRecorder {
    pub journal: Journal,
    pub rec_dir: PathBuf,
    pub mic_permission: AtomicBool,
    pub fail_start: AtomicBool,
    mic_track: Mutex<Vec<f32>>,
    sys_track: Mutex<Vec<f32>>,
    speed: f64,
    state: Mutex<RecState>,
    listener: Mutex<Option<Listener<EngineEvent>>>,
}

#[derive(Default)]
struct RecState {
    status: Option<RecordingStatus>,
    meeting_id: Option<String>,
    started: Option<Instant>,
    paused_total: Duration,
    paused_at: Option<Instant>,
    /// `Some` after stop (elapsed frozen) until reset.
    frozen_elapsed: Option<f64>,
    /// Test override of `elapsed`.
    elapsed_override: Option<f64>,
}

impl SyntheticRecorder {
    pub fn new(journal: Journal, rec_dir: PathBuf, mic: Vec<f32>, sys: Vec<f32>, speed: f64) -> Arc<Self> {
        Arc::new(SyntheticRecorder {
            journal,
            rec_dir,
            mic_permission: AtomicBool::new(true),
            fail_start: AtomicBool::new(false),
            mic_track: Mutex::new(mic),
            sys_track: Mutex::new(sys),
            speed,
            state: Mutex::new(RecState::default()),
            listener: Mutex::new(None),
        })
    }

    pub fn set_tracks(&self, mic: Vec<f32>, sys: Vec<f32>) {
        *self.mic_track.lock().unwrap() = mic;
        *self.sys_track.lock().unwrap() = sys;
    }

    /// Pretends the session has run for `secs` (phantom-threshold tests).
    pub fn set_elapsed(&self, secs: f64) {
        self.state.lock().unwrap().elapsed_override = Some(secs);
    }

    fn emit(&self, e: EngineEvent) {
        let l = self.listener.lock().unwrap().clone();
        if let Some(l) = l {
            l(e);
        }
    }

    fn set_status(&self, st: RecordingStatus) {
        self.state.lock().unwrap().status = Some(st);
        self.emit(EngineEvent::Status(st));
    }

    fn running_elapsed(s: &RecState) -> f64 {
        if let Some(e) = s.elapsed_override {
            return e;
        }
        if let Some(f) = s.frozen_elapsed {
            return f;
        }
        let Some(start) = s.started else { return 0.0 };
        let paused = s.paused_total + s.paused_at.map(|p| p.elapsed()).unwrap_or_default();
        (start.elapsed().saturating_sub(paused)).as_secs_f64()
    }

    fn available(&self, source: TranscriptSource) -> Vec<f32> {
        let s = self.state.lock().unwrap();
        if s.meeting_id.is_none() {
            return Vec::new();
        }
        let n = if s.elapsed_override.is_some() {
            usize::MAX
        } else {
            (Self::running_elapsed(&s) * self.speed * 16000.0) as usize
        };
        drop(s);
        let track = match source {
            TranscriptSource::System => self.sys_track.lock().unwrap(),
            _ => self.mic_track.lock().unwrap(),
        };
        track[..n.min(track.len())].to_vec()
    }
}

impl RecorderApi for SyntheticRecorder {
    fn set_listener(&self, listener: Listener<EngineEvent>) {
        *self.listener.lock().unwrap() = Some(listener);
    }
    fn request_mic_permission(&self) -> bool {
        self.journal.push("rec.mic_permission");
        self.mic_permission.load(Ordering::SeqCst)
    }
    fn start(&self, meeting_id: &str) -> Result<(), String> {
        if self.fail_start.load(Ordering::SeqCst) {
            self.journal.push("rec.start_failed");
            return Err("synthetic start failure".into());
        }
        self.journal.push(format!("rec.start {meeting_id}"));
        {
            let mut s = self.state.lock().unwrap();
            *s = RecState { meeting_id: Some(meeting_id.to_string()), started: Some(Instant::now()), ..Default::default() };
        }
        self.set_status(RecordingStatus::Recording);
        Ok(())
    }
    fn pause(&self) {
        self.state.lock().unwrap().paused_at = Some(Instant::now());
        self.set_status(RecordingStatus::Paused);
    }
    fn resume(&self) {
        {
            let mut s = self.state.lock().unwrap();
            if let Some(p) = s.paused_at.take() {
                s.paused_total += p.elapsed();
            }
        }
        self.set_status(RecordingStatus::Recording);
    }
    fn stop(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        let id = {
            let mut s = self.state.lock().unwrap();
            if s.status != Some(RecordingStatus::Recording) && s.status != Some(RecordingStatus::Paused) {
                return (None, None);
            }
            let e = Self::running_elapsed(&s);
            s.frozen_elapsed = Some(e);
            s.meeting_id.clone().unwrap_or_default()
        };
        let mic = self.available(TranscriptSource::Mic);
        let sys = self.available(TranscriptSource::System);
        let _ = std::fs::create_dir_all(&self.rec_dir);
        let mic_url = ember_audio::AudioMixer::write_samples_16k(&mic, &self.rec_dir.join(format!("{id}-mic.caf")));
        let sys_url = ember_audio::AudioMixer::write_samples_16k(&sys, &self.rec_dir.join(format!("{id}-sys.caf")));
        self.journal.push("rec.stop");
        self.set_status(RecordingStatus::Completed);
        (mic_url, sys_url)
    }
    fn reset(&self) {
        *self.state.lock().unwrap() = RecState::default();
        self.journal.push("rec.reset");
        self.set_status(RecordingStatus::Idle);
    }
    fn status(&self) -> RecordingStatus {
        self.state.lock().unwrap().status.unwrap_or(RecordingStatus::Idle)
    }
    fn elapsed(&self) -> f64 {
        Self::running_elapsed(&self.state.lock().unwrap())
    }
    fn levels(&self) -> [f64; LEVEL_BARS] {
        [0.0; LEVEL_BARS]
    }
    fn live_samples(&self) -> Vec<f32> {
        self.available(TranscriptSource::Mic)
    }
    fn system_samples(&self) -> Vec<f32> {
        self.available(TranscriptSource::System)
    }
    fn live_count(&self, source: TranscriptSource) -> usize {
        self.available(source).len()
    }
    fn live_slice(&self, source: TranscriptSource, from: usize) -> Vec<f32> {
        let a = self.available(source);
        if from >= a.len() { Vec::new() } else { a[from..].to_vec() }
    }
    fn recordings_dir(&self) -> PathBuf {
        self.rec_dir.clone()
    }
    fn purge_recordings(&self) {
        self.journal.push("rec.purge");
        let _ = std::fs::remove_dir_all(&self.rec_dir);
    }
}

// ---------------------------------------------------------------------------------------------
// ASR double: scripted segments, a gate inside the final pass, in-flight counter, abort flag.

pub struct FakeAsr {
    pub journal: Journal,
    pub gate: Gate,
    pub abort: AtomicBool,
    pub in_flight: AtomicUsize,
    pub ready: AtomicBool,
    /// Text per channel returned by the final pass ("" = no speech).
    pub final_text: Mutex<HashMap<TranscriptSource, String>>,
    /// Live rows pushed once the live loop starts.
    pub live_rows: Mutex<Vec<TranscriptSegment>>,
}

impl FakeAsr {
    pub fn new(journal: Journal) -> Arc<Self> {
        Arc::new(FakeAsr {
            journal,
            gate: Gate::open(),
            abort: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            ready: AtomicBool::new(false),
            final_text: Mutex::new(HashMap::new()),
            live_rows: Mutex::new(Vec::new()),
        })
    }
}

impl AsrApi for FakeAsr {
    fn set_listener(&self, _listener: Listener<TranscriptionEvent>) {}
    fn status(&self) -> TranscriptionStatus {
        if self.ready.load(Ordering::SeqCst) { TranscriptionStatus::Ready } else { TranscriptionStatus::Idle }
    }
    fn states(&self) -> HashMap<String, ModelDownloadState> {
        HashMap::new()
    }
    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
    fn ensure_loaded(&self, model: &str) {
        self.journal.push(format!("asr.ensure_loaded {model}"));
        self.ready.store(true, Ordering::SeqCst);
    }
    fn unload(&self) {
        self.journal.push("asr.unload");
        self.ready.store(false, Ordering::SeqCst);
    }
    fn request_abort(&self) {
        self.journal.push("asr.request_abort");
        self.abort.store(true, Ordering::SeqCst);
    }
    fn clear_abort(&self) {
        self.journal.push("asr.clear_abort");
        self.abort.store(false, Ordering::SeqCst);
    }
    fn has_in_flight_work(&self) -> bool {
        self.in_flight.load(Ordering::SeqCst) > 0
    }
    fn run_live_loop(&self, host: Arc<dyn LiveHost>, meeting_id: &str, cancel: &Cancel) {
        self.journal.push(format!("asr.live_loop {meeting_id}"));
        self.ready.store(true, Ordering::SeqCst);
        let mut rows = self.live_rows.lock().unwrap().clone();
        for r in &mut rows {
            r.meeting_id = meeting_id.to_string();
        }
        if !rows.is_empty() {
            host.set_live_segments(rows);
            host.update_live_overlay();
        }
        while !cancel.is_cancelled() && host.is_recording_active() {
            cancel.sleep(Duration::from_millis(20));
        }
        self.journal.push("asr.live_loop_end");
    }
    fn transcribe_channel(
        &self,
        samples: &[f32],
        meeting_id: &str,
        source: TranscriptSource,
        _engine: TranscriptionEngine,
    ) -> Vec<TranscriptSegment> {
        if samples.is_empty() {
            return Vec::new();
        }
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        self.journal.push(format!("asr.final {source:?} {meeting_id}"));
        self.gate.wait();
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if self.abort.load(Ordering::SeqCst) {
            return Vec::new();
        }
        let text = self.final_text.lock().unwrap().get(&source).cloned().unwrap_or_default();
        if text.is_empty() {
            return Vec::new();
        }
        let mut seg = TranscriptSegment::new(meeting_id, text, 0.5, 2.0, source);
        if source == TranscriptSource::System {
            seg.start_seconds = 3.0;
            seg.end_seconds = 5.0;
        }
        vec![seg]
    }
    fn transcribe_url(&self, url: &Path, meeting_id: &str) -> Vec<TranscriptSegment> {
        self.journal.push(format!("asr.file {}", url.file_name().unwrap().to_string_lossy()));
        vec![TranscriptSegment::new(meeting_id, "from mixed file", 0.0, 1.0, TranscriptSource::Unknown)]
    }
    fn start_download(&self, id: &str) {
        self.journal.push(format!("asr.download {id}"));
    }
    fn cancel_download(&self, _id: &str) {}
    fn cancel_all_downloads(&self) {}
    fn delete(&self, _id: &str) {}
    fn refresh_states(&self) {}
}

// ---------------------------------------------------------------------------------------------
// Summary double: local model with a generation gate; optional cloud.

pub struct FakeSummary {
    pub journal: Journal,
    pub gate: Gate,
    pub abort: AtomicBool,
    pub ready: AtomicBool,
    pub markdown: Mutex<String>,
}

impl FakeSummary {
    pub fn new(journal: Journal) -> Arc<Self> {
        Arc::new(FakeSummary {
            journal,
            gate: Gate::open(),
            abort: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            markdown: Mutex::new("# Квартальный план\n\n## TL;DR\nОбсудили план.".into()),
        })
    }
}

impl SummaryApi for FakeSummary {
    fn set_listener(&self, _listener: Listener<SummaryEvent>) {}
    fn status(&self) -> SummaryStatus {
        if self.ready.load(Ordering::SeqCst) { SummaryStatus::Ready } else { SummaryStatus::Idle }
    }
    fn states(&self) -> HashMap<String, ModelDownloadState> {
        HashMap::new()
    }
    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
    fn ensure_loaded(&self, repo_id: &str, _cancel: &CancelToken) {
        self.abort.store(false, Ordering::SeqCst);
        self.journal.push(format!("sum.ensure_loaded {repo_id}"));
        self.ready.store(true, Ordering::SeqCst);
    }
    fn summarize(&self, _transcript: &str, language_code: &str, _system_override: Option<&str>) -> String {
        self.journal.push(format!("sum.summarize {language_code}"));
        self.gate.wait();
        if self.abort.load(Ordering::SeqCst) {
            return String::new();
        }
        self.markdown.lock().unwrap().clone()
    }
    fn unload(&self) {
        self.journal.push("sum.unload");
        self.ready.store(false, Ordering::SeqCst);
    }
    fn request_abort(&self) {
        self.journal.push("sum.request_abort");
        self.abort.store(true, Ordering::SeqCst);
    }
    fn abort_requested(&self) -> bool {
        self.abort.load(Ordering::SeqCst)
    }
    /// Journals which provider/region the pipeline routed to; never a network call.
    fn resolve_cloud_model(&self, cred: &CloudCredential, _stored: Option<&str>, _fast: bool, _c: &CancelToken) -> Result<Option<String>, String> {
        self.journal.push(format!("sum.cloud {} {:?} key={}", cred.provider.id(), cred.region, cred.key));
        Err("no cloud in tests".into())
    }
    fn summarize_cloud(
        &self,
        _cred: &CloudCredential,
        _model: &str,
        _transcript: &str,
        _language_code: &str,
        _system_override: Option<&str>,
        _cancel: &CancelToken,
    ) -> Result<String, String> {
        Err("no cloud in tests".into())
    }
    fn start_download(&self, _id: &str, _repo_id: &str) {}
    fn cancel_download(&self, _id: &str, _repo_id: &str) {}
    fn cancel_all_downloads(&self) {}
    fn delete(&self, _id: &str, _repo_id: &str) {}
    fn refresh_states(&self) {}
}

// ---------------------------------------------------------------------------------------------

pub struct FakeLiveContext {
    pub journal: Journal,
}

impl LiveContextApi for FakeLiveContext {
    fn set_listener(&self, _listener: Listener<LiveEvent>) {}
    fn phase(&self) -> Phase {
        Phase::Idle
    }
    fn entries(&self) -> Vec<LiveContextEntry> {
        Vec::new()
    }
    fn can_serve(&self) -> bool {
        false
    }
    fn start(&self) {
        self.journal.push("live_ctx.start");
    }
    fn stop(&self) {
        self.journal.push("live_ctx.stop");
    }
    fn ingest(&self, _text: &str) {}
}

/// Call detection driven by the test (`fire`).
pub struct FakeCallDetect {
    pub journal: Journal,
    listener: Mutex<Option<Listener<CallEvent>>>,
}

impl FakeCallDetect {
    pub fn new(journal: Journal) -> Arc<Self> {
        Arc::new(FakeCallDetect { journal, listener: Mutex::new(None) })
    }
    pub fn fire(&self, e: CallEvent) {
        let l = self.listener.lock().unwrap().clone();
        if let Some(l) = l {
            l(e);
        }
    }
}

impl CallDetectApi for FakeCallDetect {
    fn set_listener(&self, listener: Listener<CallEvent>) {
        *self.listener.lock().unwrap() = Some(listener);
    }
    fn start(&self) {
        self.journal.push("calldetect.start");
    }
    fn stop(&self) {}
    fn call_active(&self) -> bool {
        false
    }
}

/// OS integrations: authorized notifications are recorded, nothing reaches the system.
pub struct FakePlatform {
    pub journal: Journal,
    /// DeepSeek key (1.x secret).
    pub key: Mutex<Option<String>>,
    pub glm_key: Mutex<Option<String>>,
    pub calendar_title: Mutex<Option<String>>,
}

impl FakePlatform {
    pub fn new(journal: Journal) -> Arc<Self> {
        Arc::new(FakePlatform { journal, key: Mutex::new(None), glm_key: Mutex::new(None), calendar_title: Mutex::new(None) })
    }
    pub fn notifications(&self) -> Vec<String> {
        self.journal.entries().into_iter().filter_map(|e| e.strip_prefix("notify ").map(str::to_string)).collect()
    }
}

impl PlatformApi for FakePlatform {
    fn notification_status(&self, done: Box<dyn FnOnce(AuthStatus) + Send>) {
        done(AuthStatus::Authorized);
    }
    fn request_notification_authorization(&self, done: Box<dyn FnOnce(bool) + Send>) {
        self.journal.push("notify.request_auth");
        done(true);
    }
    fn post_notification(&self, title: &str, body: &str) {
        self.journal.push(format!("notify {title}: {body}"));
    }
    fn install_notification_presentation(&self) {
        self.journal.push("notify.presentation");
    }
    fn calendar_access(&self) -> Access {
        Access::Denied
    }
    fn request_calendar_access(&self, done: Box<dyn FnOnce(bool) + Send>) {
        self.journal.push("calendar.request");
        done(false);
    }
    fn launch_at_login_state(&self) -> (bool, bool) {
        (false, false)
    }
    fn calendar_event_title(&self, _at: SystemTime) -> Option<String> {
        self.calendar_title.lock().unwrap().clone()
    }
    fn set_launch_at_login(&self, on: bool) -> bool {
        self.journal.push(format!("login_item {on}"));
        on
    }
    fn cloud_key(&self, provider: CloudProvider) -> Option<String> {
        match provider {
            CloudProvider::DeepSeek => self.key.lock().unwrap().clone(),
            CloudProvider::Glm => self.glm_key.lock().unwrap().clone(),
        }
    }
}

/// Sine-burst "speech" (peak 0.3) — loud enough for the 0.02 peak gate.
pub fn tone(secs: f64) -> Vec<f32> {
    (0..(secs * 16000.0) as usize).map(|i| 0.3 * ((i as f32) * 0.05).sin()).collect()
}

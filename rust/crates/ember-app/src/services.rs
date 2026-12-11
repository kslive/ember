//! Construction and wiring of the service handles `AppModel` owns (Swift `AppModel` stored
//! properties, AM:23-30). Every service is reached through a small trait so the model's flows can
//! be driven headless (flow tests, the synthetic end-to-end run); [`Services::system`] builds the
//! real ones exactly as Swift does.
//!
//! All traits are `Send + Sync`: blocking methods are called from worker threads
//! (`model::runtime::run_blocking`), listeners fire on arbitrary threads and the model hops to
//! main itself.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use ember_asr::live::LiveHost;
use ember_asr::{Cancel, TranscriptionEvent, TranscriptionService, TranscriptionStatus};
use ember_audio::{CallDetectService, CallEvent, EngineEvent, RecordingEngine};
use ember_core::{ModelDownloadState, RecordingStatus, TranscriptSegment, TranscriptSource, TranscriptionEngine};
use ember_platform::calendar::Access;
use ember_platform::http::CancelToken;
use ember_platform::notify::AuthStatus;
use ember_store::MeetingStore;
use ember_summary::{
    CloudCredential, CloudProvider, LiveContextEngine, LiveContextEntry, LiveEvent, Phase, SummaryEvent, SummaryService,
    SummaryStatus,
};

pub type Listener<E> = Arc<dyn Fn(E) + Send + Sync>;

/// `RecordingEngine` (Services/Audio/RecordingEngine.swift).
pub trait RecorderApi: Send + Sync {
    fn set_listener(&self, listener: Listener<EngineEvent>);
    /// `RecordingEngine.requestMicPermission()` — blocking, may prompt; never call on main.
    fn request_mic_permission(&self) -> bool;
    fn start(&self, meeting_id: &str) -> Result<(), String>;
    fn pause(&self);
    fn resume(&self);
    fn stop(&self) -> (Option<PathBuf>, Option<PathBuf>);
    fn reset(&self);
    fn status(&self) -> RecordingStatus;
    fn elapsed(&self) -> f64;
    fn levels(&self) -> [f64; ember_audio::LEVEL_BARS];
    /// Aligned 16 kHz accumulators (`liveSamples()` / `systemSamples()`).
    fn live_samples(&self) -> Vec<f32>;
    fn system_samples(&self) -> Vec<f32>;
    fn live_count(&self, source: TranscriptSource) -> usize;
    fn live_slice(&self, source: TranscriptSource, from: usize) -> Vec<f32>;
    /// `RecordingEngine.recordingsDir()`.
    fn recordings_dir(&self) -> PathBuf;
    /// `RecordingEngine.purgeRecordings()`.
    fn purge_recordings(&self);
}

/// `TranscriptionService` (Services/Transcription/TranscriptionService.swift) + the app's live loop.
pub trait AsrApi: Send + Sync {
    fn set_listener(&self, listener: Listener<TranscriptionEvent>);
    fn status(&self) -> TranscriptionStatus;
    fn states(&self) -> HashMap<String, ModelDownloadState>;
    fn is_ready(&self) -> bool;
    /// Blocking.
    fn ensure_loaded(&self, model: &str);
    fn unload(&self);
    fn request_abort(&self);
    fn clear_abort(&self);
    /// `TranscriptionService.hasInFlightWork` (native decodes in flight; quit waits for false).
    fn has_in_flight_work(&self) -> bool;
    /// `startLiveLoop` body (AM:264-445): blocking until `cancel` fires or recording ends.
    fn run_live_loop(&self, host: Arc<dyn LiveHost>, meeting_id: &str, cancel: &Cancel);
    /// `transcribeChannel` (AM:918-939), blocking, interruptible.
    fn transcribe_channel(
        &self,
        samples: &[f32],
        meeting_id: &str,
        source: TranscriptSource,
        engine: TranscriptionEngine,
    ) -> Vec<TranscriptSegment>;
    /// `transcribe(url:meetingId:)` — mixed-file fallback, blocking.
    fn transcribe_url(&self, url: &Path, meeting_id: &str) -> Vec<TranscriptSegment>;
    fn start_download(&self, id: &str);
    fn cancel_download(&self, id: &str);
    fn cancel_all_downloads(&self);
    fn delete(&self, id: &str);
    fn refresh_states(&self);
}

/// `SummaryService` + the cloud-client calls `AppModel.cloudSummary` makes.
pub trait SummaryApi: Send + Sync {
    fn set_listener(&self, listener: Listener<SummaryEvent>);
    fn status(&self) -> SummaryStatus;
    fn states(&self) -> HashMap<String, ModelDownloadState>;
    fn is_ready(&self) -> bool;
    /// Blocking (RAM gate, implicit download, load). `cancel` = the calling task's cancellation.
    fn ensure_loaded(&self, repo_id: &str, cancel: &CancelToken);
    /// Blocking; "" on failure/abort.
    fn summarize(&self, transcript: &str, language_code: &str, system_override: Option<&str>) -> String;
    fn unload(&self);
    fn request_abort(&self);
    fn abort_requested(&self) -> bool;
    /// `DeepSeekClient.resolveModel(key:stored:preferFast:)` for the credential's provider,
    /// blocking. Err = error description.
    fn resolve_cloud_model(
        &self,
        cred: &CloudCredential,
        stored: Option<&str>,
        prefer_fast: bool,
        cancel: &CancelToken,
    ) -> Result<Option<String>, String>;
    /// `summarizeCloud(...)`, blocking. Err = error description.
    fn summarize_cloud(
        &self,
        cred: &CloudCredential,
        model: &str,
        transcript: &str,
        language_code: &str,
        system_override: Option<&str>,
        cancel: &CancelToken,
    ) -> Result<String, String>;
    fn start_download(&self, id: &str, repo_id: &str);
    fn cancel_download(&self, id: &str, repo_id: &str);
    fn cancel_all_downloads(&self);
    fn delete(&self, id: &str, repo_id: &str);
    fn refresh_states(&self);
}

/// `LiveContextEngine` (App/LiveContextEngine.swift; engine in ember-summary).
pub trait LiveContextApi: Send + Sync {
    fn set_listener(&self, listener: Listener<LiveEvent>);
    fn phase(&self) -> Phase;
    fn entries(&self) -> Vec<LiveContextEntry>;
    fn can_serve(&self) -> bool;
    /// Blocking (local model load + prewarm).
    fn start(&self);
    fn stop(&self);
    fn ingest(&self, text: &str);
}

/// `CallDetectService`.
pub trait CallDetectApi: Send + Sync {
    fn set_listener(&self, listener: Listener<CallEvent>);
    fn start(&self);
    fn stop(&self);
    fn call_active(&self) -> bool;
}

/// OS integrations the model touches (UserNotifications, EventKit, SMAppService, SecretStore).
pub trait PlatformApi: Send + Sync {
    fn notification_status(&self, done: Box<dyn FnOnce(AuthStatus) + Send>);
    fn request_notification_authorization(&self, done: Box<dyn FnOnce(bool) + Send>);
    /// Immediate notification, default sound, fresh UUID id.
    fn post_notification(&self, title: &str, body: &str);
    /// `UNUserNotificationCenter.current().delegate = self` with `willPresent → [.banner,.sound,.list]`.
    fn install_notification_presentation(&self);
    fn calendar_access(&self) -> Access;
    /// `CalendarTitles.requestAccess()`; `done(granted)` on an arbitrary thread.
    fn request_calendar_access(&self, done: Box<dyn FnOnce(bool) + Send>);
    fn calendar_event_title(&self, at: SystemTime) -> Option<String>;
    /// `(LaunchAtLogin.isEnabled, LaunchAtLogin.needsApproval)`.
    fn launch_at_login_state(&self) -> (bool, bool);
    /// `LaunchAtLogin.setEnabled(_:)`.
    fn set_launch_at_login(&self, on: bool) -> bool;
    /// `SettingsStore.deepseekKey()` for any cloud provider (SecretStore).
    fn cloud_key(&self, provider: CloudProvider) -> Option<String>;
}

/// Everything `AppModel.init` constructs (AM:23-30), in Swift order.
pub struct Services {
    pub store: MeetingStore,
    pub recorder: Arc<dyn RecorderApi>,
    pub asr: Arc<dyn AsrApi>,
    pub summary: Arc<dyn SummaryApi>,
    pub call_detect: Arc<dyn CallDetectApi>,
    pub live_context: Arc<dyn LiveContextApi>,
    pub platform: Arc<dyn PlatformApi>,
}

impl Services {
    /// The real app: `MeetingStore()` (opens the DB: disk → temp → memory, runs migrations,
    /// reloads), `RecordingEngine()`, `TranscriptionService()`, `SummaryService()`,
    /// `CallDetectService()`, `LiveContextEngine()`.
    pub fn system() -> Services {
        Services {
            store: MeetingStore::new(),
            recorder: Arc::new(RecordingEngine::new()),
            asr: Arc::new(TranscriptionService::new()),
            summary: Arc::new(SummaryService::new()),
            call_detect: Arc::new(CallDetectService::new()),
            live_context: Arc::new(LiveContextEngine::new()),
            platform: Arc::new(SystemPlatform),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Real implementations.

impl RecorderApi for RecordingEngine {
    fn set_listener(&self, listener: Listener<EngineEvent>) {
        self.set_on_event(Some(listener));
    }
    fn request_mic_permission(&self) -> bool {
        RecordingEngine::request_mic_permission()
    }
    fn start(&self, meeting_id: &str) -> Result<(), String> {
        RecordingEngine::start(self, meeting_id).map_err(|e| e.to_string())
    }
    fn pause(&self) {
        RecordingEngine::pause(self);
    }
    fn resume(&self) {
        RecordingEngine::resume(self);
    }
    fn stop(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        RecordingEngine::stop(self)
    }
    fn reset(&self) {
        RecordingEngine::reset(self);
    }
    fn status(&self) -> RecordingStatus {
        RecordingEngine::status(self)
    }
    fn elapsed(&self) -> f64 {
        RecordingEngine::elapsed(self)
    }
    fn levels(&self) -> [f64; ember_audio::LEVEL_BARS] {
        RecordingEngine::levels(self)
    }
    fn live_samples(&self) -> Vec<f32> {
        RecordingEngine::live_samples(self)
    }
    fn system_samples(&self) -> Vec<f32> {
        RecordingEngine::system_samples(self)
    }
    fn live_count(&self, source: TranscriptSource) -> usize {
        match source {
            TranscriptSource::System => self.live_system_count(),
            _ => self.live_mic_count(),
        }
    }
    fn live_slice(&self, source: TranscriptSource, from: usize) -> Vec<f32> {
        let from = isize::try_from(from).unwrap_or(isize::MAX);
        match source {
            TranscriptSource::System => self.live_system_slice(from),
            _ => self.live_mic_slice(from),
        }
    }
    fn recordings_dir(&self) -> PathBuf {
        RecordingEngine::recordings_dir()
    }
    fn purge_recordings(&self) {
        RecordingEngine::purge_recordings();
    }
}

impl AsrApi for TranscriptionService {
    fn set_listener(&self, listener: Listener<TranscriptionEvent>) {
        TranscriptionService::set_listener(self, listener);
    }
    fn status(&self) -> TranscriptionStatus {
        TranscriptionService::status(self)
    }
    fn states(&self) -> HashMap<String, ModelDownloadState> {
        TranscriptionService::states(self)
    }
    fn is_ready(&self) -> bool {
        TranscriptionService::is_ready(self)
    }
    fn ensure_loaded(&self, model: &str) {
        TranscriptionService::ensure_loaded(self, model);
    }
    fn unload(&self) {
        TranscriptionService::unload(self);
    }
    fn request_abort(&self) {
        TranscriptionService::request_abort(self);
    }
    fn clear_abort(&self) {
        TranscriptionService::clear_abort(self);
    }
    fn has_in_flight_work(&self) -> bool {
        TranscriptionService::has_in_flight_work()
    }
    fn run_live_loop(&self, host: Arc<dyn LiveHost>, meeting_id: &str, cancel: &Cancel) {
        ember_asr::live::run_live_loop(self, &host, meeting_id, cancel);
    }
    fn transcribe_channel(
        &self,
        samples: &[f32],
        meeting_id: &str,
        source: TranscriptSource,
        engine: TranscriptionEngine,
    ) -> Vec<TranscriptSegment> {
        ember_asr::final_pass::transcribe_channel(self, samples, meeting_id, source, engine)
    }
    fn transcribe_url(&self, url: &Path, meeting_id: &str) -> Vec<TranscriptSegment> {
        TranscriptionService::transcribe_url(self, url, meeting_id)
    }
    fn start_download(&self, id: &str) {
        TranscriptionService::start_download(self, id);
    }
    fn cancel_download(&self, id: &str) {
        TranscriptionService::cancel_download(self, id);
    }
    fn cancel_all_downloads(&self) {
        TranscriptionService::cancel_all_downloads(self);
    }
    fn delete(&self, id: &str) {
        TranscriptionService::delete(self, id);
    }
    fn refresh_states(&self) {
        TranscriptionService::refresh_states(self);
    }
}

impl SummaryApi for SummaryService {
    fn set_listener(&self, listener: Listener<SummaryEvent>) {
        self.set_on_change(Some(listener));
    }
    fn status(&self) -> SummaryStatus {
        SummaryService::status(self)
    }
    fn states(&self) -> HashMap<String, ModelDownloadState> {
        SummaryService::states(self)
    }
    fn is_ready(&self) -> bool {
        SummaryService::is_ready(self)
    }
    fn ensure_loaded(&self, repo_id: &str, cancel: &CancelToken) {
        SummaryService::ensure_loaded(self, repo_id, cancel);
    }
    fn summarize(&self, transcript: &str, language_code: &str, system_override: Option<&str>) -> String {
        SummaryService::summarize(self, transcript, language_code, system_override)
    }
    fn unload(&self) {
        SummaryService::unload(self);
    }
    fn request_abort(&self) {
        SummaryService::request_abort(self);
    }
    fn abort_requested(&self) -> bool {
        SummaryService::abort_requested(self)
    }
    fn resolve_cloud_model(
        &self,
        cred: &CloudCredential,
        stored: Option<&str>,
        prefer_fast: bool,
        cancel: &CancelToken,
    ) -> Result<Option<String>, String> {
        self.cloud().resolve_model(cred, stored, prefer_fast, cancel).map_err(|e| format!("{e:?}"))
    }
    fn summarize_cloud(
        &self,
        cred: &CloudCredential,
        model: &str,
        transcript: &str,
        language_code: &str,
        system_override: Option<&str>,
        cancel: &CancelToken,
    ) -> Result<String, String> {
        SummaryService::summarize_cloud(self, cred, model, transcript, language_code, system_override, cancel)
            .map_err(|e| format!("{e:?}"))
    }
    fn start_download(&self, id: &str, repo_id: &str) {
        SummaryService::start_download(self, id, repo_id);
    }
    fn cancel_download(&self, id: &str, repo_id: &str) {
        SummaryService::cancel_download(self, id, repo_id);
    }
    fn cancel_all_downloads(&self) {
        SummaryService::cancel_all_downloads(self);
    }
    fn delete(&self, id: &str, repo_id: &str) {
        SummaryService::delete(self, id, repo_id);
    }
    fn refresh_states(&self) {
        SummaryService::refresh_states(self);
    }
}

impl LiveContextApi for LiveContextEngine {
    fn set_listener(&self, listener: Listener<LiveEvent>) {
        self.set_on_event(Some(listener));
    }
    fn phase(&self) -> Phase {
        LiveContextEngine::phase(self)
    }
    fn entries(&self) -> Vec<LiveContextEntry> {
        LiveContextEngine::entries(self)
    }
    fn can_serve(&self) -> bool {
        LiveContextEngine::can_serve(self)
    }
    fn start(&self) {
        LiveContextEngine::start(self);
    }
    fn stop(&self) {
        LiveContextEngine::stop(self);
    }
    fn ingest(&self, text: &str) {
        LiveContextEngine::ingest(self, text);
    }
}

impl CallDetectApi for CallDetectService {
    fn set_listener(&self, listener: Listener<CallEvent>) {
        self.set_on_event(Some(listener));
    }
    fn start(&self) {
        CallDetectService::start(self);
    }
    fn stop(&self) {
        CallDetectService::stop(self);
    }
    fn call_active(&self) -> bool {
        CallDetectService::call_active(self)
    }
}

/// The real OS integrations (`ember_platform` + `ember_store::secret_store`).
pub struct SystemPlatform;

impl PlatformApi for SystemPlatform {
    fn notification_status(&self, done: Box<dyn FnOnce(AuthStatus) + Send>) {
        let once = std::sync::Mutex::new(Some(done));
        ember_platform::notify::authorization_status(move |s| {
            if let Some(f) = once.lock().unwrap_or_else(|e| e.into_inner()).take() {
                f(s);
            }
        });
    }
    fn request_notification_authorization(&self, done: Box<dyn FnOnce(bool) + Send>) {
        let once = std::sync::Mutex::new(Some(done));
        ember_platform::notify::request_authorization(move |ok| {
            if let Some(f) = once.lock().unwrap_or_else(|e| e.into_inner()).take() {
                f(ok);
            }
        });
    }
    fn post_notification(&self, title: &str, body: &str) {
        ember_platform::notify::post(title, body);
    }
    fn install_notification_presentation(&self) {
        ember_platform::notify::install_foreground_presentation();
    }
    fn calendar_access(&self) -> Access {
        ember_platform::calendar::access_status()
    }
    fn request_calendar_access(&self, done: Box<dyn FnOnce(bool) + Send>) {
        let once = std::sync::Mutex::new(Some(done));
        ember_platform::calendar::request_access(move |ok| {
            if let Some(f) = once.lock().unwrap_or_else(|e| e.into_inner()).take() {
                f(ok);
            }
        });
    }
    fn launch_at_login_state(&self) -> (bool, bool) {
        (ember_platform::login_item::is_enabled(), ember_platform::login_item::needs_approval())
    }
    fn calendar_event_title(&self, at: SystemTime) -> Option<String> {
        ember_platform::calendar::event_title(at)
    }
    fn set_launch_at_login(&self, on: bool) -> bool {
        ember_platform::login_item::set_enabled(on)
    }
    fn cloud_key(&self, provider: CloudProvider) -> Option<String> {
        ember_store::secret_store::cloud_key(provider)
    }
}

//! `AppModel` — port of `App/Sources/AppModel.swift` (composition root: owns the services and
//! drives record → transcribe → summarize → save). Main-thread only, like `@MainActor`.
//! View-facing API: `API.md` next to this file.
//!
//! Layout: this file = state, init (AM:96-137), toasts/notifications, small actions;
//! `recording.rs` = start/stop/live loop/overlay sync; `pipeline.rs` = process / summary /
//! deferred queue; `quit.rs` = quit drain; `updater.rs` = `UpdaterService` view model;
//! `runtime.rs` = main-thread tasks; `state.rs` = `@Published` storage.

mod pipeline;
mod quit;
mod recording;
pub mod runtime;
pub mod state;
mod updater;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use ember_asr::{Cancel, TranscriptionEvent, TranscriptionStatus};
use ember_audio::{CallEvent, EngineEvent, LEVEL_BARS};
use ember_core::prefs::PrefsBackend;
use ember_core::{
    AppLanguage, LocalizedStrings, Meeting, ModelDownloadState, Nav, ProcessingProgress, RecordingStatus, SettingsStore,
    SpeakerLabel, SummaryCatalog, SummaryExport, ToastInfo, ToastTone, TranscriptSegment,
};
use ember_platform::calendar::Access;
use ember_platform::log::Logger;
use ember_platform::main_thread::run_on_main;
use ember_platform::notify::AuthStatus;
use ember_store::MeetingStore;
use ember_summary::{LiveContextEntry, LiveEvent, Phase, SummaryEvent, SummaryStatus};

use crate::services::{AsrApi, CallDetectApi, LiveContextApi, PlatformApi, RecorderApi, Services, SummaryApi};

pub use recording::OverlayApi;
pub use recording::HeadlessOverlay;
pub use runtime::Task;
pub use state::{Binding, State, invalidate};
pub use updater::UpdaterModel;

/// `enum AppRoute` (AM:13-17).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppRoute {
    Home,
    Meetings,
    Settings,
}

/// `QueuedWork` (AM:60-63).
#[derive(Clone, Debug, PartialEq)]
enum QueuedWork {
    Full { mic16k: Option<PathBuf>, sys16k: Option<PathBuf> },
    SummaryOnly,
}

/// `QueuedJob` (AM:65-68).
#[derive(Clone, Debug, PartialEq)]
struct QueuedJob {
    meeting_id: String,
    work: QueuedWork,
}

/// Menu-bar extra state (EmberApp.swift `MenuBarContent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuBarState {
    /// Not onboarded: only `menubar.quit`.
    NotOnboarded,
    /// Recording-active: `menubar.resume` (paused) or `menubar.pause`, then `menubar.stop`.
    Recording { paused: bool },
    /// `menubar.start`.
    Idle,
}

/// Private main-actor state (AM:31, 45-94). Never borrowed across an `.await`.
#[derive(Default)]
struct Inner {
    auto_started: bool,
    recording_id: Option<String>,
    recording_started_at: Option<SystemTime>,
    recording_calendar_title: Option<String>,
    calendar_meeting_titles: HashMap<String, String>,
    is_starting: bool,
    is_summarizing: bool,
    deferred_queue: Vec<QueuedJob>,
    is_draining: bool,
    drain_task: Option<Task>,
    draining_job: Option<QueuedJob>,
    interrupted_ids: HashSet<String>,
    live_task: Option<Task>,
    live_cancel: Option<Cancel>,
    toast_task: Option<Task>,
    is_quitting: bool,
    /// `engine.$status.removeDuplicates()`.
    last_engine_status: Option<RecordingStatus>,
}

thread_local! {
    static MODELS: RefCell<HashMap<u64, Weak<AppModel>>> = RefCell::new(HashMap::new());
}

static NEXT_MODEL_KEY: AtomicU64 = AtomicU64::new(1);

/// Runs `f` on the main thread with the model registered under `key` (if it still exists).
/// Used by every service listener: events arrive on worker threads.
pub(crate) fn post_to_model(key: u64, f: impl FnOnce(&Rc<AppModel>) + Send + 'static) {
    run_on_main(move || {
        let model = MODELS.with(|m| m.borrow().get(&key).and_then(Weak::upgrade));
        if let Some(model) = model {
            f(&model);
        }
    });
}

pub struct AppModel {
    key: u64,

    // ----- @Published (AM:34-43) -----
    /// `route` — main window route.
    pub route: State<AppRoute>,
    /// `selectedMeetingId` — sidebar selection.
    pub selected_meeting_id: State<Option<String>>,
    /// `renaming` — rename sheet trigger.
    pub renaming: State<Option<Meeting>>,
    /// `deleting` — delete confirmation trigger.
    pub deleting: State<Option<Meeting>>,
    /// `liveSegments` — merged live transcript.
    pub live_segments: State<Vec<TranscriptSegment>>,
    /// `toast` — auto-dismisses after 2.6 s.
    pub toast: State<Option<ToastInfo>>,
    processing_ids: State<HashSet<String>>,
    processing_stages: State<HashMap<String, ProcessingProgress>>,
    revision: State<i64>,

    // ----- forwarded service state (objectWillChange forwarding, AM:97-100) -----
    meetings: State<Vec<Meeting>>,
    engine_status: State<RecordingStatus>,
    levels: State<[f64; LEVEL_BARS]>,
    elapsed: State<f64>,
    transcription_status: State<TranscriptionStatus>,
    transcription_states: State<HashMap<String, ModelDownloadState>>,
    summary_status: State<SummaryStatus>,
    summary_states: State<HashMap<String, ModelDownloadState>>,
    call_active: State<bool>,
    live_phase: State<Phase>,
    live_entries: State<Vec<LiveContextEntry>>,

    // ----- services -----
    store: RefCell<MeetingStore>,
    recorder: Arc<dyn RecorderApi>,
    asr: Arc<dyn AsrApi>,
    summary: Arc<dyn SummaryApi>,
    call_detect: Arc<dyn CallDetectApi>,
    live_context: Arc<dyn LiveContextApi>,
    platform: Arc<dyn PlatformApi>,
    overlay: RefCell<Box<dyn OverlayApi>>,

    inner: RefCell<Inner>,
    /// `recordingId` mirror readable by the live loop thread (`recordingId == meetingId`).
    shared_recording_id: Arc<Mutex<Option<String>>>,
    /// Live-session generation: results of a cancelled live loop are dropped on main.
    live_generation: Arc<AtomicU64>,
}

fn log() -> Logger {
    Logger::new("pipeline")
}

/// `tr(_:)` (AM:165).
fn tr(key: &str) -> String {
    LocalizedStrings::current(key)
}

fn prefs() -> Arc<dyn PrefsBackend> {
    ember_core::prefs::standard()
}

/// `whisperLang()` (AM:449) — the UI language; since 2.0 only the summary uses it (TinyASR reads
/// `ember.tinyASRLanguage`, GigaAM is Russian-only).
fn ui_lang() -> String {
    AppLanguage::current().raw_value().to_string()
}

/// `SummaryCatalog.spec(for: SettingsStore.currentSummaryModelId())?.repoId`.
fn summary_repo() -> Option<String> {
    SummaryCatalog::spec(&SettingsStore::current_summary_model_id()).map(|s| s.repo_id.to_string())
}

impl AppModel {
    /// `AppModel.init()` (AM:96-137), steps in Swift order. Must run on the main thread.
    pub fn new(services: Services) -> Rc<AppModel> {
        let Services { store, recorder, asr, summary, call_detect, live_context, platform } = services;
        let key = NEXT_MODEL_KEY.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let model = Rc::new(AppModel {
            key,
            route: State::new(AppRoute::Home),
            selected_meeting_id: State::new(None),
            renaming: State::new(None),
            deleting: State::new(None),
            live_segments: State::new(Vec::new()),
            toast: State::new(None),
            processing_ids: State::new(HashSet::new()),
            processing_stages: State::new(HashMap::new()),
            revision: State::new(0),
            meetings: State::new(store.meetings().to_vec()),
            engine_status: State::new(recorder.status()),
            levels: State::new(recorder.levels()),
            elapsed: State::new(recorder.elapsed()),
            transcription_status: State::new(asr.status()),
            transcription_states: State::new(asr.states()),
            summary_status: State::new(summary.status()),
            summary_states: State::new(summary.states()),
            call_active: State::new(call_detect.call_active()),
            live_phase: State::new(live_context.phase()),
            live_entries: State::new(live_context.entries()),
            store: RefCell::new(store),
            recorder,
            asr,
            summary,
            call_detect,
            live_context,
            platform,
            overlay: RefCell::new(Box::new(HeadlessOverlay::default())),
            inner: RefCell::new(Inner::default()),
            shared_recording_id: Arc::new(Mutex::new(None)),
            live_generation: Arc::new(AtomicU64::new(0)),
        });
        MODELS.with(|m| m.borrow_mut().insert(key, Rc::downgrade(&model)));
        model.boot();
        model
    }

    fn boot(self: &Rc<Self>) {
        let key = self.key;
        // objectWillChange forwarding (AM:97-100): service state mirrored into published fields.
        let meetings = self.meetings.clone();
        self.store.borrow_mut().set_on_change(move |list| meetings.set(list.to_vec()));
        self.recorder.set_listener(Arc::new(move |e| post_to_model(key, move |m| m.on_engine_event(e))));
        self.asr.set_listener(Arc::new(move |e| post_to_model(key, move |m| m.on_transcription_event(e))));
        self.summary.set_listener(Arc::new(move |e| post_to_model(key, move |m| m.on_summary_event(e))));
        // liveContext.onCloudError → toast "DeepSeek: <reason>" (.warn) (AM:102-104).
        self.live_context.set_listener(Arc::new(move |e| post_to_model(key, move |m| m.on_live_event(e))));
        // engine.$status sink (AM:105-111): the initial value is published on subscription.
        self.on_engine_event(EngineEvent::Status(self.recorder.status()));
        // callDetect.onCallStart / onCallEnd; callDetect.start() (AM:112-114).
        self.call_detect.set_listener(Arc::new(move |e| post_to_model(key, move |m| m.on_call_event(e))));
        self.call_detect.start();
        // RecordingEngine.purgeRecordings() (AM:115).
        self.recorder.purge_recordings();
        // requestAuthorization([.alert, .sound]), result ignored (AM:116).
        self.platform.request_notification_authorization(Box::new(|_| {}));
        // Demo purge once (AM:117-120).
        let p = prefs();
        if p.bool("ember.purgedDemo") != Some(true) {
            p.set_bool("ember.purgedDemo", true);
            self.store.borrow_mut().purge_demo();
        }
        // AM:121.
        if self.store.borrow().persistence_degraded() {
            self.show_toast(tr("toast.persistenceDegraded"), ToastTone::Error);
        }
        // Launch-at-login defaults to ON once (AM:125-128); the dev flavor never registers.
        if p.bool("ember.launchAtLoginDefaulted") != Some(true) {
            p.set_bool("ember.launchAtLoginDefaulted", true);
            if ember_platform::flavor::identity().register_login_item_on_first_launch {
                self.platform.set_launch_at_login(true);
            }
        }
        // Calendar re-request when the grant is gone (AM:133-135).
        if SettingsStore::calendar_titles_on() && self.platform.calendar_access() == Access::NotDetermined {
            self.platform.request_calendar_access(Box::new(|_| {}));
        }
    }

    /// The OS-integration service (`SystemPlatform`, or a quiet/test double). Blocking calls
    /// must run off the main thread.
    pub fn platform(&self) -> Arc<dyn PlatformApi> {
        self.platform.clone()
    }

    /// Replaces the headless overlay bookkeeping with the real `OverlayController` (UI).
    pub fn set_overlay(&self, overlay: Box<dyn OverlayApi>) {
        *self.overlay.borrow_mut() = overlay;
    }

    // ----- service event sinks (main thread) -----

    fn on_engine_event(self: &Rc<Self>, e: EngineEvent) {
        match e {
            EngineEvent::Status(st) => {
                self.engine_status.set(st);
                let changed = {
                    let mut inner = self.inner.borrow_mut();
                    let changed = inner.last_engine_status != Some(st);
                    inner.last_engine_status = Some(st);
                    changed
                };
                // `guard st == .idle || st == .completed`; `Task { @MainActor in drainIfIdle() }`.
                if changed && matches!(st, RecordingStatus::Idle | RecordingStatus::Completed) {
                    let m = self.clone();
                    runtime::spawn(async move { m.drain_if_idle() });
                }
            }
            EngineEvent::Levels(l) => self.levels.set(l),
            EngineEvent::Elapsed(s) => self.elapsed.set(s),
        }
    }

    fn on_transcription_event(&self, e: TranscriptionEvent) {
        match e {
            TranscriptionEvent::Status(s) => self.transcription_status.set(s),
            TranscriptionEvent::States(s) => self.transcription_states.set(s),
        }
    }

    fn on_summary_event(&self, e: SummaryEvent) {
        match e {
            SummaryEvent::Status(s) => self.summary_status.set(s),
            SummaryEvent::States(s) => self.summary_states.set(s),
        }
    }

    fn on_live_event(self: &Rc<Self>, e: LiveEvent) {
        match e {
            LiveEvent::Entries(v) => self.live_entries.set(v),
            LiveEvent::Phase(p) => self.live_phase.set(p),
            LiveEvent::CloudError(provider, reason) => {
                self.show_toast(format!("{}: {reason}", provider.display_name()), ToastTone::Warn)
            }
        }
    }

    fn on_call_event(self: &Rc<Self>, e: CallEvent) {
        match e {
            CallEvent::CallActive(b) => self.call_active.set(b),
            CallEvent::CallStart => self.auto_start_from_call(),
            CallEvent::CallEnd => self.auto_stop_from_call(),
        }
    }

    // ----- read-only published state -----

    /// `processingIds` (private(set)).
    pub fn processing_ids(&self) -> HashSet<String> {
        self.processing_ids.get()
    }
    /// `processingStages[id]`.
    pub fn processing_stage(&self, id: &str) -> Option<ProcessingProgress> {
        self.processing_stages.with(|s| s.get(id).copied())
    }
    pub fn processing_stages(&self) -> HashMap<String, ProcessingProgress> {
        self.processing_stages.get()
    }
    /// `revision` — bumped to force the detail view to reload.
    pub fn revision(&self) -> i64 {
        self.revision.get()
    }
    /// `store.meetings` (newest first).
    pub fn meetings(&self) -> Vec<Meeting> {
        self.meetings.get()
    }
    /// `engine.status`.
    pub fn engine_status(&self) -> RecordingStatus {
        self.engine_status.get()
    }
    /// `engine.levels` (15 bars, 0…1).
    pub fn levels(&self) -> [f64; LEVEL_BARS] {
        self.levels.get()
    }
    /// `engine.elapsed` (seconds, excludes paused time).
    pub fn elapsed(&self) -> f64 {
        self.elapsed.get()
    }
    pub fn transcription_status(&self) -> TranscriptionStatus {
        self.transcription_status.get()
    }
    /// `transcription.states` — Settings/Onboarding model cards.
    pub fn transcription_states(&self) -> HashMap<String, ModelDownloadState> {
        self.transcription_states.get()
    }
    pub fn summary_status(&self) -> SummaryStatus {
        self.summary_status.get()
    }
    /// `summary.states` — Settings/Onboarding model cards.
    pub fn summary_states(&self) -> HashMap<String, ModelDownloadState> {
        self.summary_states.get()
    }
    /// `callDetect.callActive`.
    pub fn call_active(&self) -> bool {
        self.call_active.get()
    }
    /// `liveContext.phase` (overlay).
    pub fn live_phase(&self) -> Phase {
        self.live_phase.get()
    }
    /// `liveContext.entries` (overlay feed).
    pub fn live_entries(&self) -> Vec<LiveContextEntry> {
        self.live_entries.get()
    }
    /// `liveContext.canServe` (Settings live-overlay card).
    pub fn live_context_can_serve(&self) -> bool {
        self.live_context.can_serve()
    }
    /// `store.persistenceDegraded`.
    pub fn persistence_degraded(&self) -> bool {
        self.store.borrow().persistence_degraded()
    }

    /// `isRecordingActive` (AM:189).
    pub fn is_recording_active(&self) -> bool {
        matches!(self.recorder.status(), RecordingStatus::Recording | RecordingStatus::Paused | RecordingStatus::Starting)
    }

    /// `deferredActive` (AM:86) — re-read every time.
    fn deferred_active() -> bool {
        SettingsStore::deferred_processing_on() && SettingsStore::auto_summary_on()
    }

    /// Menu bar extra symbol (EmberApp.swift:89).
    pub fn menu_bar_symbol(&self) -> &'static str {
        if self.is_recording_active() { "waveform.circle.fill" } else { "waveform" }
    }

    /// Which `MenuBarContent` items to show.
    pub fn menu_bar_state(&self, onboarded: bool) -> MenuBarState {
        if !onboarded {
            MenuBarState::NotOnboarded
        } else if self.is_recording_active() {
            MenuBarState::Recording { paused: self.recorder.status() == RecordingStatus::Paused }
        } else {
            MenuBarState::Idle
        }
    }

    // ----- store reads used by views (AppShell.MeetingDetailContainer) -----

    /// `store.transcript(meetingId:)`.
    pub fn transcript(&self, id: &str) -> Vec<TranscriptSegment> {
        self.store.borrow().transcript(id)
    }
    /// `store.summary(meetingId:)`.
    pub fn summary(&self, id: &str) -> Option<ember_core::MeetingSummary> {
        self.store.borrow().summary(id)
    }

    // ----- toasts & notifications -----

    /// `showToast(_:tone:)` (AM:170-177): new toast cancels the previous dismiss timer.
    pub fn show_toast(self: &Rc<Self>, text: impl Into<String>, tone: ToastTone) {
        self.toast.set(Some(ToastInfo::new(text, tone)));
        if let Some(t) = self.inner.borrow_mut().toast_task.take() {
            t.cancel();
        }
        let weak = Rc::downgrade(self);
        let task = runtime::spawn(async move {
            runtime::sleep(Duration::from_millis(2600)).await;
            if !runtime::is_cancelled()
                && let Some(m) = weak.upgrade()
            {
                m.toast.set(None);
            }
        });
        self.inner.borrow_mut().toast_task = Some(task);
    }

    /// `notify(_:_:_:)` (AM:139-162), minus 1.7.1's zh text (Ember 2.0 is en/ru).
    fn notify(&self, en: &str, ru: &str) {
        if !SettingsStore::notifications_on() {
            return;
        }
        let body = match AppLanguage::current() {
            AppLanguage::Ru => ru,
            AppLanguage::En => en,
        }
        .to_string();
        let title = ember_platform::flavor::identity().app_name.to_string();
        let platform = self.platform.clone();
        self.platform.notification_status(Box::new(move |s| match s {
            AuthStatus::Authorized | AuthStatus::Provisional => platform.post_notification(&title, &body),
            AuthStatus::NotDetermined => {
                let p = platform.clone();
                platform.request_notification_authorization(Box::new(move |ok| {
                    if ok {
                        p.post_notification(&title, &body);
                    }
                }));
            }
            _ => {}
        }));
    }

    /// `UNUserNotificationCenter.current().delegate = self` (APP:17).
    pub fn install_notification_presentation(&self) {
        self.platform.install_notification_presentation();
    }

    // ----- small actions (AM:960-1045) -----

    /// `speakerTranscript(_:)` (AM:960-968).
    fn speaker_transcript(segs: &[TranscriptSegment]) -> String {
        let (me, them) = (tr("speaker.me"), tr("speaker.them"));
        segs.iter()
            .map(|s| match SpeakerLabel::text(s.source, &me, &them) {
                Some(label) => format!("{label}: {}", s.text),
                None => s.text.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `saveEditedSummary(meetingId:markdown:)` (AM:871-874) — the summary editor's `onSave`.
    /// DB first (editedAt = now), then the exported .md. No revision bump.
    pub fn save_edited_summary(self: &Rc<Self>, id: &str, md: &str) {
        let summary = ember_core::MeetingSummary { markdown: md.to_string(), edited_at: Some(SystemTime::now()), ..Default::default() };
        self.store.borrow_mut().save_summary(id, &summary);
        self.export_summary(id, md, None);
    }

    /// `exportedSummaryURL(for:)` (AM:878-884).
    pub fn exported_summary_url(&self, meeting: &Meeting) -> Option<PathBuf> {
        let folder = SettingsStore::export_folder();
        if folder.is_empty() {
            return None;
        }
        Some(
            PathBuf::from(folder)
                .join(SummaryExport::date_folder(meeting.created_at))
                .join(SummaryExport::file_name(&meeting.title, meeting.created_at)),
        )
    }

    /// `exportSummary(meetingId:markdown:title:)` (AM:987-994).
    fn export_summary(&self, id: &str, md: &str, title: Option<&str>) {
        let m = self.meeting(id);
        let title = title.map(str::to_string).or_else(|| m.as_ref().map(|m| m.title.clone())).unwrap_or_default();
        let created = m.as_ref().map(|m| m.created_at).unwrap_or_else(SystemTime::now);
        SummaryExport::write(md, &title, created, &tr("meeting.exportType"), &SettingsStore::export_folder());
    }

    /// `selectAdjacentMeeting(_:)` (AM:997-1003).
    pub fn select_adjacent_meeting(&self, delta: i64) {
        let list = self.meetings.get();
        self.route.set(AppRoute::Meetings);
        let cur = self
            .selected_meeting_id
            .get()
            .and_then(|id| list.iter().position(|m| m.id == id))
            .map(|i| i as i64);
        let Some(next) = Nav::adjacent_index(list.len() as i64, cur, delta) else { return };
        self.selected_meeting_id.set(Some(list[next as usize].id.clone()));
    }

    /// `requestDeleteSelected()` (AM:1005-1007).
    pub fn request_delete_selected(&self) {
        if let Some(id) = self.selected_meeting_id.get()
            && let Some(m) = self.meeting(&id)
        {
            self.deleting.set(Some(m));
        }
    }

    /// `meeting(_:)` (AM:1009-1011).
    pub fn meeting(&self, id: &str) -> Option<Meeting> {
        self.store.borrow().meetings().iter().find(|m| m.id == id).cloned()
    }

    /// `isProcessing(_:)` (AM:1013-1015).
    pub fn is_processing(&self, id: &str) -> bool {
        self.processing_ids.with(|s| s.contains(id))
    }

    /// `rename(_:to:)` (AM:1017-1021).
    pub fn rename(&self, id: &str, title: &str) {
        let trimmed = ember_core::swift_str::trim_wsnl(title);
        if !trimmed.is_empty() {
            self.store.borrow_mut().rename(id, trimmed);
        }
        self.renaming.set(None);
    }

    /// `setMeetingTemplate(_:templateId:)` (AM:1025-1028).
    pub fn set_meeting_template(&self, id: &str, template_id: &str) {
        self.store.borrow_mut().set_meeting_template(id, template_id);
        self.bump_revision();
    }

    /// `confirmDelete(_:)` (AM:1030-1035).
    pub fn confirm_delete(&self, id: &str) {
        self.remove_deferred(id);
        self.store.borrow_mut().delete(id);
        if self.selected_meeting_id.get().as_deref() == Some(id) {
            self.selected_meeting_id.set(None);
            self.route.set(AppRoute::Home);
        }
        self.deleting.set(None);
    }

    /// `defaultTitle(_:)` (AM:1039-1045).
    fn default_title(lang: AppLanguage) -> &'static str {
        match lang {
            AppLanguage::Ru => "Новая запись",
            AppLanguage::En => "New recording",
        }
    }

    fn bump_revision(&self) {
        self.revision.update(|r| *r += 1);
    }

    // ----- model downloads (Settings / Onboarding cards) -----

    /// `transcription.startDownload(_:)`.
    pub fn start_transcription_download(&self, id: &str) {
        self.asr.start_download(id);
    }
    /// `transcription.cancelDownload(_:)`.
    pub fn cancel_transcription_download(&self, id: &str) {
        self.asr.cancel_download(id);
    }
    /// `transcription.cancelAllDownloads()`.
    pub fn cancel_all_transcription_downloads(&self) {
        self.asr.cancel_all_downloads();
    }
    /// `transcription.delete(_:)`.
    pub fn delete_transcription_model(&self, id: &str) {
        self.asr.delete(id);
    }
    /// `transcription.refreshStates()`.
    pub fn refresh_transcription_states(&self) {
        self.asr.refresh_states();
    }
    /// `summary.startDownload(id:repoId:)`.
    pub fn start_summary_download(&self, id: &str, repo_id: &str) {
        self.summary.start_download(id, repo_id);
    }
    /// `summary.cancelDownload(id:repoId:)`.
    pub fn cancel_summary_download(&self, id: &str, repo_id: &str) {
        self.summary.cancel_download(id, repo_id);
    }
    /// `summary.cancelAllDownloads()`.
    pub fn cancel_all_summary_downloads(&self) {
        self.summary.cancel_all_downloads();
    }
    /// `summary.delete(id:repoId:)`.
    pub fn delete_summary_model(&self, id: &str, repo_id: &str) {
        self.summary.delete(id, repo_id);
    }
    /// `summary.refreshStates()`.
    pub fn refresh_summary_states(&self) {
        self.summary.refresh_states();
    }
}

impl Drop for AppModel {
    fn drop(&mut self) {
        let key = self.key;
        let _ = MODELS.try_with(|m| m.borrow_mut().remove(&key));
    }
}

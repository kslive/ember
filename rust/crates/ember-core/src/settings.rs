//! `Settings/SettingsStore.swift` (non-secret parts) + the catalogue of every `ember.*`
//! UserDefaults key (specs/08 §3). Cloud API keys live in `ember-store` (`SecretStore`,
//! accounts from [`CloudProvider::account`]); this module holds their model / region / engine.

use std::sync::Arc;

use crate::cloud::{CloudProvider, CloudRegion, SummaryEngine};
use crate::localization::{AppLanguage, LocaleManager};
use crate::models::{SummaryCatalog, TranscriptionCatalog};
use crate::prefs::{self, PrefsBackend};
use crate::summary_templates::SummaryTemplates;

/// Overlay local-model constants from `LiveContextLogic` (Summary/LiveContext.swift:27,34),
/// needed by `SettingsStore`; `ember-summary` re-uses them.
pub mod live_context_ids {
    /// Default catalog id of the overlay's local model (fast 1.7B, ~1 GB).
    pub const LOCAL_MODEL_ID: &str = "qwen3:1.7b-dwq";
    /// The ONLY local models the overlay may run, in preference order.
    pub const ALLOWED_LOCAL_IDS: [&str; 4] = ["qwen3:1.7b-dwq", "qwen3:1.7b", "qwen3:4b-2507", "qwen3:4b"];
}

use live_context_ids::{ALLOWED_LOCAL_IDS, LOCAL_MODEL_ID};

/// Every UserDefaults key Ember 1.7.1 reads or writes (specs/08 §3), for the crates that own
/// the corresponding feature. Types/defaults are documented in API.md.
pub mod keys {
    pub const ONBOARDED: &str = "ember.onboarded";
    pub const LANGUAGE: &str = "ember.language";
    pub const THEME: &str = "ember.theme";
    pub const ACCENT: &str = "ember.accent";
    pub const SIDEBAR_WIDTH: &str = "ember.sidebarWidth";
    pub const OVERLAY_MAX_HEIGHT: &str = "ember.overlay.maxHeight";
    pub const SUMMARY_MODEL: &str = "ember.summaryModel";
    pub const WHISPER_MODEL: &str = "ember.whisperModel";
    pub const TINY_ASR_LANGUAGE: &str = "ember.tinyASRLanguage";
    pub const AUTO_SUMMARY: &str = "ember.autoSummary";
    pub const NOTIFICATIONS: &str = "ember.notifications";
    pub const NOTIFY_ON_START: &str = "ember.notifyOnStart";
    pub const EXPORT_FOLDER: &str = "ember.exportFolder";
    pub const MIC_DEVICE: &str = "ember.micDevice";
    pub const SYSTEM_DEVICE: &str = "ember.systemDevice";
    pub const DEFERRED_PROCESSING: &str = "ember.deferredProcessing";
    pub const SUMMARY_TEMPLATE: &str = "ember.summaryTemplate";
    pub const CALENDAR_TITLES: &str = "ember.calendarTitles";
    pub const DEEPSEEK_MODEL: &str = "ember.deepseekModel";
    /// Ember 2.0 (cloud providers, see `cloud.rs`): `local` | `deepseek` | `glm`; absent on 1.x.
    pub const SUMMARY_ENGINE: &str = "ember.summaryEngine";
    /// Ember 2.0: chosen GLM model id (String, "" = auto).
    pub const GLM_MODEL: &str = "ember.glmModel";
    /// Ember 2.0: GLM key region — `cn` = open.bigmodel.cn, absent/"" = api.z.ai.
    pub const GLM_REGION: &str = "ember.glmRegion";
    pub const LIVE_OVERLAY: &str = "ember.liveOverlay";
    pub const LIVE_OVERLAY_MODEL: &str = "ember.liveOverlayModel";
    pub const LIVE_OVERLAY_LOCAL_MODEL: &str = "ember.liveOverlayLocalModel";
    pub const TEMPLATES_LANGUAGE: &str = "ember.templatesLanguage";
    pub const TEMPLATES_VERSION: &str = "ember.templatesVersion";
    pub const SEEDED_STARTER_TEMPLATES: &str = "ember.seededStarterTemplates.v1";
    pub const PURGED_DEMO: &str = "ember.purgedDemo";
    pub const LAUNCH_AT_LOGIN_DEFAULTED: &str = "ember.launchAtLoginDefaulted";
    /// Prefix of the per-account secret tombstone: `ember.secret.deleted.<account>`.
    pub const SECRET_DELETED_PREFIX: &str = "ember.secret.deleted.";
    pub const UPDATE_AUTO_UPDATE: &str = "ember.update.autoUpdate";
    /// Stored as a plist `<date>` (CFDate).
    pub const UPDATE_LAST_CHECK: &str = "ember.update.lastCheck";
    pub const UPDATE_PENDING_VERSION: &str = "ember.update.pending.version";
    pub const UPDATE_PENDING_PATH: &str = "ember.update.pending.path";
    pub const UPDATE_LAST_ANNOUNCED: &str = "ember.update.lastAnnounced";
    pub const UPDATE_NOTIFIED: &str = "ember.update.notified";
    /// Ember 2.0: opt-in read access of AI agents to meetings through the bundled `ember-mcp`
    /// helper (Bool, default false). The helper re-reads it on every tool call.
    pub const AGENT_ACCESS: &str = "ember.agentAccess";
}

/// TinyASR recognition language (`TinyASRLanguage`, persisted raw value).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TinyASRLanguage {
    Interface,
    Auto,
    En,
    Ru,
    Uk,
}

impl TinyASRLanguage {
    pub const ALL_CASES: [TinyASRLanguage; 5] =
        [TinyASRLanguage::Interface, TinyASRLanguage::Auto, TinyASRLanguage::En, TinyASRLanguage::Ru, TinyASRLanguage::Uk];

    pub fn raw_value(self) -> &'static str {
        match self {
            TinyASRLanguage::Interface => "interface",
            TinyASRLanguage::Auto => "auto",
            TinyASRLanguage::En => "en",
            TinyASRLanguage::Ru => "ru",
            TinyASRLanguage::Uk => "uk",
        }
    }

    pub fn from_raw(raw: &str) -> Option<TinyASRLanguage> {
        Self::ALL_CASES.into_iter().find(|l| l.raw_value() == raw)
    }

    /// `interface` → the UI language code (en/ru); `auto` → `None`; explicit → itself.
    pub fn language_code(self, interface_language: AppLanguage) -> Option<&'static str> {
        match self {
            TinyASRLanguage::Interface => Some(interface_language.raw_value()),
            TinyASRLanguage::Auto => None,
            TinyASRLanguage::En | TinyASRLanguage::Ru | TinyASRLanguage::Uk => Some(self.raw_value()),
        }
    }
}

/// Which property changed (the Swift `@Published` that fired); passed to observers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsField {
    SummaryModelId,
    WhisperModelId,
    TinyASRLanguage,
    CalendarTitlesEnabled,
    AutoSummary,
    NotificationsEnabled,
    NotifyOnStart,
    ExportFolderPath,
    PreferredMicUID,
    PreferredSystemUID,
    DeferredProcessing,
    SummaryTemplateId,
    DeepseekModel,
    SummaryEngine,
    GlmModel,
    GlmRegion,
    LiveOverlay,
    LiveOverlayModel,
    LiveOverlayLocalModel,
    AgentAccess,
}

type Observer = Box<dyn Fn(SettingsField)>;

/// User preferences persisted in UserDefaults (`SettingsStore`). Every setter writes through
/// immediately (Swift `didSet`, also when the value is unchanged) and then notifies observers.
pub struct SettingsStore {
    prefs: Arc<dyn PrefsBackend>,
    summary_model_id: String,
    whisper_model_id: String,
    tiny_asr_language: TinyASRLanguage,
    calendar_titles_enabled: bool,
    auto_summary: bool,
    notifications_enabled: bool,
    notify_on_start: bool,
    export_folder_path: String,
    preferred_mic_uid: String,
    preferred_system_uid: String,
    deferred_processing: bool,
    summary_template_id: String,
    deepseek_model: String,
    summary_engine: String,
    glm_model: String,
    glm_region: String,
    live_overlay: bool,
    live_overlay_model: String,
    live_overlay_local_model: String,
    agent_access: bool,
    observers: Vec<Observer>,
}

macro_rules! string_prop {
    ($get:ident, $set:ident, $key:expr, $field:ident) => {
        pub fn $get(&self) -> &str {
            &self.$get
        }
        pub fn $set(&mut self, v: impl Into<String>) {
            self.$get = v.into();
            self.prefs.set_string($key, &self.$get);
            self.notify(SettingsField::$field);
        }
    };
}

macro_rules! bool_prop {
    ($get:ident, $set:ident, $key:expr, $field:ident) => {
        pub fn $get(&self) -> bool {
            self.$get
        }
        pub fn $set(&mut self, v: bool) {
            self.$get = v;
            self.prefs.set_bool($key, v);
            self.notify(SettingsField::$field);
        }
    };
}

impl SettingsStore {
    pub const SUMMARY_KEY: &'static str = keys::SUMMARY_MODEL;
    pub const WHISPER_KEY: &'static str = keys::WHISPER_MODEL;
    pub const TINY_ASR_LANGUAGE_KEY: &'static str = keys::TINY_ASR_LANGUAGE;
    pub const AUTO_SUMMARY_KEY: &'static str = keys::AUTO_SUMMARY;
    pub const NOTIFICATIONS_KEY: &'static str = keys::NOTIFICATIONS;
    pub const NOTIFY_ON_START_KEY: &'static str = keys::NOTIFY_ON_START;
    pub const EXPORT_FOLDER_KEY: &'static str = keys::EXPORT_FOLDER;
    pub const MIC_DEVICE_KEY: &'static str = keys::MIC_DEVICE;
    pub const SYSTEM_DEVICE_KEY: &'static str = keys::SYSTEM_DEVICE;
    pub const DEFERRED_PROCESSING_KEY: &'static str = keys::DEFERRED_PROCESSING;
    pub const SUMMARY_TEMPLATE_KEY: &'static str = keys::SUMMARY_TEMPLATE;
    pub const CALENDAR_TITLES_KEY: &'static str = keys::CALENDAR_TITLES;
    pub const DEEPSEEK_MODEL_KEY: &'static str = keys::DEEPSEEK_MODEL;
    pub const SUMMARY_ENGINE_KEY: &'static str = keys::SUMMARY_ENGINE;
    pub const GLM_MODEL_KEY: &'static str = keys::GLM_MODEL;
    pub const GLM_REGION_KEY: &'static str = keys::GLM_REGION;
    pub const LIVE_OVERLAY_KEY: &'static str = keys::LIVE_OVERLAY;
    pub const LIVE_OVERLAY_MODEL_KEY: &'static str = keys::LIVE_OVERLAY_MODEL;
    pub const LIVE_OVERLAY_LOCAL_MODEL_KEY: &'static str = keys::LIVE_OVERLAY_LOCAL_MODEL;
    pub const AGENT_ACCESS_KEY: &'static str = keys::AGENT_ACCESS;

    /// `SettingsStore.init()` on `UserDefaults.standard`.
    pub fn new() -> SettingsStore {
        Self::with_prefs(prefs::standard())
    }

    /// `init()` against an explicit backend. Defaults: SettingsStore.swift:117-135.
    pub fn with_prefs(p: Arc<dyn PrefsBackend>) -> SettingsStore {
        let s = |k: &str| p.string(k);
        let b = |k: &str, d: bool| p.bool(k).unwrap_or(d);
        SettingsStore {
            summary_model_id: s(Self::SUMMARY_KEY).unwrap_or_else(|| Self::default_summary_model_id(&*p).into()),
            whisper_model_id: s(Self::WHISPER_KEY).unwrap_or_else(|| TranscriptionCatalog::DEFAULT_ID.into()),
            tiny_asr_language: stored_tiny_asr_language(&*p),
            auto_summary: b(Self::AUTO_SUMMARY_KEY, true),
            notifications_enabled: b(Self::NOTIFICATIONS_KEY, true),
            notify_on_start: b(Self::NOTIFY_ON_START_KEY, true),
            export_folder_path: s(Self::EXPORT_FOLDER_KEY).unwrap_or_else(Self::default_export_folder),
            preferred_mic_uid: s(Self::MIC_DEVICE_KEY).unwrap_or_default(),
            preferred_system_uid: s(Self::SYSTEM_DEVICE_KEY).unwrap_or_default(),
            deferred_processing: b(Self::DEFERRED_PROCESSING_KEY, false),
            summary_template_id: s(Self::SUMMARY_TEMPLATE_KEY).unwrap_or_else(|| SummaryTemplates::STANDARD_ID.into()),
            calendar_titles_enabled: b(Self::CALENDAR_TITLES_KEY, false),
            deepseek_model: s(Self::DEEPSEEK_MODEL_KEY).unwrap_or_default(),
            summary_engine: s(Self::SUMMARY_ENGINE_KEY).unwrap_or_default(),
            glm_model: s(Self::GLM_MODEL_KEY).unwrap_or_default(),
            glm_region: s(Self::GLM_REGION_KEY).unwrap_or_default(),
            live_overlay: b(Self::LIVE_OVERLAY_KEY, false),
            live_overlay_model: s(Self::LIVE_OVERLAY_MODEL_KEY).unwrap_or_else(|| "auto".into()),
            live_overlay_local_model: s(Self::LIVE_OVERLAY_LOCAL_MODEL_KEY).unwrap_or_else(|| LOCAL_MODEL_ID.into()),
            agent_access: b(Self::AGENT_ACCESS_KEY, false),
            observers: Vec::new(),
            prefs: p,
        }
    }

    /// Registers a change observer (the `objectWillChange`/`@Published` signal).
    pub fn observe(&mut self, f: impl Fn(SettingsField) + 'static) {
        self.observers.push(Box::new(f));
    }

    fn notify(&self, field: SettingsField) {
        for o in &self.observers {
            o(field);
        }
    }

    string_prop!(summary_model_id, set_summary_model_id, Self::SUMMARY_KEY, SummaryModelId);
    string_prop!(whisper_model_id, set_whisper_model_id, Self::WHISPER_KEY, WhisperModelId);
    bool_prop!(calendar_titles_enabled, set_calendar_titles_enabled, Self::CALENDAR_TITLES_KEY, CalendarTitlesEnabled);
    bool_prop!(auto_summary, set_auto_summary, Self::AUTO_SUMMARY_KEY, AutoSummary);
    bool_prop!(notifications_enabled, set_notifications_enabled, Self::NOTIFICATIONS_KEY, NotificationsEnabled);
    bool_prop!(notify_on_start, set_notify_on_start, Self::NOTIFY_ON_START_KEY, NotifyOnStart);
    string_prop!(export_folder_path, set_export_folder_path, Self::EXPORT_FOLDER_KEY, ExportFolderPath);
    string_prop!(preferred_mic_uid, set_preferred_mic_uid, Self::MIC_DEVICE_KEY, PreferredMicUID);
    string_prop!(preferred_system_uid, set_preferred_system_uid, Self::SYSTEM_DEVICE_KEY, PreferredSystemUID);
    bool_prop!(deferred_processing, set_deferred_processing, Self::DEFERRED_PROCESSING_KEY, DeferredProcessing);
    string_prop!(summary_template_id, set_summary_template_id, Self::SUMMARY_TEMPLATE_KEY, SummaryTemplateId);
    string_prop!(deepseek_model, set_deepseek_model, Self::DEEPSEEK_MODEL_KEY, DeepseekModel);
    string_prop!(glm_model, set_glm_model, Self::GLM_MODEL_KEY, GlmModel);
    bool_prop!(live_overlay, set_live_overlay, Self::LIVE_OVERLAY_KEY, LiveOverlay);
    string_prop!(live_overlay_model, set_live_overlay_model, Self::LIVE_OVERLAY_MODEL_KEY, LiveOverlayModel);
    string_prop!(
        live_overlay_local_model,
        set_live_overlay_local_model,
        Self::LIVE_OVERLAY_LOCAL_MODEL_KEY,
        LiveOverlayLocalModel
    );
    bool_prop!(agent_access, set_agent_access, Self::AGENT_ACCESS_KEY, AgentAccess);

    pub fn tiny_asr_language(&self) -> TinyASRLanguage {
        self.tiny_asr_language
    }

    pub fn set_tiny_asr_language(&mut self, v: TinyASRLanguage) {
        self.tiny_asr_language = v;
        self.prefs.set_string(Self::TINY_ASR_LANGUAGE_KEY, v.raw_value());
        self.notify(SettingsField::TinyASRLanguage);
    }

    // MARK: cloud providers (Ember 2.0, `cloud.rs`)

    /// Chosen model id of `p` ("" = auto).
    pub fn cloud_model(&self, p: CloudProvider) -> &str {
        match p {
            CloudProvider::DeepSeek => self.deepseek_model(),
            CloudProvider::Glm => self.glm_model(),
        }
    }

    pub fn set_cloud_model(&mut self, p: CloudProvider, v: impl Into<String>) {
        match p {
            CloudProvider::DeepSeek => self.set_deepseek_model(v),
            CloudProvider::Glm => self.set_glm_model(v),
        }
    }

    /// Region of `p`'s key (DeepSeek: always global).
    pub fn cloud_region(&self, p: CloudProvider) -> CloudRegion {
        match p {
            CloudProvider::DeepSeek => CloudRegion::Global,
            CloudProvider::Glm => CloudRegion::from_raw(&self.glm_region),
        }
    }

    /// Stores the region of `p`'s key (no-op for DeepSeek).
    pub fn set_cloud_region(&mut self, p: CloudProvider, r: CloudRegion) {
        if p == CloudProvider::Glm {
            self.glm_region = r.raw_value().into();
            self.prefs.set_string(Self::GLM_REGION_KEY, &self.glm_region);
            self.notify(SettingsField::GlmRegion);
        }
    }

    /// Where summaries are generated ([`SummaryEngine::resolve`]; `has_key` = secret present).
    pub fn summary_engine(&self, has_key: impl Fn(CloudProvider) -> bool) -> SummaryEngine {
        SummaryEngine::resolve(Some(&self.summary_engine), has_key)
    }

    pub fn set_summary_engine(&mut self, e: SummaryEngine) {
        self.summary_engine = e.raw_value().into();
        self.prefs.set_string(Self::SUMMARY_ENGINE_KEY, &self.summary_engine);
        self.notify(SettingsField::SummaryEngine);
    }

    // MARK: static getters (read `UserDefaults.standard` directly)

    /// Meeting titles from Apple Calendar (opt-in; default off).
    pub fn calendar_titles_on() -> bool {
        prefs::standard().bool(Self::CALENDAR_TITLES_KEY).unwrap_or(false)
    }

    /// Chosen model id of `p`, or `None` when none stored / empty.
    pub fn cloud_model_id(p: CloudProvider) -> Option<String> {
        prefs::standard().string(p.model_key()).filter(|v| !v.is_empty())
    }

    /// Region of `p`'s stored key.
    pub fn cloud_region_static(p: CloudProvider) -> CloudRegion {
        match p {
            CloudProvider::DeepSeek => CloudRegion::Global,
            CloudProvider::Glm => CloudRegion::from_raw(&prefs::standard().string(Self::GLM_REGION_KEY).unwrap_or_default()),
        }
    }

    /// The cloud provider summaries (and the live overlay's cloud route) use right now, or
    /// `None` = local. `has_key` = "the provider's secret is stored".
    pub fn active_cloud_provider(has_key: impl Fn(CloudProvider) -> bool) -> Option<CloudProvider> {
        SummaryEngine::active_cloud(prefs::standard().string(Self::SUMMARY_ENGINE_KEY).as_deref(), has_key)
    }

    /// Stored summary model id if it is in the catalog, else the default.
    pub fn current_summary_model_id() -> String {
        let p = prefs::standard();
        let stored = p.string(Self::SUMMARY_KEY).unwrap_or_else(|| Self::default_summary_model_id(&*p).into());
        if SummaryCatalog::spec(&stored).is_some() { stored } else { Self::default_summary_model_id(&*p).into() }
    }

    /// Implicit summary model when none is stored. New installs get [`SummaryCatalog::DEFAULT_ID`]
    /// (Qwen3.5 4B in the Rust port); an already-onboarded install that never stored a choice
    /// keeps Swift 1.7.1's default (Qwen3 4B 2507) so the default change never switches existing
    /// users to a model they have not downloaded.
    pub fn default_summary_model_id(p: &dyn PrefsBackend) -> &'static str {
        if p.bool(keys::ONBOARDED).unwrap_or(false) { SummaryCatalog::SWIFT_DEFAULT_ID } else { SummaryCatalog::DEFAULT_ID }
    }

    /// Stored transcription model id (any engine) if it is in the catalog, else the default.
    pub fn current_whisper_model_id() -> String {
        let stored =
            prefs::standard().string(Self::WHISPER_KEY).unwrap_or_else(|| TranscriptionCatalog::DEFAULT_ID.into());
        if TranscriptionCatalog::spec(&stored).is_some() { stored } else { TranscriptionCatalog::DEFAULT_ID.into() }
    }

    /// The TinyASR language code, `None` selecting automatic detection.
    pub fn current_tiny_asr_language() -> Option<&'static str> {
        let p = prefs::standard();
        stored_tiny_asr_language(&*p).language_code(AppLanguage::current_in(&*p))
    }

    pub fn notifications_on() -> bool {
        prefs::standard().bool(Self::NOTIFICATIONS_KEY).unwrap_or(true)
    }

    pub fn notify_on_start_on() -> bool {
        prefs::standard().bool(Self::NOTIFY_ON_START_KEY).unwrap_or(true)
    }

    pub fn auto_summary_on() -> bool {
        prefs::standard().bool(Self::AUTO_SUMMARY_KEY).unwrap_or(true)
    }

    pub fn deferred_processing_on() -> bool {
        prefs::standard().bool(Self::DEFERRED_PROCESSING_KEY).unwrap_or(false)
    }

    pub fn live_overlay_on() -> bool {
        prefs::standard().bool(Self::LIVE_OVERLAY_KEY).unwrap_or(false)
    }

    /// Overlay model route ("auto" / "cloud" / "local"); unknown values → "auto".
    pub fn live_overlay_model_route() -> String {
        let v = prefs::standard().string(Self::LIVE_OVERLAY_MODEL_KEY).unwrap_or_else(|| "auto".into());
        if ["auto", "cloud", "local"].contains(&v.as_str()) { v } else { "auto".into() }
    }

    /// The overlay's local model pick, validated against the allowed list.
    pub fn live_overlay_local_model_id() -> String {
        let v = prefs::standard().string(Self::LIVE_OVERLAY_LOCAL_MODEL_KEY).unwrap_or_else(|| LOCAL_MODEL_ID.into());
        if ALLOWED_LOCAL_IDS.contains(&v.as_str()) { v } else { LOCAL_MODEL_ID.into() }
    }

    /// Default summary template id (`standard` also when stored "").
    pub fn current_summary_template_id() -> String {
        let v = prefs::standard().string(Self::SUMMARY_TEMPLATE_KEY).unwrap_or_default();
        if v.is_empty() { SummaryTemplates::STANDARD_ID.into() } else { v }
    }

    /// Preferred microphone device UID, or `None` for the system default.
    pub fn preferred_mic_uid_static() -> Option<String> {
        prefs::standard().string(Self::MIC_DEVICE_KEY).filter(|v| !v.is_empty())
    }

    /// `~/Documents/Ember` (flavor dir name; `~/Documents/Ember RS` in dev builds).
    pub fn default_export_folder() -> String {
        ember_platform::paths::default_export_dir().to_string_lossy().into_owned()
    }

    /// Chosen export folder (falls back to the default also when stored "").
    pub fn export_folder() -> String {
        let v = prefs::standard().string(Self::EXPORT_FOLDER_KEY).unwrap_or_default();
        if v.is_empty() { Self::default_export_folder() } else { v }
    }
}

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new()
    }
}

fn stored_tiny_asr_language(p: &dyn PrefsBackend) -> TinyASRLanguage {
    p.string(SettingsStore::TINY_ASR_LANGUAGE_KEY).as_deref().and_then(TinyASRLanguage::from_raw).unwrap_or(TinyASRLanguage::Interface)
}

/// Keeps `LocaleManager::STORAGE_KEY` and the key catalogue in sync.
const _: () = assert!(LocaleManager::STORAGE_KEY.len() == keys::LANGUAGE.len());

#[cfg(test)]
mod tests {
    //! SettingsStoreTests.swift (non-secret parts) + SummaryLogicTests auto-summary cases.
    use super::*;
    use crate::prefs::{MemoryPrefs, with_backend};

    fn run(f: impl FnOnce(&MemoryPrefs)) {
        with_backend(Arc::new(MemoryPrefs::new()), f);
    }

    #[test]
    fn test_notifications_defaults_on() {
        run(|p| {
            p.remove(SettingsStore::NOTIFICATIONS_KEY);
            assert!(SettingsStore::notifications_on());
        });
    }

    #[test]
    fn test_notifications_reads_stored() {
        run(|p| {
            p.set_bool(SettingsStore::NOTIFICATIONS_KEY, false);
            assert!(!SettingsStore::notifications_on());
        });
    }

    #[test]
    fn test_notify_on_start_defaults_on() {
        run(|p| {
            p.remove(SettingsStore::NOTIFY_ON_START_KEY);
            assert!(SettingsStore::notify_on_start_on());
        });
    }

    #[test]
    fn test_notify_on_start_reads_stored() {
        run(|p| {
            p.set_bool(SettingsStore::NOTIFY_ON_START_KEY, false);
            assert!(!SettingsStore::notify_on_start_on());
        });
    }

    #[test]
    fn test_preferred_mic_uid_nil_when_unset() {
        run(|p| {
            p.remove(SettingsStore::MIC_DEVICE_KEY);
            assert_eq!(SettingsStore::preferred_mic_uid_static(), None);
        });
    }

    #[test]
    fn test_preferred_mic_uid_nil_when_empty() {
        run(|p| {
            p.set_string(SettingsStore::MIC_DEVICE_KEY, "");
            assert_eq!(SettingsStore::preferred_mic_uid_static(), None);
        });
    }

    #[test]
    fn test_preferred_mic_uid_reads_value() {
        run(|p| {
            p.set_string(SettingsStore::MIC_DEVICE_KEY, "BuiltInMicrophoneDevice");
            assert_eq!(SettingsStore::preferred_mic_uid_static().as_deref(), Some("BuiltInMicrophoneDevice"));
        });
    }

    #[test]
    fn test_export_folder_defaults_to_documents_ember_subfolder() {
        run(|p| {
            p.remove(SettingsStore::EXPORT_FOLDER_KEY);
            assert_eq!(SettingsStore::export_folder(), SettingsStore::default_export_folder());
            // Flavor-aware: prod "/Documents/Ember", dev "/Documents/Ember RS".
            let suffix = format!("/Documents/{}", ember_platform::flavor::identity().dir_name);
            assert!(SettingsStore::default_export_folder().ends_with(&suffix));
        });
    }

    #[test]
    fn test_export_folder_reads_stored() {
        run(|p| {
            p.set_string(SettingsStore::EXPORT_FOLDER_KEY, "/tmp/ember-export");
            assert_eq!(SettingsStore::export_folder(), "/tmp/ember-export");
        });
    }

    #[test]
    fn test_current_summary_model_id_valid() {
        run(|p| {
            p.set_string(SettingsStore::SUMMARY_KEY, SummaryCatalog::DEFAULT_ID);
            assert_eq!(SettingsStore::current_summary_model_id(), SummaryCatalog::DEFAULT_ID);
        });
    }

    #[test]
    fn test_current_summary_model_id_garbage_falls_back_to_default() {
        run(|p| {
            p.set_string(SettingsStore::SUMMARY_KEY, "nonsense-model-id");
            assert_eq!(SettingsStore::current_summary_model_id(), SummaryCatalog::DEFAULT_ID);
        });
    }

    #[test]
    fn test_current_summary_model_id_unset_is_default() {
        run(|p| {
            p.remove(SettingsStore::SUMMARY_KEY);
            assert_eq!(SettingsStore::current_summary_model_id(), SummaryCatalog::DEFAULT_ID);
        });
    }

    #[test]
    fn test_summary_default_new_install_vs_existing_user() {
        run(|p| {
            p.remove(SettingsStore::SUMMARY_KEY);
            p.remove(keys::ONBOARDED);
            assert_eq!(SettingsStore::current_summary_model_id(), "qwen3.5:4b");
            assert_eq!(SettingsStore::new().summary_model_id(), "qwen3.5:4b");
            // Already onboarded (Swift 1.7.1 / earlier 2.0 build) with nothing stored: no switch.
            p.set_bool(keys::ONBOARDED, true);
            assert_eq!(SettingsStore::current_summary_model_id(), "qwen3:4b-2507");
            assert_eq!(SettingsStore::new().summary_model_id(), "qwen3:4b-2507");
            // An explicit choice always wins.
            p.set_string(SettingsStore::SUMMARY_KEY, "qwen3:1.7b");
            assert_eq!(SettingsStore::current_summary_model_id(), "qwen3:1.7b");
        });
    }

    #[test]
    fn test_current_whisper_model_id_garbage_falls_back_to_default() {
        run(|p| {
            p.set_string(SettingsStore::WHISPER_KEY, "nonsense");
            assert_eq!(SettingsStore::current_whisper_model_id(), TranscriptionCatalog::DEFAULT_ID);
        });
    }

    #[test]
    fn test_tiny_asr_language_persists_and_handles_invalid_values() {
        run(|p| {
            p.remove(SettingsStore::TINY_ASR_LANGUAGE_KEY);
            let mut settings = SettingsStore::new();
            assert_eq!(settings.tiny_asr_language(), TinyASRLanguage::Interface);

            settings.set_tiny_asr_language(TinyASRLanguage::Uk);
            assert_eq!(p.string(SettingsStore::TINY_ASR_LANGUAGE_KEY).as_deref(), Some("uk"));
            assert_eq!(SettingsStore::new().tiny_asr_language(), TinyASRLanguage::Uk);
            assert_eq!(SettingsStore::current_tiny_asr_language(), Some("uk"));

            settings.set_tiny_asr_language(TinyASRLanguage::Auto);
            assert_eq!(SettingsStore::current_tiny_asr_language(), None);

            p.set_string(SettingsStore::TINY_ASR_LANGUAGE_KEY, "unsupported");
            assert_eq!(SettingsStore::new().tiny_asr_language(), TinyASRLanguage::Interface);
        });
    }

    #[test]
    fn test_tiny_asr_language_maps_interface_and_explicit_codes() {
        use AppLanguage::{En, Ru};
        assert_eq!(TinyASRLanguage::Interface.language_code(En), Some("en"));
        assert_eq!(TinyASRLanguage::Interface.language_code(Ru), Some("ru"));
        assert_eq!(TinyASRLanguage::Auto.language_code(Ru), None);
        assert_eq!(TinyASRLanguage::En.language_code(Ru), Some("en"));
        assert_eq!(TinyASRLanguage::Ru.language_code(En), Some("ru"));
        assert_eq!(TinyASRLanguage::Uk.language_code(En), Some("uk"));
    }

    #[test]
    fn test_deferred_processing_defaults_off() {
        run(|p| {
            p.remove(SettingsStore::DEFERRED_PROCESSING_KEY);
            assert!(!SettingsStore::deferred_processing_on());
        });
    }

    #[test]
    fn test_deferred_processing_reads_stored() {
        run(|p| {
            p.set_bool(SettingsStore::DEFERRED_PROCESSING_KEY, true);
            assert!(SettingsStore::deferred_processing_on());
        });
    }

    /// SummaryLogicTests.testAutoSummaryDefaultsOn.
    #[test]
    fn test_auto_summary_defaults_on() {
        run(|p| {
            p.remove(SettingsStore::AUTO_SUMMARY_KEY);
            assert!(SettingsStore::auto_summary_on(), "auto-summary must default to ON");
        });
    }

    /// SummaryLogicTests.testAutoSummaryReadsStoredValue.
    #[test]
    fn test_auto_summary_reads_stored_value() {
        run(|p| {
            p.set_bool(SettingsStore::AUTO_SUMMARY_KEY, false);
            assert!(!SettingsStore::auto_summary_on());
            p.set_bool(SettingsStore::AUTO_SUMMARY_KEY, true);
            assert!(SettingsStore::auto_summary_on());
            p.remove(SettingsStore::AUTO_SUMMARY_KEY);
        });
    }

    #[test]
    fn init_defaults_match_swift() {
        run(|_| {
            let s = SettingsStore::new();
            // Fresh install (not onboarded): the Rust port's default (Swift: qwen3:4b-2507).
            assert_eq!(s.summary_model_id(), "qwen3.5:4b");
            assert_eq!(s.whisper_model_id(), "tinyasr-en-ru-uk");
            assert!(s.auto_summary() && s.notifications_enabled() && s.notify_on_start());
            assert!(!s.deferred_processing() && !s.calendar_titles_enabled() && !s.live_overlay());
            assert_eq!(s.export_folder_path(), SettingsStore::default_export_folder());
            assert_eq!(s.preferred_mic_uid(), "");
            assert_eq!(s.summary_template_id(), "standard");
            assert_eq!(s.deepseek_model(), "");
            assert_eq!(s.live_overlay_model(), "auto");
            assert_eq!(s.live_overlay_local_model(), "qwen3:1.7b-dwq");
        });
    }

    #[test]
    fn setters_write_cf_types_and_notify() {
        let mem = Arc::new(MemoryPrefs::new());
        let mut s = SettingsStore::with_prefs(mem.clone());
        let fired = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let f = fired.clone();
        s.observe(move |field| f.borrow_mut().push(field));
        s.set_auto_summary(false);
        s.set_export_folder_path("/tmp/x");
        assert_eq!(mem.value(SettingsStore::AUTO_SUMMARY_KEY), Some(crate::prefs::PrefValue::Bool(false)));
        assert_eq!(mem.value(SettingsStore::EXPORT_FOLDER_KEY), Some(crate::prefs::PrefValue::String("/tmp/x".into())));
        assert_eq!(*fired.borrow(), vec![SettingsField::AutoSummary, SettingsField::ExportFolderPath]);
    }

    #[test]
    fn overlay_route_and_local_model_validation() {
        run(|p| {
            assert_eq!(SettingsStore::live_overlay_model_route(), "auto");
            p.set_string(SettingsStore::LIVE_OVERLAY_MODEL_KEY, "cloud");
            assert_eq!(SettingsStore::live_overlay_model_route(), "cloud");
            p.set_string(SettingsStore::LIVE_OVERLAY_MODEL_KEY, "bogus");
            assert_eq!(SettingsStore::live_overlay_model_route(), "auto");
            p.set_string(SettingsStore::LIVE_OVERLAY_LOCAL_MODEL_KEY, "qwen3:8b");
            assert_eq!(SettingsStore::live_overlay_local_model_id(), "qwen3:1.7b-dwq");
            p.set_string(SettingsStore::LIVE_OVERLAY_LOCAL_MODEL_KEY, "qwen3:4b");
            assert_eq!(SettingsStore::live_overlay_local_model_id(), "qwen3:4b");
            p.set_string(SettingsStore::SUMMARY_TEMPLATE_KEY, "");
            assert_eq!(SettingsStore::current_summary_template_id(), "standard");
            p.set_string(SettingsStore::DEEPSEEK_MODEL_KEY, "");
            assert_eq!(SettingsStore::cloud_model_id(CloudProvider::DeepSeek), None);
            p.set_string(SettingsStore::DEEPSEEK_MODEL_KEY, "deepseek-chat");
            assert_eq!(SettingsStore::cloud_model_id(CloudProvider::DeepSeek).as_deref(), Some("deepseek-chat"));
        });
    }

    /// 2.0 cloud keys are additive: a 1.x defaults domain (only `ember.deepseekModel`) keeps
    /// DeepSeek active when its key exists, and nothing is written until the user acts.
    #[test]
    fn cloud_provider_settings_are_additive_and_migrate_1x() {
        run(|p| {
            p.set_string(SettingsStore::DEEPSEEK_MODEL_KEY, "deepseek-chat");
            let ds_key = |c: CloudProvider| c == CloudProvider::DeepSeek;
            assert_eq!(SettingsStore::active_cloud_provider(ds_key), Some(CloudProvider::DeepSeek));
            assert_eq!(SettingsStore::active_cloud_provider(|_| false), None);
            let s = SettingsStore::new();
            assert_eq!(s.summary_engine(ds_key), SummaryEngine::Cloud(CloudProvider::DeepSeek));
            assert_eq!(s.cloud_model(CloudProvider::DeepSeek), "deepseek-chat");
            assert_eq!(s.cloud_model(CloudProvider::Glm), "");
            assert_eq!(s.cloud_region(CloudProvider::Glm), CloudRegion::Global);
            assert_eq!(p.string(SettingsStore::SUMMARY_ENGINE_KEY), None, "reading never writes");
            assert_eq!(SettingsStore::cloud_model_id(CloudProvider::Glm), None);
            assert_eq!(SettingsStore::cloud_region_static(CloudProvider::Glm), CloudRegion::Global);
        });
    }

    #[test]
    fn cloud_setters_persist_and_notify() {
        let mem = Arc::new(MemoryPrefs::new());
        let mut s = SettingsStore::with_prefs(mem.clone());
        let fired = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let f = fired.clone();
        s.observe(move |field| f.borrow_mut().push(field));
        s.set_summary_engine(SummaryEngine::Cloud(CloudProvider::Glm));
        s.set_cloud_model(CloudProvider::Glm, "glm-5.3-flash");
        s.set_cloud_region(CloudProvider::Glm, CloudRegion::China);
        s.set_cloud_region(CloudProvider::DeepSeek, CloudRegion::China); // no-op
        s.set_summary_engine(SummaryEngine::Local);
        assert_eq!(mem.string(SettingsStore::SUMMARY_ENGINE_KEY).as_deref(), Some("local"));
        assert_eq!(mem.string(SettingsStore::GLM_MODEL_KEY).as_deref(), Some("glm-5.3-flash"));
        assert_eq!(mem.string(SettingsStore::GLM_REGION_KEY).as_deref(), Some("cn"));
        assert_eq!(mem.string(SettingsStore::DEEPSEEK_MODEL_KEY), None);
        assert_eq!(
            *fired.borrow(),
            vec![SettingsField::SummaryEngine, SettingsField::GlmModel, SettingsField::GlmRegion, SettingsField::SummaryEngine]
        );
        let again = SettingsStore::with_prefs(mem);
        assert_eq!(again.summary_engine(|_| true), SummaryEngine::Local);
        assert_eq!(again.cloud_region(CloudProvider::Glm), CloudRegion::China);
    }
}

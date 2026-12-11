//! `Settings/SettingsStore.swift` (non-secret parts) + the catalogue of every `ember.*`
//! UserDefaults key (specs/08 §3). The DeepSeek key itself lives in `ember-store`
//! (`SecretStore`); this module exports the account name and the model key it must clear.

use std::sync::Arc;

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

    /// `interface` → en/ru UI code (zh → `None` = auto); `auto` → `None`; explicit → itself.
    pub fn language_code(self, interface_language: AppLanguage) -> Option<&'static str> {
        match self {
            TinyASRLanguage::Interface => matches!(interface_language, AppLanguage::En | AppLanguage::Ru)
                .then(|| interface_language.raw_value()),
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
    LiveOverlay,
    LiveOverlayModel,
    LiveOverlayLocalModel,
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
    live_overlay: bool,
    live_overlay_model: String,
    live_overlay_local_model: String,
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
    pub const LIVE_OVERLAY_KEY: &'static str = keys::LIVE_OVERLAY;
    pub const LIVE_OVERLAY_MODEL_KEY: &'static str = keys::LIVE_OVERLAY_MODEL;
    pub const LIVE_OVERLAY_LOCAL_MODEL_KEY: &'static str = keys::LIVE_OVERLAY_LOCAL_MODEL;
    /// SecretStore account of the DeepSeek API key (the key functions live in `ember-store`;
    /// deleting the key must also remove [`Self::DEEPSEEK_MODEL_KEY`]).
    pub const DEEPSEEK_ACCOUNT: &'static str = "deepseek-api-key";

    /// `SettingsStore.init()` on `UserDefaults.standard`.
    pub fn new() -> SettingsStore {
        Self::with_prefs(prefs::standard())
    }

    /// `init()` against an explicit backend. Defaults: SettingsStore.swift:117-135.
    pub fn with_prefs(p: Arc<dyn PrefsBackend>) -> SettingsStore {
        let s = |k: &str| p.string(k);
        let b = |k: &str, d: bool| p.bool(k).unwrap_or(d);
        SettingsStore {
            summary_model_id: s(Self::SUMMARY_KEY).unwrap_or_else(|| SummaryCatalog::DEFAULT_ID.into()),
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
            live_overlay: b(Self::LIVE_OVERLAY_KEY, false),
            live_overlay_model: s(Self::LIVE_OVERLAY_MODEL_KEY).unwrap_or_else(|| "auto".into()),
            live_overlay_local_model: s(Self::LIVE_OVERLAY_LOCAL_MODEL_KEY).unwrap_or_else(|| LOCAL_MODEL_ID.into()),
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
    bool_prop!(live_overlay, set_live_overlay, Self::LIVE_OVERLAY_KEY, LiveOverlay);
    string_prop!(live_overlay_model, set_live_overlay_model, Self::LIVE_OVERLAY_MODEL_KEY, LiveOverlayModel);
    string_prop!(
        live_overlay_local_model,
        set_live_overlay_local_model,
        Self::LIVE_OVERLAY_LOCAL_MODEL_KEY,
        LiveOverlayLocalModel
    );

    pub fn tiny_asr_language(&self) -> TinyASRLanguage {
        self.tiny_asr_language
    }

    pub fn set_tiny_asr_language(&mut self, v: TinyASRLanguage) {
        self.tiny_asr_language = v;
        self.prefs.set_string(Self::TINY_ASR_LANGUAGE_KEY, v.raw_value());
        self.notify(SettingsField::TinyASRLanguage);
    }

    // MARK: static getters (read `UserDefaults.standard` directly)

    /// Meeting titles from Apple Calendar (opt-in; default off).
    pub fn calendar_titles_on() -> bool {
        prefs::standard().bool(Self::CALENDAR_TITLES_KEY).unwrap_or(false)
    }

    /// Chosen DeepSeek model id, or `None` when none stored / empty.
    pub fn deepseek_model_id() -> Option<String> {
        prefs::standard().string(Self::DEEPSEEK_MODEL_KEY).filter(|v| !v.is_empty())
    }

    /// Stored summary model id if it is in the catalog, else the default.
    pub fn current_summary_model_id() -> String {
        let stored = prefs::standard().string(Self::SUMMARY_KEY).unwrap_or_else(|| SummaryCatalog::DEFAULT_ID.into());
        if SummaryCatalog::spec(&stored).is_some() { stored } else { SummaryCatalog::DEFAULT_ID.into() }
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
        use AppLanguage::{En, Ru, Zh};
        assert_eq!(TinyASRLanguage::Interface.language_code(En), Some("en"));
        assert_eq!(TinyASRLanguage::Interface.language_code(Ru), Some("ru"));
        assert_eq!(TinyASRLanguage::Interface.language_code(Zh), None);
        assert_eq!(TinyASRLanguage::Auto.language_code(Ru), None);
        assert_eq!(TinyASRLanguage::En.language_code(Ru), Some("en"));
        assert_eq!(TinyASRLanguage::Ru.language_code(En), Some("ru"));
        assert_eq!(TinyASRLanguage::Uk.language_code(Zh), Some("uk"));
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
            assert_eq!(s.summary_model_id(), "qwen3:4b-2507");
            assert_eq!(s.whisper_model_id(), "openai_whisper-large-v3_turbo");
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
            assert_eq!(SettingsStore::deepseek_model_id(), None);
            p.set_string(SettingsStore::DEEPSEEK_MODEL_KEY, "deepseek-chat");
            assert_eq!(SettingsStore::deepseek_model_id().as_deref(), Some("deepseek-chat"));
        });
    }
}

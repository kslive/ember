//! Fixture backend + deps for previews, the visual-diff catalog and UI tests (mirrors
//! rust/tools/swiftui-ref-settings/Sources/{Cases,Fixtures}.swift). Never touches platform state.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use ember_core::models::{ModelDownloadState, SummaryCatalog, TranscriptionCatalog};
use ember_core::prefs::{MemoryPrefs, PrefsBackend};
use ember_core::summary_templates::{SummaryTemplate, SummaryTemplates};
use ember_core::toast::ToastTone;
use ember_core::{
    AccentPreset, AppLanguage, AppTheme, CloudProvider, CloudRegion, LocaleManager, SettingsStore, ThemeManager,
};
use ember_ui::prelude::*;

use super::{CalendarAccess, CloudKeyError, DeviceOption, KeyCheckDone, SettingsBackend, SettingsDeps, UpdaterPhase};

/// `SettingsFixture` + the stub services of the Swift side.
#[derive(Default)]
pub struct PreviewBackend {
    pub transcription: HashMap<String, ModelDownloadState>,
    pub summary: HashMap<String, ModelDownloadState>,
    pub phase: Option<UpdaterPhase>,
    /// `autoUpdate` (None = Swift default true); the toggle writes it.
    pub auto_update: std::cell::Cell<Option<bool>>,
    pub calendar: Option<CalendarAccess>,
    pub login: bool,
    pub approval: bool,
    /// Stored cloud keys per provider.
    pub keys: RefCell<HashMap<CloudProvider, String>>,
    /// `GET /models` per provider; a missing provider fails (check: invalid key, refresh:
    /// unreachable).
    pub models: HashMap<CloudProvider, Vec<String>>,
    /// Region a successful key check reports.
    pub region: CloudRegion,
    /// Texts the MCP copy buttons "copied" (never the real pasteboard).
    pub copied: RefCell<Vec<String>>,
}

impl SettingsBackend for PreviewBackend {
    fn transcription_states(&self) -> HashMap<String, ModelDownloadState> {
        self.transcription.clone()
    }
    fn summary_states(&self) -> HashMap<String, ModelDownloadState> {
        self.summary.clone()
    }
    fn start_transcription_download(&self, _: &str) {}
    fn cancel_transcription_download(&self, _: &str) {}
    fn cancel_all_transcription_downloads(&self) {}
    fn delete_transcription_model(&self, _: &str) {}
    fn start_summary_download(&self, _: &str, _: &str) {}
    fn cancel_summary_download(&self, _: &str, _: &str) {}
    fn cancel_all_summary_downloads(&self) {}
    fn delete_summary_model(&self, _: &str, _: &str) {}
    fn show_toast(&self, _: String, _: ToastTone) {}
    fn updater_phase(&self) -> UpdaterPhase {
        self.phase.clone().unwrap_or(UpdaterPhase::Idle)
    }
    fn auto_update(&self) -> bool {
        self.auto_update.get().unwrap_or(true)
    }
    fn set_auto_update(&self, on: bool) {
        self.auto_update.set(Some(on));
    }
    fn check_now(&self) {}
    fn update(&self) {}
    fn restart(&self) {}
    fn app_version(&self) -> String {
        // An unbundled Swift CLI has no CFBundleShortVersionString → SettingsView's fallback.
        "1.3.0".into()
    }
    fn templates(&self) -> Vec<SummaryTemplate> {
        let lang = AppLanguage::current();
        let v = SummaryTemplates::standard_builtin().variant(lang);
        vec![SummaryTemplate {
            id: SummaryTemplates::STANDARD_ID.into(),
            name: v.name.into(),
            description: v.description.into(),
            body: v.body.into(),
            is_standard: true,
            file_url: None,
        }]
    }
    fn reveal_templates_folder(&self) {}
    fn import_template(&self, _: &Path) -> bool {
        false
    }
    fn restore_standard_templates(&self) {}
    fn audio_inputs(&self) -> Vec<DeviceOption> {
        Vec::new()
    }
    fn audio_outputs(&self) -> Vec<DeviceOption> {
        Vec::new()
    }
    fn cloud_key(&self, provider: CloudProvider) -> Option<String> {
        self.keys.borrow().get(&provider).cloned()
    }
    fn load_cloud_key(&self, provider: CloudProvider, done: Box<dyn FnOnce(Option<String>)>) {
        done(self.cloud_key(provider))
    }
    fn set_cloud_key(&self, provider: CloudProvider, key: &str) {
        self.keys.borrow_mut().insert(provider, key.into());
    }
    fn delete_cloud_key(&self, provider: CloudProvider) {
        self.keys.borrow_mut().remove(&provider);
    }
    fn check_cloud_key(
        &self,
        provider: CloudProvider,
        _: String,
        done: KeyCheckDone,
    ) {
        done(self.models.get(&provider).cloned().map(|m| (self.region, m)).ok_or(CloudKeyError::Invalid));
    }
    fn list_cloud_models(
        &self,
        provider: CloudProvider,
        _: String,
        _: CloudRegion,
        done: Box<dyn FnOnce(Result<Vec<String>, CloudKeyError>)>,
    ) {
        done(self.models.get(&provider).cloned().ok_or(CloudKeyError::Unreachable));
    }
    fn load_launch_at_login(&self, done: Box<dyn FnOnce(bool, bool)>) {
        done(self.login, self.approval)
    }
    fn set_launch_at_login(&self, on: bool, done: Box<dyn FnOnce(bool, bool)>) {
        done(on, self.approval)
    }
    fn open_login_items_settings(&self) {}
    fn load_calendar_access(&self, done: Box<dyn FnOnce(CalendarAccess)>) {
        done(self.calendar.unwrap_or(CalendarAccess::NotDetermined))
    }
    fn request_calendar_access(&self, done: Box<dyn FnOnce(CalendarAccess)>) {
        done(self.calendar.unwrap_or(CalendarAccess::NotDetermined))
    }
    fn open_calendar_privacy(&self) {}
    fn choose_path(&self, _: bool, _: Option<String>) -> Option<PathBuf> {
        None
    }
    fn data_path(&self) -> String {
        // Swift: <Application Support>/Ember under the scratch home of run.sh.
        "/Users/kslff/ember-rs-lab/Settings/ref-home/Library/Application Support/Ember".into()
    }
    fn open_data_folder(&self) {}
    fn show_whats_new(&self) {}
    fn copy_text(&self, text: &str) {
        self.copied.borrow_mut().push(text.to_string());
    }
}

pub fn mixed_transcription() -> HashMap<String, ModelDownloadState> {
    HashMap::from([
        ("tinyasr-en-ru-uk".into(), ModelDownloadState::Ready),
        ("gigaam-v3-rnnt".into(), ModelDownloadState::Downloading(0.42)),
    ])
}

pub fn mixed_summary() -> HashMap<String, ModelDownloadState> {
    HashMap::from([
        ("qwen3.5:4b".into(), ModelDownloadState::Ready),
        ("qwen3:4b-2507".into(), ModelDownloadState::Ready),
        ("qwen3:1.7b-dwq".into(), ModelDownloadState::Ready),
        ("qwen3:8b-dwq".into(), ModelDownloadState::Downloading(0.63)),
        ("qwen3:4b".into(), ModelDownloadState::Failed("Not enough memory".into())),
    ])
}

/// `baseline(_:)` of Cases.swift on in-memory prefs.
pub fn preview_deps(lang: AppLanguage, scheme: ColorScheme, fx: PreviewBackend, setup: impl FnOnce(&mut SettingsStore)) -> SettingsDeps {
    let prefs: Arc<dyn PrefsBackend> = Arc::new(MemoryPrefs::new());
    let mut theme = ThemeManager::with_prefs(prefs.clone());
    theme.set_theme(if scheme == ColorScheme::Dark { AppTheme::Dark } else { AppTheme::Light });
    theme.set_accent(AccentPreset::preset("ember"));
    let mut s = SettingsStore::with_prefs(prefs.clone());
    s.set_whisper_model_id(TranscriptionCatalog::DEFAULT_ID);
    s.set_summary_model_id(SummaryCatalog::DEFAULT_ID);
    s.set_tiny_asr_language(ember_core::TinyASRLanguage::Interface);
    s.set_auto_summary(true);
    s.set_notifications_enabled(true);
    s.set_notify_on_start(true);
    s.set_deferred_processing(false);
    s.set_calendar_titles_enabled(false);
    s.set_live_overlay(false);
    s.set_live_overlay_model("auto");
    s.set_live_overlay_local_model(ember_core::live_context_ids::LOCAL_MODEL_ID);
    s.set_export_folder_path("/Users/demo/Documents/Ember");
    s.set_preferred_mic_uid("");
    s.set_preferred_system_uid("");
    s.set_summary_template_id(SummaryTemplates::STANDARD_ID);
    s.set_deepseek_model("");
    setup(&mut s);
    SettingsDeps {
        locale: State::new(LocaleManager::with_prefs(Some(lang), prefs, || None)),
        theme: State::new(theme),
        settings: State::new(s),
        backend: Rc::new(fx),
    }
}

impl PreviewBackend {
    /// A realistic library for screenshots: mixed model states, calendar access granted, launch
    /// at login on.
    pub fn rich() -> PreviewBackend {
        PreviewBackend {
            transcription: mixed_transcription(),
            summary: mixed_summary(),
            calendar: Some(CalendarAccess::Granted),
            login: true,
            ..Default::default()
        }
    }
}

/// Store values matching [`PreviewBackend::rich`]: calendar titles and live notes (local) on.
pub fn rich_store(s: &mut SettingsStore) {
    s.set_calendar_titles_enabled(true);
    s.set_live_overlay(true);
    s.set_live_overlay_model("local");
}

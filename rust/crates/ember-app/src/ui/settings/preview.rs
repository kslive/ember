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
use ember_core::{AccentPreset, AppLanguage, AppTheme, LocaleManager, SettingsStore, ThemeManager};
use ember_ui::prelude::*;

use super::{CalendarAccess, DeviceOption, SettingsBackend, SettingsDeps, UpdaterPhase};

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
    pub key: RefCell<Option<String>>,
    pub models: Option<Vec<String>>,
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
    fn deepseek_key(&self) -> Option<String> {
        self.key.borrow().clone()
    }
    fn load_deepseek_key(&self, done: Box<dyn FnOnce(Option<String>)>) {
        done(self.key.borrow().clone())
    }
    fn set_deepseek_key(&self, key: &str) {
        *self.key.borrow_mut() = Some(key.into());
    }
    fn delete_deepseek_key(&self) {
        *self.key.borrow_mut() = None;
    }
    fn list_deepseek_models(&self, _: String, done: Box<dyn FnOnce(Result<Vec<String>, ()>)>) {
        done(self.models.clone().ok_or(()));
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
}

pub fn mixed_transcription() -> HashMap<String, ModelDownloadState> {
    HashMap::from([
        ("openai_whisper-large-v3_turbo".into(), ModelDownloadState::Ready),
        ("gigaam-v3-rnnt".into(), ModelDownloadState::Ready),
        ("openai_whisper-medium".into(), ModelDownloadState::Downloading(0.42)),
        ("openai_whisper-small".into(), ModelDownloadState::Failed("Network connection lost".into())),
    ])
}

pub fn mixed_summary() -> HashMap<String, ModelDownloadState> {
    HashMap::from([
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


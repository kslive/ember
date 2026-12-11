//! Settings / Onboarding / What's New screens (owner: Settings). Mirrors
//! rust/tools/swiftui-ref-settings/Sources/{Cases,Fixtures}.swift — names and fixtures are the contract.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use ember_app::ui::onboarding::{onboarding_view_at, OnboardingStep};
use ember_app::ui::settings::{
    settings_view_with, CalendarAccess, DeviceOption, SettingsBackend, SettingsDeps, SettingsPreview, SettingsTab,
    UpdateRelease, UpdaterPhase,
};
use ember_app::ui::whats_new::whats_new_overlay;
use ember_core::models::{ModelDownloadState, SummaryCatalog, TranscriptionCatalog};
use ember_core::prefs::{MemoryPrefs, PrefsBackend};
use ember_core::summary_templates::{SummaryTemplate, SummaryTemplates};
use ember_core::toast::ToastTone;
use ember_core::{AccentPreset, AppLanguage, AppTheme, LocaleManager, LocalizedStrings, SettingsStore, ThemeManager};
use ember_ui::prelude::*;

use crate::catalog::Case;

/// `SettingsFixture` + the stub services of the Swift side.
#[derive(Default)]
struct Fixture {
    transcription: HashMap<String, ModelDownloadState>,
    summary: HashMap<String, ModelDownloadState>,
    phase: Option<UpdaterPhase>,
    auto_update: Option<bool>,
    calendar: Option<CalendarAccess>,
    login: bool,
    approval: bool,
    key: RefCell<Option<String>>,
    models: Option<Vec<String>>,
}

impl SettingsBackend for Fixture {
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
        self.auto_update.unwrap_or(true)
    }
    fn set_auto_update(&self, _: bool) {}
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
    fn set_deepseek_key(&self, key: &str) {
        *self.key.borrow_mut() = Some(key.into());
    }
    fn delete_deepseek_key(&self) {
        *self.key.borrow_mut() = None;
    }
    fn list_deepseek_models(&self, _: String, done: Box<dyn FnOnce(Result<Vec<String>, ()>)>) {
        done(self.models.clone().ok_or(()));
    }
    fn launch_at_login(&self) -> bool {
        self.login
    }
    fn set_launch_at_login(&self, on: bool) -> bool {
        on
    }
    fn launch_needs_approval(&self) -> bool {
        self.approval
    }
    fn open_login_items_settings(&self) {}
    fn calendar_access(&self) -> CalendarAccess {
        self.calendar.unwrap_or(CalendarAccess::NotDetermined)
    }
    fn request_calendar_access(&self, done: Box<dyn FnOnce()>) {
        done()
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

fn mixed_transcription() -> HashMap<String, ModelDownloadState> {
    HashMap::from([
        ("openai_whisper-large-v3_turbo".into(), ModelDownloadState::Ready),
        ("gigaam-v3-rnnt".into(), ModelDownloadState::Ready),
        ("openai_whisper-medium".into(), ModelDownloadState::Downloading(0.42)),
        ("openai_whisper-small".into(), ModelDownloadState::Failed("Network connection lost".into())),
    ])
}

fn mixed_summary() -> HashMap<String, ModelDownloadState> {
    HashMap::from([
        ("qwen3:4b-2507".into(), ModelDownloadState::Ready),
        ("qwen3:1.7b-dwq".into(), ModelDownloadState::Ready),
        ("qwen3:8b-dwq".into(), ModelDownloadState::Downloading(0.63)),
        ("qwen3:4b".into(), ModelDownloadState::Failed("Not enough memory".into())),
    ])
}

/// `baseline(_:)` of Cases.swift on in-memory prefs.
fn deps(lang: AppLanguage, scheme: ColorScheme, fx: Fixture, setup: impl FnOnce(&mut SettingsStore)) -> SettingsDeps {
    set_language_pref(lang);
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

/// `LocalizedStrings.current` (What's New, model card units) reads the standard prefs language; only ever
/// written inside an isolated suite (`EMBER_DEFAULTS_SUITE`), never the app's real defaults domain.
fn set_language_pref(lang: AppLanguage) {
    assert!(
        std::env::var_os("EMBER_DEFAULTS_SUITE").is_some(),
        "settings screen cases write ember.language: run with EMBER_DEFAULTS_SUITE=<isolated suite>"
    );
    ember_core::prefs::standard().set_string(LocaleManager::STORAGE_KEY, lang.raw_value());
}

fn release() -> UpdateRelease {
    UpdateRelease {
        version: "1.8.0".into(),
        notes: String::new(),
        download_url: "https://example.com/e.zip".into(),
        sha256: None,
        sha256_asset_url: None,
        size_bytes: 1,
        published_at: None,
        is_prerelease: false,
    }
}

fn settings(
    lang: AppLanguage,
    scheme: ColorScheme,
    preview: SettingsPreview,
    fx: Fixture,
    setup: impl FnOnce(&mut SettingsStore),
) -> View {
    settings_view_with(&deps(lang, scheme, fx, setup), preview)
}

fn tab(t: SettingsTab) -> SettingsPreview {
    SettingsPreview { tab: Some(t), ..Default::default() }
}

fn onboarding(lang: AppLanguage, scheme: ColorScheme, step: OnboardingStep, mixed: bool) -> View {
    let fx = if mixed {
        Fixture { transcription: mixed_transcription(), summary: mixed_summary(), ..Default::default() }
    } else {
        Fixture::default()
    };
    onboarding_view_at(&deps(lang, scheme, fx, |_| {}), Rc::new(|| {}), step)
}

fn whats_new(lang: AppLanguage, md: &str) -> View {
    set_language_pref(lang);
    whats_new_overlay("1.7.1", md, || {})
}

const NOTES_SHORT: &str = "## Что нового\n- **Живой контекст** — подсказки по ходу встречи\n- Шаблоны саммари можно импортировать из `.md`";
const NOTES_LONG: &str = "## Highlights
- **Live context overlay** — answers and reminders while the meeting is still going
- Summary templates: import your own `.md`, restore the standard one any time
- Faster transcription on Apple Silicon with the large-v3 turbo model

### Fixes
- The recording no longer stops when the display sleeps
- Calendar titles are picked from the event that is in progress
- Settings open instantly even with many downloaded models
- Export folder is remembered after an update

### Notes
Ember stays fully local: audio never leaves your Mac. Cloud summaries are optional and use your own DeepSeek key.
- One more bullet to push the notes past the 380 pt cap
- And another one, so the scroll variant is chosen";
const NOTES_ZH: &str = "## 新功能\n- **实时上下文** — 会议进行中即可获得提示\n- 可从 `.md` 导入摘要模板";

use AppLanguage::{En, Ru, Zh};
use ColorScheme::{Dark, Light};

pub fn cases() -> Vec<Case> {
    vec![
        Case::new("settings_general_dark_ru", 900.0, 1500.0, || settings(Ru, Dark, tab(SettingsTab::General), Fixture::default(), |_| {})),
        Case::new("settings_general_light_en", 900.0, 1500.0, || settings(En, Light, tab(SettingsTab::General), Fixture::default(), |_| {}))
            .light(),
        Case::new("settings_general_dark_zh", 900.0, 1500.0, || settings(Zh, Dark, tab(SettingsTab::General), Fixture::default(), |_| {})),
        Case::new("settings_general_calendar_light_ru", 900.0, 1500.0, || {
            let fx = Fixture { calendar: Some(CalendarAccess::Denied), login: true, approval: true, ..Default::default() };
            settings(Ru, Light, tab(SettingsTab::General), fx, |s| s.set_calendar_titles_enabled(true))
        })
        .light(),
        Case::new("settings_general_calendar_granted_dark_en", 900.0, 1500.0, || {
            let fx = Fixture { calendar: Some(CalendarAccess::Granted), ..Default::default() };
            settings(En, Dark, tab(SettingsTab::General), fx, |s| s.set_calendar_titles_enabled(true))
        }),
        Case::new("settings_recording_overlay_dark_ru", 900.0, 1300.0, || {
            let fx = Fixture { summary: mixed_summary(), ..Default::default() };
            settings(Ru, Dark, tab(SettingsTab::Recording), fx, |s| {
                s.set_live_overlay(true);
                s.set_live_overlay_model("local");
                s.set_live_overlay_local_model("qwen3:1.7b");
            })
        }),
        Case::new("settings_recording_unusable_light_en", 900.0, 1300.0, || {
            settings(En, Light, tab(SettingsTab::Recording), Fixture::default(), |s| s.set_auto_summary(false))
        })
        .light(),
        Case::new("settings_recording_cloud_dark_zh", 900.0, 1300.0, || {
            let fx = Fixture {
                key: RefCell::new(Some("sk-fixture".into())),
                models: Some(vec!["deepseek-chat".into()]),
                ..Default::default()
            };
            settings(Zh, Dark, tab(SettingsTab::Recording), fx, |s| {
                s.set_live_overlay(true);
                s.set_live_overlay_model("cloud");
            })
        }),
        Case::new("settings_transcription_dark_ru", 900.0, 1500.0, || {
            let fx = Fixture { transcription: mixed_transcription(), ..Default::default() };
            settings(Ru, Dark, tab(SettingsTab::Transcription), fx, |_| {})
        }),
        Case::new("settings_transcription_tinyasr_light_en", 900.0, 1500.0, || {
            let mut st = mixed_transcription();
            st.insert(TranscriptionCatalog::TINY_ASR_ID.into(), ModelDownloadState::Ready);
            let fx = Fixture { transcription: st, ..Default::default() };
            settings(En, Light, tab(SettingsTab::Transcription), fx, |s| s.set_whisper_model_id(TranscriptionCatalog::TINY_ASR_ID))
        })
        .light(),
        Case::new("settings_summary_dark_ru", 900.0, 2700.0, || {
            let fx = Fixture { summary: mixed_summary(), ..Default::default() };
            settings(Ru, Dark, tab(SettingsTab::Summary), fx, |_| {})
        }),
        Case::new("settings_summary_key_light_en", 900.0, 2700.0, || {
            let fx = Fixture {
                summary: mixed_summary(),
                key: RefCell::new(Some("sk-fixture".into())),
                models: Some(vec!["deepseek-chat".into(), "deepseek-reasoner".into()]),
                ..Default::default()
            };
            settings(En, Light, tab(SettingsTab::Summary), fx, |s| s.set_deepseek_model("deepseek-chat"))
        })
        .light(),
        Case::new("settings_summary_error_dark_zh", 900.0, 2700.0, || {
            let preview = SettingsPreview {
                tab: Some(SettingsTab::Summary),
                deepseek_draft: Some("sk-bad".into()),
                deepseek_error: Some(LocalizedStrings::lookup(Zh, "settings.deepseek.invalid")),
                ..Default::default()
            };
            settings(Zh, Dark, preview, Fixture::default(), |_| {})
        }),
        Case::new("settings_updates_dark_ru", 900.0, 420.0, || settings(Ru, Dark, tab(SettingsTab::Updates), Fixture::default(), |_| {})),
        Case::new("settings_updates_available_light_en", 900.0, 420.0, || {
            let fx = Fixture { phase: Some(UpdaterPhase::Available(release())), ..Default::default() };
            settings(En, Light, tab(SettingsTab::Updates), fx, |_| {})
        })
        .light(),
        Case::new("settings_updates_downloading_dark_zh", 900.0, 420.0, || {
            let fx = Fixture { phase: Some(UpdaterPhase::Downloading(0.37)), auto_update: Some(false), ..Default::default() };
            settings(Zh, Dark, tab(SettingsTab::Updates), fx, |_| {})
        }),
        Case::new("settings_updates_ready_light_ru", 900.0, 420.0, || {
            let fx = Fixture { phase: Some(UpdaterPhase::ReadyToInstall(release())), ..Default::default() };
            settings(Ru, Light, tab(SettingsTab::Updates), fx, |_| {})
        })
        .light(),
        Case::new("settings_delete_dialog_dark_ru", 900.0, 800.0, || {
            let fx = Fixture { transcription: mixed_transcription(), ..Default::default() };
            let preview = SettingsPreview {
                tab: Some(SettingsTab::Transcription),
                pending_delete: Some("gigaam-v3-rnnt".into()),
                ..Default::default()
            };
            settings(Ru, Dark, preview, fx, |_| {})
        }),
        Case::new("onboarding_language_dark_ru", 1000.0, 720.0, || onboarding(Ru, Dark, OnboardingStep::Language, false)),
        Case::new("onboarding_language_light_en", 1000.0, 720.0, || onboarding(En, Light, OnboardingStep::Language, false)).light(),
        Case::new("onboarding_language_dark_zh", 1000.0, 720.0, || onboarding(Zh, Dark, OnboardingStep::Language, false)),
        Case::new("onboarding_welcome_dark_ru", 1000.0, 720.0, || onboarding(Ru, Dark, OnboardingStep::Welcome, false)),
        Case::new("onboarding_welcome_light_en", 1000.0, 720.0, || onboarding(En, Light, OnboardingStep::Welcome, false)).light(),
        Case::new("onboarding_summary_dark_ru", 1000.0, 720.0, || onboarding(Ru, Dark, OnboardingStep::Summary, false)),
        Case::new("onboarding_summary_mixed_light_en", 1000.0, 720.0, || onboarding(En, Light, OnboardingStep::Summary, true))
            .light(),
        Case::new("onboarding_whisper_dark_zh", 1000.0, 720.0, || onboarding(Zh, Dark, OnboardingStep::Whisper, true)),
        Case::new("whatsnew_short_dark_ru", 1000.0, 720.0, || whats_new(Ru, NOTES_SHORT)),
        Case::new("whatsnew_long_light_en", 1000.0, 720.0, || whats_new(En, NOTES_LONG)).light(),
        Case::new("whatsnew_zh_dark", 1000.0, 720.0, || whats_new(Zh, NOTES_ZH)),
    ]
}

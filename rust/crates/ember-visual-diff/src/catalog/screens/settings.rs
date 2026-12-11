//! Settings / Onboarding / What's New screens (owner: Settings). Mirrors
//! rust/tools/swiftui-ref-settings/Sources/{Cases,Fixtures}.swift — names and fixtures are the contract.

use std::cell::RefCell;
use std::rc::Rc;

use ember_app::ui::onboarding::{onboarding_view_at, OnboardingStep};
use ember_app::ui::settings::preview::{mixed_summary, mixed_transcription, preview_deps, PreviewBackend};
use ember_app::ui::settings::{settings_view_with, CalendarAccess, SettingsDeps, SettingsPreview, SettingsTab, UpdateRelease, UpdaterPhase};
use ember_app::ui::whats_new::whats_new_overlay;
use ember_core::models::{ModelDownloadState, TranscriptionCatalog};
use ember_core::{AppLanguage, LocaleManager, LocalizedStrings, SettingsStore};
use ember_ui::prelude::*;

use crate::catalog::Case;

/// `LocalizedStrings.current` (What's New, model card units) reads the standard prefs language; only ever
/// written inside an isolated suite (`EMBER_DEFAULTS_SUITE`), never the app's real defaults domain.
fn set_language_pref(lang: AppLanguage) {
    assert!(
        std::env::var_os("EMBER_DEFAULTS_SUITE").is_some(),
        "settings screen cases write ember.language: run with EMBER_DEFAULTS_SUITE=<isolated suite>"
    );
    ember_core::prefs::standard().set_string(LocaleManager::STORAGE_KEY, lang.raw_value());
}

fn deps(lang: AppLanguage, scheme: ColorScheme, fx: PreviewBackend, setup: impl FnOnce(&mut SettingsStore)) -> SettingsDeps {
    set_language_pref(lang);
    preview_deps(lang, scheme, fx, setup)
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
    fx: PreviewBackend,
    setup: impl FnOnce(&mut SettingsStore),
) -> View {
    settings_view_with(&deps(lang, scheme, fx, setup), preview)
}

fn tab(t: SettingsTab) -> SettingsPreview {
    SettingsPreview { tab: Some(t), ..Default::default() }
}

fn onboarding(lang: AppLanguage, scheme: ColorScheme, step: OnboardingStep, mixed: bool) -> View {
    let fx = if mixed {
        PreviewBackend { transcription: mixed_transcription(), summary: mixed_summary(), ..Default::default() }
    } else {
        PreviewBackend::default()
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
        Case::new("settings_general_dark_ru", 900.0, 1500.0, || settings(Ru, Dark, tab(SettingsTab::General), PreviewBackend::default(), |_| {})),
        Case::new("settings_general_light_en", 900.0, 1500.0, || settings(En, Light, tab(SettingsTab::General), PreviewBackend::default(), |_| {}))
            .light(),
        Case::new("settings_general_dark_zh", 900.0, 1500.0, || settings(Zh, Dark, tab(SettingsTab::General), PreviewBackend::default(), |_| {})),
        Case::new("settings_general_calendar_light_ru", 900.0, 1500.0, || {
            let fx = PreviewBackend { calendar: Some(CalendarAccess::Denied), login: true, approval: true, ..Default::default() };
            settings(Ru, Light, tab(SettingsTab::General), fx, |s| s.set_calendar_titles_enabled(true))
        })
        .light(),
        Case::new("settings_general_calendar_granted_dark_en", 900.0, 1500.0, || {
            let fx = PreviewBackend { calendar: Some(CalendarAccess::Granted), ..Default::default() };
            settings(En, Dark, tab(SettingsTab::General), fx, |s| s.set_calendar_titles_enabled(true))
        }),
        Case::new("settings_recording_overlay_dark_ru", 900.0, 1300.0, || {
            let fx = PreviewBackend { summary: mixed_summary(), ..Default::default() };
            settings(Ru, Dark, tab(SettingsTab::Recording), fx, |s| {
                s.set_live_overlay(true);
                s.set_live_overlay_model("local");
                s.set_live_overlay_local_model("qwen3:1.7b");
            })
        }),
        Case::new("settings_recording_unusable_light_en", 900.0, 1300.0, || {
            settings(En, Light, tab(SettingsTab::Recording), PreviewBackend::default(), |s| s.set_auto_summary(false))
        })
        .light(),
        Case::new("settings_recording_cloud_dark_zh", 900.0, 1300.0, || {
            let fx = PreviewBackend {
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
            let fx = PreviewBackend { transcription: mixed_transcription(), ..Default::default() };
            settings(Ru, Dark, tab(SettingsTab::Transcription), fx, |_| {})
        }),
        Case::new("settings_transcription_tinyasr_light_en", 900.0, 1500.0, || {
            let mut st = mixed_transcription();
            st.insert(TranscriptionCatalog::TINY_ASR_ID.into(), ModelDownloadState::Ready);
            let fx = PreviewBackend { transcription: st, ..Default::default() };
            settings(En, Light, tab(SettingsTab::Transcription), fx, |s| s.set_whisper_model_id(TranscriptionCatalog::TINY_ASR_ID))
        })
        .light(),
        Case::new("settings_summary_dark_ru", 900.0, 2700.0, || {
            let fx = PreviewBackend { summary: mixed_summary(), ..Default::default() };
            settings(Ru, Dark, tab(SettingsTab::Summary), fx, |_| {})
        }),
        Case::new("settings_summary_key_light_en", 900.0, 2700.0, || {
            let fx = PreviewBackend {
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
            settings(Zh, Dark, preview, PreviewBackend::default(), |_| {})
        }),
        Case::new("settings_updates_dark_ru", 900.0, 420.0, || settings(Ru, Dark, tab(SettingsTab::Updates), PreviewBackend::default(), |_| {})),
        Case::new("settings_updates_available_light_en", 900.0, 420.0, || {
            let fx = PreviewBackend { phase: Some(UpdaterPhase::Available(release())), ..Default::default() };
            settings(En, Light, tab(SettingsTab::Updates), fx, |_| {})
        })
        .light(),
        Case::new("settings_updates_downloading_dark_zh", 900.0, 420.0, || {
            let fx = PreviewBackend { phase: Some(UpdaterPhase::Downloading(0.37)), auto_update: std::cell::Cell::new(Some(false)), ..Default::default() };
            settings(Zh, Dark, tab(SettingsTab::Updates), fx, |_| {})
        }),
        Case::new("settings_updates_ready_light_ru", 900.0, 420.0, || {
            let fx = PreviewBackend { phase: Some(UpdaterPhase::ReadyToInstall(release())), ..Default::default() };
            settings(Ru, Light, tab(SettingsTab::Updates), fx, |_| {})
        })
        .light(),
        Case::new("settings_delete_dialog_dark_ru", 900.0, 800.0, || {
            let fx = PreviewBackend { transcription: mixed_transcription(), ..Default::default() };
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

//! Settings / Onboarding / What's New screens (owner: Settings). Onboarding and What's New mirror
//! rust/tools/swiftui-ref-settings/Sources/{Cases,Fixtures}.swift (names and fixtures are the
//! contract). Ember 2.0 Settings has no SwiftUI reference (deliberate redesign); its screenshots come
//! from `cargo run -p ember-app --example settings_shots`. Also waived as deliberate 2.0 changes: the
//! onboarding model steps (`onboarding_summary_*`, speech step): new catalog (Qwen3.5 / GigaChat, no
//! Whisper) and short card descriptions.

use std::rc::Rc;

use ember_app::ui::onboarding::{onboarding_view_at, OnboardingStep};
use ember_app::ui::settings::preview::{preview_deps, PreviewBackend};
use ember_app::ui::settings::SettingsDeps;
use ember_app::ui::whats_new::whats_new_overlay;
use ember_core::{AppLanguage, LocaleManager, SettingsStore};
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

fn onboarding(lang: AppLanguage, scheme: ColorScheme, step: OnboardingStep) -> View {
    onboarding_view_at(&deps(lang, scheme, PreviewBackend::default(), |_| {}), Rc::new(|| {}), step)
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

use AppLanguage::{En, Ru};
use ColorScheme::{Dark, Light};

pub fn cases() -> Vec<Case> {
    vec![
        Case::new("onboarding_language_dark_ru", 1000.0, 720.0, || onboarding(Ru, Dark, OnboardingStep::Language)),
        Case::new("onboarding_language_light_en", 1000.0, 720.0, || onboarding(En, Light, OnboardingStep::Language)).light(),
        Case::new("onboarding_welcome_dark_ru", 1000.0, 720.0, || onboarding(Ru, Dark, OnboardingStep::Welcome)),
        Case::new("onboarding_welcome_light_en", 1000.0, 720.0, || onboarding(En, Light, OnboardingStep::Welcome)).light(),
        Case::new("whatsnew_short_dark_ru", 1000.0, 720.0, || whats_new(Ru, NOTES_SHORT)),
        Case::new("whatsnew_long_light_en", 1000.0, 720.0, || whats_new(En, NOTES_LONG)).light(),
    ]
}

//! Offscreen screenshots of every Ember 2.0 Settings tab (no window, no app launch):
//! `cargo run -p ember-app --example settings_shots -- <out dir>`.
//!
//! Sizes are the Settings content area of a 920×600 (minimum) and a 1328×901 window: the window
//! minus the 266 pt sidebar and its 1 pt divider. ru light + ru dark + en light per tab and size,
//! fixture data from `ui::settings::preview` (`PreviewBackend::rich`), scale 2. Plus each tab's
//! whole page (ru dark, minimum 653 wide, tall enough for no scrolling: `<tab>_full_ru_dark.png`) and the
//! onboarding model steps on a fresh install at the full 920×600 / 1328×901 window.

use std::path::PathBuf;
use std::rc::Rc;

use ember_app::ui::onboarding::{OnboardingStep, onboarding_view_at};
use ember_app::ui::settings::preview::{PreviewBackend, preview_deps, rich_store};
use ember_app::ui::settings::{SettingsPreview, SettingsTab, settings_view_with};
use ember_core::{AppLanguage, LocaleManager};
use ember_ui::prelude::*;

const SIZES: [(&str, f64, f64); 2] = [("920x600", 653.0, 600.0), ("1328x901", 1061.0, 901.0)];
const VARIANTS: [(&str, AppLanguage, ColorScheme); 3] =
    [("ru_light", AppLanguage::Ru, ColorScheme::Light), ("ru_dark", AppLanguage::Ru, ColorScheme::Dark), ("en_light", AppLanguage::En, ColorScheme::Light)];

fn tab_name(t: SettingsTab) -> &'static str {
    match t {
        SettingsTab::General => "general",
        SettingsTab::Recording => "recording",
        SettingsTab::Speech => "speech",
        SettingsTab::Summary => "summary",
        SettingsTab::Integrations => "integrations",
        SettingsTab::Updates => "updates",
    }
}

fn main() -> Result<(), String> {
    let out = PathBuf::from(std::env::args().nth(1).ok_or("usage: settings_shots <out dir>")?);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    // The views read `LocalizedStrings::current` from the standard prefs: never the app's domain.
    if std::env::var_os("EMBER_DEFAULTS_SUITE").is_none() {
        // SAFETY: single-threaded, before any prefs access.
        unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.SettingsShots") };
    }
    register_ember_fonts()?;
    let mut n = 0;
    for tab in SettingsTab::ALL {
        for (size_name, w, h) in SIZES {
            for (variant, lang, scheme) in VARIANTS {
                ember_core::prefs::standard().set_string(LocaleManager::STORAGE_KEY, lang.raw_value());
                let deps = preview_deps(lang, scheme, PreviewBackend::rich(), rich_store);
                let bg = if scheme == ColorScheme::Dark { Color::hex("#0E0E10") } else { Color::hex("#FAF9F7") };
                let view = settings_view_with(&deps, SettingsPreview { tab: Some(tab), ..Default::default() })
                    .frame(FrameSpec::fixed(w, h).alignment(Alignment::TOP_LEADING))
                    .background(bg);
                let opts = SnapshotOptions { proposal: Some(Size::new(w, h)), scale: 2.0, color_scheme: scheme, time: None };
                let img = snapshot(view, &opts)?;
                let path = out.join(format!("{}_{size_name}_{variant}.png", tab_name(tab)));
                img.unpremultiplied().write_png(&path)?;
                n += 1;
            }
        }
    }
    // Whole pages (below-the-fold rows: export folder, previous-generation models, templates).
    for tab in SettingsTab::ALL {
        ember_core::prefs::standard().set_string(LocaleManager::STORAGE_KEY, AppLanguage::Ru.raw_value());
        let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::rich(), rich_store);
        let (w, h) = (653.0, 3600.0);
        let view = settings_view_with(&deps, SettingsPreview { tab: Some(tab), ..Default::default() })
            .frame(FrameSpec::fixed(w, h).alignment(Alignment::TOP_LEADING))
            .background(Color::hex("#0E0E10"));
        let opts = SnapshotOptions { proposal: Some(Size::new(w, h)), scale: 2.0, color_scheme: ColorScheme::Dark, time: None };
        snapshot(view, &opts)?.unpremultiplied().write_png(&out.join(format!("{}_full_ru_dark.png", tab_name(tab))))?;
        n += 1;
    }
    // Onboarding model steps on a fresh install (full window: onboarding has no sidebar).
    for (step_name, step) in [("summary", OnboardingStep::Summary), ("speech", OnboardingStep::Speech)] {
        for (size_name, w, h) in [("920x600", 920.0, 600.0), ("1328x901", 1328.0, 901.0)] {
            for (variant, lang, scheme) in VARIANTS {
                ember_core::prefs::standard().set_string(LocaleManager::STORAGE_KEY, lang.raw_value());
                let deps = preview_deps(lang, scheme, PreviewBackend::default(), |_| {});
                let bg = if scheme == ColorScheme::Dark { Color::hex("#0E0E10") } else { Color::hex("#FAF9F7") };
                let view = onboarding_view_at(&deps, Rc::new(|| {}), step)
                    .frame(FrameSpec::fixed(w, h).alignment(Alignment::TOP_LEADING))
                    .background(bg);
                let opts = SnapshotOptions { proposal: Some(Size::new(w, h)), scale: 2.0, color_scheme: scheme, time: None };
                let img = snapshot(view, &opts)?;
                img.unpremultiplied().write_png(&out.join(format!("onboarding_{step_name}_{size_name}_{variant}.png")))?;
                n += 1;
            }
        }
    }
    println!("wrote {n} screenshots to {}", out.display());
    Ok(())
}

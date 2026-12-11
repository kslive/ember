//! `Theme/AppTheme.swift` — theme + accent STATE and persistence (colors live in ember-design).

use std::sync::{Arc, RwLock};

use crate::prefs::{self, PrefsBackend};
use crate::settings::keys;

/// Appearance setting (`AppTheme`, raw value persisted under `ember.theme`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppTheme {
    Light,
    Dark,
    Auto,
}

/// SwiftUI `ColorScheme` equivalent for [`AppTheme::color_scheme`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorScheme {
    Light,
    Dark,
}

impl AppTheme {
    pub const ALL_CASES: [AppTheme; 3] = [AppTheme::Light, AppTheme::Dark, AppTheme::Auto];

    pub fn raw_value(self) -> &'static str {
        match self {
            AppTheme::Light => "light",
            AppTheme::Dark => "dark",
            AppTheme::Auto => "auto",
        }
    }

    pub fn from_raw(raw: &str) -> Option<AppTheme> {
        Self::ALL_CASES.into_iter().find(|t| t.raw_value() == raw)
    }

    pub fn id(self) -> &'static str {
        self.raw_value()
    }

    /// `None` = follow the system.
    pub fn color_scheme(self) -> Option<ColorScheme> {
        match self {
            AppTheme::Light => Some(ColorScheme::Light),
            AppTheme::Dark => Some(ColorScheme::Dark),
            AppTheme::Auto => None,
        }
    }
}

/// Accent preset: solid base + tinted text shades for dark/light (hex RRGGBB strings).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccentPreset {
    pub id: &'static str,
    pub base: &'static str,
    pub text_dark: &'static str,
    pub text_light: &'static str,
}

static CURRENT_ACCENT: RwLock<Option<AccentPreset>> = RwLock::new(None);

impl AccentPreset {
    pub const EMBER: AccentPreset = AccentPreset { id: "ember", base: "F97316", text_dark: "FB923C", text_light: "C2410C" };
    pub const EMERALD: AccentPreset =
        AccentPreset { id: "emerald", base: "10B981", text_dark: "34D399", text_light: "047857" };
    pub const BLUE: AccentPreset = AccentPreset { id: "blue", base: "3B82F6", text_dark: "60A5FA", text_light: "1D4ED8" };
    pub const VIOLET: AccentPreset =
        AccentPreset { id: "violet", base: "8B5CF6", text_dark: "A78BFA", text_light: "6D28D9" };
    pub const PINK: AccentPreset = AccentPreset { id: "pink", base: "EC4899", text_dark: "F472B6", text_light: "BE185D" };
    pub const TEAL: AccentPreset = AccentPreset { id: "teal", base: "14B8A6", text_dark: "2DD4BF", text_light: "0F766E" };

    pub const ALL: [AccentPreset; 6] = [Self::EMBER, Self::EMERALD, Self::BLUE, Self::VIOLET, Self::PINK, Self::TEAL];

    /// Preset by id; unknown → ember.
    pub fn preset(id: &str) -> AccentPreset {
        Self::ALL.into_iter().find(|p| p.id == id).unwrap_or(Self::EMBER)
    }

    /// The active preset (`AccentPreset.current`): lazily read from `ember.accent` on first use,
    /// then whatever `ThemeManager::set_accent` stored. Read by the color tokens on every render.
    pub fn current() -> AccentPreset {
        if let Some(p) = *CURRENT_ACCENT.read().unwrap() {
            return p;
        }
        let mut slot = CURRENT_ACCENT.write().unwrap();
        *slot.get_or_insert_with(|| {
            Self::preset(&prefs::standard().string(keys::ACCENT).unwrap_or_else(|| "ember".into()))
        })
    }

    fn set_current(p: AccentPreset) {
        *CURRENT_ACCENT.write().unwrap() = Some(p);
    }
}

/// Theme/accent state (`ThemeManager`). Main-thread; the UI observes changes itself.
pub struct ThemeManager {
    pub theme: AppTheme,
    pub accent_id: String,
    prefs: Arc<dyn PrefsBackend>,
}

impl ThemeManager {
    pub const STORAGE_KEY: &'static str = keys::THEME;
    pub const ACCENT_KEY: &'static str = keys::ACCENT;

    pub fn new() -> ThemeManager {
        Self::with_prefs(prefs::standard())
    }

    /// Stored theme (unknown/missing → auto); accent = `AccentPreset::current()`.
    pub fn with_prefs(p: Arc<dyn PrefsBackend>) -> ThemeManager {
        let theme = p.string(Self::STORAGE_KEY).as_deref().and_then(AppTheme::from_raw).unwrap_or(AppTheme::Auto);
        ThemeManager { theme, accent_id: AccentPreset::current().id.to_string(), prefs: p }
    }

    pub fn set_theme(&mut self, theme: AppTheme) {
        self.theme = theme;
        self.prefs.set_string(Self::STORAGE_KEY, theme.raw_value());
    }

    pub fn set_accent(&mut self, preset: AccentPreset) {
        AccentPreset::set_current(preset);
        self.accent_id = preset.id.to_string();
        self.prefs.set_string(Self::ACCENT_KEY, preset.id);
    }
}

impl Default for ThemeManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::MemoryPrefs;

    /// OnboardingTests.testAccentPresets.
    #[test]
    fn test_accent_presets() {
        assert_eq!(AccentPreset::ALL.len(), 6);
        let ids: std::collections::HashSet<_> = AccentPreset::ALL.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), AccentPreset::ALL.len());
        assert_eq!(AccentPreset::ALL.first().map(|p| p.id), Some("ember"));
        assert_eq!(AccentPreset::preset("blue").base, "3B82F6");
        assert_eq!(AccentPreset::preset("nonsense").id, "ember");
        assert_eq!(AccentPreset::EMBER.base, "F97316");
        assert_eq!(AccentPreset::EMBER.text_dark, "FB923C");
        assert_eq!(AccentPreset::EMBER.text_light, "C2410C");
    }

    #[test]
    fn theme_manager_persists() {
        let p = Arc::new(MemoryPrefs::new());
        let mut m = ThemeManager::with_prefs(p.clone());
        assert_eq!(m.theme, AppTheme::Auto);
        m.set_theme(AppTheme::Dark);
        assert_eq!(p.string("ember.theme").as_deref(), Some("dark"));
        assert_eq!(ThemeManager::with_prefs(p.clone()).theme, AppTheme::Dark);
        p.set_string("ember.theme", "weird");
        assert_eq!(ThemeManager::with_prefs(p.clone()).theme, AppTheme::Auto);
        m.set_accent(AccentPreset::TEAL);
        assert_eq!(p.string("ember.accent").as_deref(), Some("teal"));
        assert_eq!(AccentPreset::current(), AccentPreset::TEAL);
        assert_eq!(AppTheme::Auto.color_scheme(), None);
    }
}

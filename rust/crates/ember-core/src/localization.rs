//! `Localization/Localization.swift` + `LocalizedStrings.swift`: languages, the runtime
//! locale manager and the en/ru/zh string tables (generated, see `gen/generate.sh`).

use crate::generated::strings;
use crate::models::{TranscriptionEngine, TranscriptionModelSpec};
use crate::prefs;

/// UI language (`AppLanguage`). Raw values are persisted under `ember.language`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AppLanguage {
    En,
    Ru,
    Zh,
}

impl AppLanguage {
    /// `AppLanguage.allCases` (declaration order).
    pub const ALL_CASES: [AppLanguage; 3] = [AppLanguage::En, AppLanguage::Ru, AppLanguage::Zh];

    pub fn raw_value(self) -> &'static str {
        match self {
            AppLanguage::En => "en",
            AppLanguage::Ru => "ru",
            AppLanguage::Zh => "zh",
        }
    }

    /// `AppLanguage(rawValue:)`.
    pub fn from_raw(raw: &str) -> Option<AppLanguage> {
        match raw {
            "en" => Some(AppLanguage::En),
            "ru" => Some(AppLanguage::Ru),
            "zh" => Some(AppLanguage::Zh),
            _ => None,
        }
    }

    /// `id` (= raw value).
    pub fn id(self) -> &'static str {
        self.raw_value()
    }

    pub fn native_name(self) -> &'static str {
        match self {
            AppLanguage::En => "English",
            AppLanguage::Ru => "Русский",
            AppLanguage::Zh => "简体中文",
        }
    }

    pub fn bcp47(self) -> &'static str {
        match self {
            AppLanguage::En => "en-US",
            AppLanguage::Ru => "ru-RU",
            AppLanguage::Zh => "zh-CN",
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            AppLanguage::En => "🇬🇧",
            AppLanguage::Ru => "🇷🇺",
            AppLanguage::Zh => "🇨🇳",
        }
    }

    /// The persisted UI language (`ember.language`, default/unknown → `.en`). Localization.swift:39-41.
    pub fn current() -> AppLanguage {
        Self::current_in(&*prefs::standard())
    }

    /// [`AppLanguage::current`] against an explicit backend.
    pub fn current_in(p: &dyn prefs::PrefsBackend) -> AppLanguage {
        AppLanguage::from_raw(&p.string(LocaleManager::STORAGE_KEY).unwrap_or_else(|| "en".into())).unwrap_or(AppLanguage::En)
    }
}

/// Runtime locale manager (`LocaleManager`). Main-thread state in the app; the UI layer
/// observes `language` changes itself.
pub struct LocaleManager {
    pub language: AppLanguage,
    prefs: std::sync::Arc<dyn prefs::PrefsBackend>,
}

impl LocaleManager {
    pub const STORAGE_KEY: &'static str = "ember.language";

    /// `LocaleManager.init(language:)`: explicit language, else the stored one, else the
    /// first-launch system rule (`Locale.preferredLanguages.first`: `ru*`→ru, `zh*`→zh,
    /// else en), which is persisted immediately. Localization.swift:52-64.
    pub fn new(language: Option<AppLanguage>) -> LocaleManager {
        Self::with_prefs(language, prefs::standard(), preferred_language_first)
    }

    /// [`LocaleManager::new`] with an explicit backend and `Locale.preferredLanguages.first` source.
    pub fn with_prefs(
        language: Option<AppLanguage>,
        prefs: std::sync::Arc<dyn prefs::PrefsBackend>,
        preferred_first: impl FnOnce() -> Option<String>,
    ) -> LocaleManager {
        let language = if let Some(language) = language {
            language
        } else if let Some(stored) = prefs.string(Self::STORAGE_KEY).as_deref().and_then(AppLanguage::from_raw) {
            stored
        } else {
            let resolved = Self::resolve_system_language(&preferred_first().unwrap_or_else(|| "en".into()));
            prefs.set_string(Self::STORAGE_KEY, resolved.raw_value());
            resolved
        };
        LocaleManager { language, prefs }
    }

    /// First-launch rule on a BCP-47 tag (`hasPrefix("ru")` → ru, `hasPrefix("zh")` → zh, else en).
    pub fn resolve_system_language(preferred: &str) -> AppLanguage {
        if crate::swift_str::has_prefix(preferred, "ru") {
            AppLanguage::Ru
        } else if crate::swift_str::has_prefix(preferred, "zh") {
            AppLanguage::Zh
        } else {
            AppLanguage::En
        }
    }

    /// `setLanguage(_:)`: updates the language and persists it (the 0.3 s easeInOut is the UI's job).
    pub fn set_language(&mut self, language: AppLanguage) {
        self.language = language;
        self.prefs.set_string(Self::STORAGE_KEY, language.raw_value());
    }

    /// `t(_:)`: current language → English → the key itself.
    pub fn t(&self, key: &str) -> String {
        LocalizedStrings::lookup(self.language, key)
    }

    /// `t(_:_:)`: `{name}` placeholders replaced by plain string replacement, in `args` order.
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        interpolate(self.t(key), args)
    }

    /// `transcriptionModelDescription(_:)`. LocalizedStrings.swift:4-13.
    pub fn transcription_model_description(&self, model: &TranscriptionModelSpec) -> String {
        let ram = model.ram_hint_gb.to_string();
        match model.engine {
            TranscriptionEngine::TinyASR => self.t("model.tinyasr.desc"),
            TranscriptionEngine::GigaAM => {
                self.t("model.gigaam.desc") + " · " + &self.t_args("model.ramHint", &[("g", &ram)])
            }
            TranscriptionEngine::WhisperKit => self.t_args("model.ramHint", &[("g", &ram)]),
        }
    }
}

/// `{k}` → `v` for every arg (Swift iterates a Dictionary — order only matters when a value
/// itself contains another placeholder, which no caller does).
pub fn interpolate(mut s: String, args: &[(&str, &str)]) -> String {
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// `Locale.preferredLanguages.first`.
pub fn preferred_language_first() -> Option<String> {
    objc2_foundation::NSLocale::preferredLanguages().iter().next().map(|s| s.to_string())
}

/// The string tables (`LocalizedStrings`).
pub struct LocalizedStrings;

impl LocalizedStrings {
    /// The raw table of one language (`LocalizedStrings.en/ru/zh`), sorted by key.
    pub fn table(language: AppLanguage) -> &'static [(&'static str, &'static str)] {
        match language {
            AppLanguage::En => strings::EN,
            AppLanguage::Ru => strings::RU,
            AppLanguage::Zh => strings::ZH,
        }
    }

    /// `table[language]?[key]`.
    pub fn get(language: AppLanguage, key: &str) -> Option<&'static str> {
        let table = Self::table(language);
        table.binary_search_by(|(k, _)| k.as_bytes().cmp(key.as_bytes())).ok().map(|i| table[i].1)
    }

    /// `table[language]?[key] ?? table[.en]?[key] ?? key`.
    pub fn lookup(language: AppLanguage, key: &str) -> String {
        Self::get(language, key).or_else(|| Self::get(AppLanguage::En, key)).map_or_else(|| key.to_string(), str::to_string)
    }

    /// `LocalizedStrings.current(_:)`: lookup in the persisted language.
    pub fn current(key: &str) -> String {
        Self::lookup(AppLanguage::current(), key)
    }

    /// `current` + `{name}` interpolation (Swift callers do `current(k).replacingOccurrences(…)`).
    pub fn current_args(key: &str, args: &[(&str, &str)]) -> String {
        interpolate(Self::current(key), args)
    }
}

#[cfg(test)]
mod tests {
    //! LocalizationTests.swift + EmberTests.testLocalizationCompleteness + OnboardingTests keys.
    use super::*;
    use crate::prefs::{MemoryPrefs, PrefsBackend, with_backend};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    fn keys(lang: AppLanguage) -> BTreeSet<&'static str> {
        LocalizedStrings::table(lang).iter().map(|(k, _)| *k).collect()
    }

    #[test]
    fn test_bcp47() {
        assert_eq!(AppLanguage::En.bcp47(), "en-US");
        assert_eq!(AppLanguage::Ru.bcp47(), "ru-RU");
        assert_eq!(AppLanguage::Zh.bcp47(), "zh-CN");
    }

    #[test]
    fn test_native_name() {
        assert_eq!(AppLanguage::En.native_name(), "English");
        assert_eq!(AppLanguage::Ru.native_name(), "Русский");
        assert_eq!(AppLanguage::Zh.native_name(), "简体中文");
    }

    #[test]
    fn test_flag() {
        assert_eq!(AppLanguage::Ru.flag(), "🇷🇺");
        assert_eq!(AppLanguage::Zh.flag(), "🇨🇳");
        assert_eq!(AppLanguage::En.flag(), "🇬🇧");
    }

    #[test]
    fn test_current_resolution() {
        with_backend(Arc::new(MemoryPrefs::new()), |p| {
            p.remove(LocaleManager::STORAGE_KEY);
            assert_eq!(AppLanguage::current(), AppLanguage::En);
            p.set_string(LocaleManager::STORAGE_KEY, "ru");
            assert_eq!(AppLanguage::current(), AppLanguage::Ru);
            p.set_string(LocaleManager::STORAGE_KEY, "garbage");
            assert_eq!(AppLanguage::current(), AppLanguage::En);
            p.remove(LocaleManager::STORAGE_KEY);
        });
    }

    #[test]
    fn test_lookup_and_key_fallback() {
        let manager = LocaleManager::with_prefs(Some(AppLanguage::En), Arc::new(MemoryPrefs::new()), || None);
        assert_eq!(manager.t("nav.home"), "Home");
        assert_eq!(manager.t("totally.unknown.key.xyz"), "totally.unknown.key.xyz");
    }

    #[test]
    fn test_interpolation_replaces_and_leaves_unknown() {
        let manager = LocaleManager::with_prefs(Some(AppLanguage::En), Arc::new(MemoryPrefs::new()), || None);
        let full = manager.t_args("onb.step", &[("n", "2"), ("t", "3")]);
        assert!(full.contains('2'));
        assert!(full.contains('3'));
        assert!(!full.contains("{n}"));
        let partial = manager.t_args("onb.step", &[("n", "2")]);
        assert!(partial.contains("{t}"));
    }

    #[test]
    fn test_localized_strings_current_fallback() {
        with_backend(Arc::new(MemoryPrefs::new()), |p| {
            p.set_string(LocaleManager::STORAGE_KEY, "ru");
            assert_eq!(LocalizedStrings::current("nav.home"), "Главная");
            assert_eq!(LocalizedStrings::current("no.such.key"), "no.such.key");
            p.remove(LocaleManager::STORAGE_KEY);
        });
    }

    #[test]
    fn test_table_parity_both_directions() {
        let (en, ru, zh) = (keys(AppLanguage::En), keys(AppLanguage::Ru), keys(AppLanguage::Zh));
        assert_eq!(en, ru, "en↔ru key diff: {:?}", en.symmetric_difference(&ru).collect::<Vec<_>>());
        assert_eq!(en, zh, "en↔zh key diff: {:?}", en.symmetric_difference(&zh).collect::<Vec<_>>());
    }

    /// EmberTests.testLocalizationCompleteness.
    #[test]
    fn test_localization_completeness() {
        let en = keys(AppLanguage::En);
        for lang in [AppLanguage::Ru, AppLanguage::Zh] {
            let other = keys(lang);
            let missing: Vec<_> = en.difference(&other).collect();
            assert!(missing.is_empty(), "Missing translations: {missing:?}");
        }
    }

    /// specs/01 §8: 252 keys per language.
    #[test]
    fn table_sizes_match_swift() {
        for lang in AppLanguage::ALL_CASES {
            assert_eq!(LocalizedStrings::table(lang).len(), 252);
        }
    }

    #[test]
    fn first_launch_system_language_is_persisted() {
        let p = Arc::new(MemoryPrefs::new());
        let m = LocaleManager::with_prefs(None, p.clone(), || Some("ru-RU".into()));
        assert_eq!(m.language, AppLanguage::Ru);
        assert_eq!(p.string(LocaleManager::STORAGE_KEY).as_deref(), Some("ru"));
        // Stored value wins over the system language afterwards.
        let m = LocaleManager::with_prefs(None, p.clone(), || Some("zh-Hans-CN".into()));
        assert_eq!(m.language, AppLanguage::Ru);
        let p2 = Arc::new(MemoryPrefs::new());
        assert_eq!(LocaleManager::with_prefs(None, p2.clone(), || Some("zh-Hans-CN".into())).language, AppLanguage::Zh);
        let p3 = Arc::new(MemoryPrefs::new());
        assert_eq!(LocaleManager::with_prefs(None, p3.clone(), || None).language, AppLanguage::En);
        assert_eq!(p3.string(LocaleManager::STORAGE_KEY).as_deref(), Some("en"));
        let mut m = LocaleManager::with_prefs(None, p3.clone(), || Some("de".into()));
        m.set_language(AppLanguage::Zh);
        assert_eq!(p3.string(LocaleManager::STORAGE_KEY).as_deref(), Some("zh"));
    }

    #[test]
    fn transcription_model_description_composes_keys() {
        let m = LocaleManager::with_prefs(Some(AppLanguage::En), Arc::new(MemoryPrefs::new()), || None);
        let giga = crate::models::TranscriptionCatalog::spec("gigaam-v3-rnnt").unwrap();
        let expected = m.t("model.gigaam.desc") + " · " + &m.t("model.ramHint").replace("{g}", "1");
        assert_eq!(m.transcription_model_description(giga), expected);
        let tiny = crate::models::TranscriptionCatalog::spec("tinyasr-en-ru-uk").unwrap();
        assert_eq!(m.transcription_model_description(tiny), m.t("model.tinyasr.desc"));
    }
}

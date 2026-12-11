//! Ember 2.0 migration (Rust-port addition): Chinese is no longer a product language. Runs once
//! on the first 2.0 launch, before `LocaleManager` reads `ember.language`:
//! 1. UI language `ember.language = zh` → `en` (summaries follow the UI language, so they switch
//!    to English too; there is no separate summary-language preference). The TinyASR language
//!    keeps its 1.7.1 behaviour: `ember.tinyASRLanguage` unset / `interface` meant automatic
//!    detection under a Chinese UI (`TinyASRLanguage.languageCode`), so it is pinned to `auto`
//!    instead of silently following the new English UI.
//! 2. Starter templates seeded in Chinese (`ember.templatesLanguage = zh`): every built-in file
//!    still byte-identical to the 1.7.1 zh text is rewritten in the (migrated) UI language; a
//!    user-edited one is kept as is, a deleted one stays deleted, custom templates are never
//!    touched. `ember.templatesLanguage` then names that language, so the regular seeding (which
//!    rewrites every present built-in on a language change) leaves the kept files alone.
//!    `ember.templatesVersion` is not touched: a stale version keeps its 1.7.1 refresh semantics.
//!
//! Fresh installs need nothing here: the first-launch rule maps a `zh*` system language to
//! English ([`LocaleManager::resolve_system_language`]). Guard key [`GUARD_KEY`].

use std::fs;
use std::path::Path;

use crate::generated::builtin_templates::LEGACY_ZH_FINGERPRINTS;
use crate::localization::{AppLanguage, LocaleManager};
use crate::prefs::{self, PrefsBackend};
use crate::settings::{TinyASRLanguage, keys};
use crate::summary_templates::{SummaryTemplates, write_atomic};

/// Set once the migration ran (fresh installs included).
pub const GUARD_KEY: &str = "ember.chineseRemoved";
/// The retired language's raw value as 1.7.1 persisted it.
const LEGACY_RAW: &str = "zh";

/// What the one-time migration changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// `ember.language` was `zh` and is now `en`.
    pub ui_language_reset: bool,
    /// `ember.tinyASRLanguage` (unset / `interface` under the zh UI) was pinned to `auto`.
    pub tiny_asr_auto: bool,
    /// Untouched zh starter files rewritten in the UI language.
    pub reseeded: Vec<&'static str>,
    /// User-edited zh starter files left as they were.
    pub kept: Vec<&'static str>,
}

/// Runs the migration against the standard defaults and templates folder; `None` when it
/// already ran.
pub fn run() -> Option<Outcome> {
    run_in(&*prefs::standard(), &ember_platform::paths::templates_dir())
}

/// [`run`] against an explicit backend and templates folder.
pub fn run_in(p: &dyn PrefsBackend, templates_dir: &Path) -> Option<Outcome> {
    run_with(p, templates_dir, LEGACY_ZH_FINGERPRINTS)
}

fn run_with(p: &dyn PrefsBackend, templates_dir: &Path, fingerprints: &[(&'static str, u64)]) -> Option<Outcome> {
    if p.bool(GUARD_KEY).unwrap_or(false) {
        return None;
    }
    let mut out = Outcome::default();
    if p.string(LocaleManager::STORAGE_KEY).as_deref() == Some(LEGACY_RAW) {
        p.set_string(LocaleManager::STORAGE_KEY, AppLanguage::En.raw_value());
        out.ui_language_reset = true;
        let tiny = p.string(keys::TINY_ASR_LANGUAGE).as_deref().and_then(TinyASRLanguage::from_raw);
        if matches!(tiny, None | Some(TinyASRLanguage::Interface)) {
            p.set_string(keys::TINY_ASR_LANGUAGE, TinyASRLanguage::Auto.raw_value());
            out.tiny_asr_auto = true;
        }
    }
    if p.string(SummaryTemplates::SEEDED_LANGUAGE_KEY).as_deref() == Some(LEGACY_RAW) {
        let lang = AppLanguage::current_in(p);
        for &(file, fingerprint) in fingerprints {
            let url = templates_dir.join(file);
            let Ok(content) = fs::read(&url) else { continue };
            if fnv1a64(&content) != fingerprint {
                out.kept.push(file);
                continue;
            }
            let Some(builtin) = SummaryTemplates::builtins().iter().find(|b| b.file == file) else { continue };
            let v = builtin.variant(lang);
            if write_atomic(&url, &SummaryTemplates::file_content(v.name, v.description, v.body)).is_ok() {
                out.reseeded.push(file);
            } else {
                out.kept.push(file);
            }
        }
        p.set_string(SummaryTemplates::SEEDED_LANGUAGE_KEY, lang.raw_value());
    }
    p.set_bool(GUARD_KEY, true);
    Some(out)
}

/// FNV-1a 64 — the fingerprint `gen/main.swift` records for each 1.7.1 zh starter file.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::MemoryPrefs;
    use std::path::PathBuf;

    fn scratch_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ember-core-drop-zh-{}", crate::models::new_uuid_string()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Stand-in for a 1.7.1 zh starter file (the real texts are no longer compiled in).
    fn legacy(file: &str) -> String {
        SummaryTemplates::file_content(&format!("旧 {file}"), "说明", "# 标题\n正文")
    }

    fn fingerprints() -> Vec<(&'static str, u64)> {
        SummaryTemplates::builtins().iter().map(|b| (b.file, fnv1a64(legacy(b.file).as_bytes()))).collect()
    }

    fn zh_user(dir: &Path) -> MemoryPrefs {
        let p = MemoryPrefs::new();
        p.set_string(LocaleManager::STORAGE_KEY, "zh");
        p.set_bool(SummaryTemplates::EVER_SEEDED_KEY, true);
        p.set_string(SummaryTemplates::SEEDED_LANGUAGE_KEY, "zh");
        p.set_i64(SummaryTemplates::TEMPLATES_VERSION_KEY, SummaryTemplates::TEMPLATES_VERSION);
        for b in SummaryTemplates::builtins() {
            fs::write(dir.join(b.file), legacy(b.file)).unwrap();
        }
        p
    }

    #[test]
    fn fnv1a64_matches_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x85944171f73967e8);
    }

    #[test]
    fn generated_fingerprints_cover_every_builtin() {
        let files: Vec<_> = LEGACY_ZH_FINGERPRINTS.iter().map(|(f, _)| *f).collect();
        let builtins: Vec<_> = SummaryTemplates::builtins().iter().map(|b| b.file).collect();
        assert_eq!(files, builtins);
    }

    #[test]
    fn zh_user_moves_to_english_untouched_starters_reseeded_edited_kept() {
        let dir = scratch_dir();
        let p = zh_user(&dir);
        let daily = SummaryTemplates::builtins()[1].file;
        let demo = SummaryTemplates::builtins()[6].file;
        fs::write(dir.join(daily), "---\nname: 我的日报\ndescription: 自定义\n---\n\n# 我的\n").unwrap();
        fs::remove_file(dir.join(demo)).unwrap();
        fs::write(dir.join("Custom.md"), "自定义模板").unwrap();

        let out = run_with(&p, &dir, &fingerprints()).unwrap();
        assert!(out.ui_language_reset);
        assert!(out.tiny_asr_auto, "1.7.1 zh UI + interface = auto-detect; kept as auto");
        assert_eq!(p.string(keys::TINY_ASR_LANGUAGE).as_deref(), Some("auto"));
        assert_eq!(out.kept, vec![daily]);
        assert_eq!(out.reseeded.len(), 6);
        assert_eq!(p.string(LocaleManager::STORAGE_KEY).as_deref(), Some("en"));
        assert_eq!(AppLanguage::current_in(&p), AppLanguage::En);
        assert_eq!(p.string(SummaryTemplates::SEEDED_LANGUAGE_KEY).as_deref(), Some("en"));
        assert_eq!(p.i64(SummaryTemplates::TEMPLATES_VERSION_KEY), Some(SummaryTemplates::TEMPLATES_VERSION));
        assert!(fs::read_to_string(dir.join("Standard.md")).unwrap().starts_with("---\nname: Standard\n"));
        assert!(fs::read_to_string(dir.join(daily)).unwrap().contains("我的日报"));
        assert!(!dir.join(demo).exists(), "a deleted starter stays deleted");
        assert_eq!(fs::read_to_string(dir.join("Custom.md")).unwrap(), "自定义模板");

        // The regular seeding afterwards keeps the edited file (language and version unchanged).
        SummaryTemplates::seed_builtins_in(AppLanguage::En, &p, &dir);
        assert!(fs::read_to_string(dir.join(daily)).unwrap().contains("我的日报"));
        assert!(!dir.join(demo).exists());

        // Once only.
        p.set_string(LocaleManager::STORAGE_KEY, "zh");
        assert_eq!(run_with(&p, &dir, &fingerprints()), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zh_templates_follow_a_russian_ui() {
        let dir = scratch_dir();
        let p = zh_user(&dir);
        p.set_string(LocaleManager::STORAGE_KEY, "ru");
        let out = run_with(&p, &dir, &fingerprints()).unwrap();
        assert!(!out.ui_language_reset);
        assert!(!out.tiny_asr_auto);
        assert_eq!(p.string(keys::TINY_ASR_LANGUAGE), None);
        assert_eq!(out.reseeded.len(), 8);
        assert_eq!(p.string(LocaleManager::STORAGE_KEY).as_deref(), Some("ru"));
        assert_eq!(p.string(SummaryTemplates::SEEDED_LANGUAGE_KEY).as_deref(), Some("ru"));
        assert!(fs::read_to_string(dir.join("Standard.md")).unwrap().contains("name: Стандартный\n"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn non_chinese_and_fresh_installs_only_set_the_guard() {
        let dir = scratch_dir();
        fs::write(dir.join("Standard.md"), "custom").unwrap();
        let p = MemoryPrefs::new();
        p.set_string(LocaleManager::STORAGE_KEY, "ru");
        p.set_string(SummaryTemplates::SEEDED_LANGUAGE_KEY, "ru");
        assert_eq!(run_with(&p, &dir, &fingerprints()), Some(Outcome::default()));
        assert_eq!(p.string(LocaleManager::STORAGE_KEY).as_deref(), Some("ru"));
        assert_eq!(p.string(SummaryTemplates::SEEDED_LANGUAGE_KEY).as_deref(), Some("ru"));
        assert_eq!(fs::read_to_string(dir.join("Standard.md")).unwrap(), "custom");
        assert_eq!(p.bool(GUARD_KEY), Some(true));

        let fresh = MemoryPrefs::new();
        assert_eq!(run_in(&fresh, &dir), Some(Outcome::default()));
        assert_eq!(fresh.string(LocaleManager::STORAGE_KEY), None);
        assert_eq!(LocaleManager::resolve_system_language("zh-Hans-CN"), AppLanguage::En);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zh_ui_tiny_asr_language_keeps_1_7_1_behaviour() {
        let dir = scratch_dir();
        // Explicit choices stay; `interface` / garbage (both read as `interface`) become `auto`.
        for (stored, want) in
            [("interface", "auto"), ("bogus", "auto"), ("auto", "auto"), ("en", "en"), ("ru", "ru"), ("uk", "uk")]
        {
            let p = MemoryPrefs::new();
            p.set_string(LocaleManager::STORAGE_KEY, "zh");
            p.set_string(keys::TINY_ASR_LANGUAGE, stored);
            let out = run_in(&p, &dir).unwrap();
            assert_eq!(out.tiny_asr_auto, matches!(stored, "interface" | "bogus"), "{stored}");
            assert_eq!(p.string(keys::TINY_ASR_LANGUAGE).as_deref(), Some(want), "{stored}");
            let code = TinyASRLanguage::from_raw(want).unwrap().language_code(AppLanguage::current_in(&p));
            assert_eq!(code, if want == "auto" { None } else { Some(want) }, "{stored}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The real 1.7.1 starter files, written by Swift itself: `EMBER_LEGACY_TEMPLATES` names a
    /// folder with `zh/`, `en/`, `ru/` sub-folders, each holding the 8 files exactly as
    /// `SummaryTemplates.fileContent` wrote them (dumped by compiling the unmodified
    /// `BuiltinTemplates.swift` like `gen/generate.sh`). Every untouched zh file must be
    /// recognised and re-seeded, and the en/ru files must equal what 2.0 seeds (so en/ru users
    /// see no change). Skipped when the variable is unset.
    #[test]
    fn real_1_7_1_starter_files_if_provided() {
        let Some(src) = std::env::var_os("EMBER_LEGACY_TEMPLATES").map(PathBuf::from) else { return };
        for lang in [AppLanguage::En, AppLanguage::Ru] {
            for b in SummaryTemplates::builtins() {
                let v = b.variant(lang);
                let swift = fs::read_to_string(src.join(lang.raw_value()).join(b.file)).unwrap();
                assert_eq!(swift, SummaryTemplates::file_content(v.name, v.description, v.body), "{lang:?} {}", b.file);
            }
        }
        let dir = scratch_dir();
        let p = MemoryPrefs::new();
        p.set_string(LocaleManager::STORAGE_KEY, "zh");
        p.set_bool(SummaryTemplates::EVER_SEEDED_KEY, true);
        p.set_string(SummaryTemplates::SEEDED_LANGUAGE_KEY, "zh");
        p.set_i64(SummaryTemplates::TEMPLATES_VERSION_KEY, SummaryTemplates::TEMPLATES_VERSION);
        for b in SummaryTemplates::builtins() {
            fs::copy(src.join("zh").join(b.file), dir.join(b.file)).unwrap();
        }
        let out = run_in(&p, &dir).unwrap();
        let all: Vec<_> = SummaryTemplates::builtins().iter().map(|b| b.file).collect();
        assert_eq!(out.reseeded, all);
        assert!(out.kept.is_empty());
        for b in SummaryTemplates::builtins() {
            assert_eq!(fs::read_to_string(dir.join(b.file)).unwrap(), fs::read_to_string(src.join("en").join(b.file)).unwrap());
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}

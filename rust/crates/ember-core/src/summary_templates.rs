//! `Summary/SummaryTemplates.swift` + `Summary/BuiltinTemplates.swift`: user-selectable summary
//! templates stored as `.md` files (YAML header + body = system prompt) under
//! `<App Support>/Templates`, and the 8 built-ins seeded per app language. Built-in texts are
//! generated from the Swift source (`gen/generate.sh` → `generated/builtin_templates.rs`).

use std::fs;
use std::path::PathBuf;

use crate::generated::builtin_templates as builtin_gen;
use crate::localization::AppLanguage;
use crate::prefs::{self, PrefsBackend};
use crate::swift_str as ss;

/// A user-selectable summary template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummaryTemplate {
    pub id: String,
    pub name: String,
    pub description: String,
    pub body: String,
    pub is_standard: bool,
    pub file_url: Option<PathBuf>,
}

/// Parsed template file (`parse` result tuple).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTemplate {
    pub name: String,
    pub description: String,
    pub body: String,
}

/// One language variant of a built-in template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinVariant {
    pub name: &'static str,
    pub description: &'static str,
    pub body: &'static str,
}

/// A built-in template: stable English file name + native ru/en/zh variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Builtin {
    pub file: &'static str,
    pub ru: BuiltinVariant,
    pub en: BuiltinVariant,
    pub zh: BuiltinVariant,
}

impl Builtin {
    pub fn variant(&self, lang: AppLanguage) -> &BuiltinVariant {
        match lang {
            AppLanguage::Ru => &self.ru,
            AppLanguage::En => &self.en,
            AppLanguage::Zh => &self.zh,
        }
    }
}

pub struct SummaryTemplates;

impl SummaryTemplates {
    pub const STANDARD_ID: &'static str = "standard";
    pub const PLACEHOLDER: &'static str = "{{LANGUAGE}}";
    /// Built-ins were seeded at least once (a deleted built-in then stays deleted).
    pub const EVER_SEEDED_KEY: &'static str = builtin_gen::EVER_SEEDED_KEY;
    /// Language the built-ins currently reflect; a change triggers a re-seed.
    pub const SEEDED_LANGUAGE_KEY: &'static str = builtin_gen::SEEDED_LANGUAGE_KEY;
    /// Content version — bumped when any built-in text changes.
    pub const TEMPLATES_VERSION: i64 = builtin_gen::TEMPLATES_VERSION;
    pub const TEMPLATES_VERSION_KEY: &'static str = builtin_gen::TEMPLATES_VERSION_KEY;

    /// `builtins`: Standard, Daily, Interview, 1:1, Final interview, To-do, Demo, Grooming.
    pub fn builtins() -> &'static [Builtin] {
        builtin_gen::BUILTINS
    }

    /// `standardBuiltin` (`Standard.md`).
    pub fn standard_builtin() -> &'static Builtin {
        &builtin_gen::BUILTINS[0]
    }

    /// The templates folder, created when missing (`folder()`).
    pub fn folder() -> PathBuf {
        let dir = ember_platform::paths::templates_dir();
        if !dir.exists() {
            let _ = fs::create_dir_all(&dir);
        }
        dir
    }

    /// Serializes a template file: YAML header + body.
    pub fn file_content(name: &str, description: &str, body: &str) -> String {
        format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}")
    }

    /// Parses a template file: `name`/`description` from the YAML header (falling back to
    /// the filename / empty); the body is everything after the header, trimmed.
    /// SummaryTemplates.swift:56-72.
    pub fn parse(content: &str, fallback_name: &str) -> ParsedTemplate {
        let mut name = fallback_name.to_string();
        let mut description = String::new();
        let mut body = content;
        if ss::has_prefix(content, "---\n") {
            let rest = &content[4..];
            if let Some(end) = rest.find("\n---\n") {
                let header = &rest[..end];
                body = &rest[end + 5..];
                for line in header.split('\n') {
                    let Some(colon) = ss::first_index_of(line, ":") else { continue };
                    let key = ss::lowercased(ss::trim_ws(&line[..colon]));
                    let value = ss::trim_ws(&line[colon + 1..]);
                    if key == "name" && !value.is_empty() {
                        name = value.to_string();
                    }
                    if key == "description" {
                        description = value.to_string();
                    }
                }
            }
        }
        ParsedTemplate { name, description, body: ss::trim_wsnl(body).to_string() }
    }

    /// Rewrites `Standard.md` from the built-in body for the current app language.
    pub fn restore_standard() -> Option<PathBuf> {
        let v = Self::standard_builtin().variant(AppLanguage::current());
        let url = Self::folder().join(Self::standard_builtin().file);
        let content = Self::file_content(v.name, v.description, v.body);
        write_atomic(&url, &content).ok().map(|_| url)
    }

    /// All templates in the folder, Standard first then by name (`localizedCaseInsensitiveCompare`).
    /// The id is the slugged file stem. Seeds the built-ins first. SummaryTemplates.swift:85-102.
    pub fn all() -> Vec<SummaryTemplate> {
        Self::seed_builtins(AppLanguage::current());
        let dir = Self::folder();
        let files: Vec<PathBuf> = fs::read_dir(&dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| ss::lowercased(e) == "md"))
                    .collect()
            })
            .unwrap_or_default();
        let mut templates: Vec<SummaryTemplate> = files
            .into_iter()
            .filter_map(|url| {
                let content = fs::read_to_string(&url).ok()?;
                let stem = url.file_stem()?.to_string_lossy().into_owned();
                let id = Self::slug(&stem);
                let parsed = Self::parse(&content, &stem);
                Some(SummaryTemplate {
                    is_standard: id == Self::STANDARD_ID,
                    id,
                    name: parsed.name,
                    description: parsed.description,
                    body: parsed.body,
                    file_url: Some(url),
                })
            })
            .collect();
        ss::sort_by_less(&mut templates, |a, b| {
            if a.is_standard != b.is_standard {
                return a.is_standard;
            }
            ss::localized_case_insensitive_compare(&a.name, &b.name) == std::cmp::Ordering::Less
        });
        templates
    }

    pub fn template(id: &str) -> Option<SummaryTemplate> {
        Self::all().into_iter().find(|t| t.id == id)
    }

    /// Rendered system prompt: the template body with `{{LANGUAGE}}` filled in; `None` when
    /// the id is unknown or the body empty (caller falls back to `SummaryPrompts.system`).
    pub fn rendered_system(id: &str, language_code: &str) -> Option<String> {
        let t = Self::template(id)?;
        if t.body.is_empty() {
            return None;
        }
        Some(t.body.replace(Self::PLACEHOLDER, Self::language_name(language_code)))
    }

    /// English name of the language for `{{LANGUAGE}}` (ru/zh, anything else English).
    pub fn language_name(code: &str) -> &'static str {
        match ss::prefix(code, 2) {
            "ru" => "Russian",
            "zh" => "Chinese",
            _ => "English",
        }
    }

    /// Filename stem → stable id: lowercased, non-alphanumerics → "-", runs collapsed.
    pub fn slug(stem: &str) -> String {
        let mapped: String = ss::lowercased(stem).chars().map(|c| if ss::is_alphanumeric(c) { c } else { '-' }).collect();
        let collapsed = ss::split_graphemes(&mapped, |g| g == "-").join("-");
        if collapsed.is_empty() { "template".to_string() } else { collapsed }
    }

    /// Seeds the built-ins on first launch and refreshes them whenever the app language or
    /// `TEMPLATES_VERSION` changes; a later refresh only rewrites built-ins still present.
    /// BuiltinTemplates.swift:44-62.
    pub fn seed_builtins(lang: AppLanguage) {
        Self::seed_builtins_in(lang, &*prefs::standard(), &Self::folder());
    }

    /// [`Self::seed_builtins`] against an explicit backend and folder.
    pub fn seed_builtins_in(lang: AppLanguage, p: &dyn PrefsBackend, dir: &std::path::Path) {
        let ever_seeded = p.bool(Self::EVER_SEEDED_KEY).unwrap_or(false);
        let seeded_lang = p.string(Self::SEEDED_LANGUAGE_KEY);
        let version_bumped = p.integer(Self::TEMPLATES_VERSION_KEY) < Self::TEMPLATES_VERSION;
        if !(!ever_seeded || seeded_lang.as_deref() != Some(lang.raw_value()) || version_bumped) {
            return;
        }
        for builtin in Self::builtins() {
            let url = dir.join(builtin.file);
            let exists = url.exists();
            if ever_seeded && !exists {
                continue;
            }
            let v = builtin.variant(lang);
            let _ = write_atomic(&url, &Self::file_content(v.name, v.description, v.body));
        }
        p.set_bool(Self::EVER_SEEDED_KEY, true);
        p.set_string(Self::SEEDED_LANGUAGE_KEY, lang.raw_value());
        p.set_i64(Self::TEMPLATES_VERSION_KEY, Self::TEMPLATES_VERSION);
    }
}

/// `String.write(to:atomically: true, encoding: .utf8)`: temp file in the same dir + rename.
pub(crate) fn write_atomic(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    let tmp = dir.join(format!(".{}.{}.tmp", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(), crate::models::new_uuid_string()));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    //! SummaryTemplatesTests.swift (+ seeding behavior on a scratch folder).
    use super::*;
    use crate::prefs::MemoryPrefs;

    #[test]
    fn test_parse_header() {
        let content = "---\nname: My Template\ndescription: A short note\n---\n\nBody line one.\nBody line two.";
        let parsed = SummaryTemplates::parse(content, "fallback");
        assert_eq!(parsed.name, "My Template");
        assert_eq!(parsed.description, "A short note");
        assert_eq!(parsed.body, "Body line one.\nBody line two.");
    }

    #[test]
    fn test_parse_no_header_falls_back_to_filename() {
        let parsed = SummaryTemplates::parse("Just a body, no header.", "notes");
        assert_eq!(parsed.name, "notes");
        assert_eq!(parsed.description, "");
        assert_eq!(parsed.body, "Just a body, no header.");
    }

    #[test]
    fn test_file_content_round_trips() {
        let file = SummaryTemplates::file_content("Round", "trip", "Hello {{LANGUAGE}}.");
        let parsed = SummaryTemplates::parse(&file, "x");
        assert_eq!(parsed.name, "Round");
        assert_eq!(parsed.description, "trip");
        assert_eq!(parsed.body, "Hello {{LANGUAGE}}.");
    }

    #[test]
    fn test_language_substitution() {
        let body = "Write in {{LANGUAGE}} only.";
        assert_eq!(
            body.replace(SummaryTemplates::PLACEHOLDER, SummaryTemplates::language_name("ru")),
            "Write in Russian only."
        );
    }

    #[test]
    fn test_language_name_three_languages() {
        assert_eq!(SummaryTemplates::language_name("ru"), "Russian");
        assert_eq!(SummaryTemplates::language_name("zh"), "Chinese");
        assert_eq!(SummaryTemplates::language_name("en"), "English");
        assert_eq!(SummaryTemplates::language_name("xx"), "English");
    }

    #[test]
    fn test_builtins_are_well_formed() {
        assert_eq!(SummaryTemplates::builtins().len(), 8);
        let files: Vec<_> = SummaryTemplates::builtins().iter().map(|b| b.file).collect();
        let unique: std::collections::HashSet<_> = files.iter().collect();
        assert_eq!(unique.len(), files.len(), "built-in filenames must be unique");
        assert!(files.contains(&"Standard.md"));
        for builtin in SummaryTemplates::builtins() {
            for lang in AppLanguage::ALL_CASES {
                let v = builtin.variant(lang);
                let tag = format!("{} {}", builtin.file, lang.raw_value());
                assert!(!v.name.is_empty(), "{tag} name");
                assert!(!v.description.is_empty(), "{tag} description");
                assert!(v.body.contains("# "), "{tag} must define a title line");
                assert!(!v.body.contains(SummaryTemplates::PLACEHOLDER), "{tag} is native — no {{{{LANGUAGE}}}} token");
                let parsed = SummaryTemplates::parse(&SummaryTemplates::file_content(v.name, v.description, v.body), "x");
                assert_eq!(parsed.name, v.name);
                assert_eq!(parsed.body, v.body);
            }
        }
    }

    #[test]
    fn test_builtin_variant_per_language() {
        let standard = SummaryTemplates::standard_builtin();
        assert_eq!(standard.variant(AppLanguage::Ru).name, "Стандартный");
        assert_eq!(standard.variant(AppLanguage::En).name, "Standard");
        assert_eq!(standard.variant(AppLanguage::Zh).name, "标准");
    }

    #[test]
    fn test_slug() {
        assert_eq!(SummaryTemplates::slug("Standard"), "standard");
        assert_eq!(SummaryTemplates::slug("Протокол встречи"), "протокол-встречи");
        assert_eq!(SummaryTemplates::slug("Meeting  Notes!"), "meeting-notes");
        assert_eq!(SummaryTemplates::slug(""), "template");
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ember-core-{tag}-{}", crate::models::new_uuid_string()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn seeding_creates_refreshes_and_respects_deletions() {
        let p = MemoryPrefs::new();
        let dir = scratch_dir("seed");
        SummaryTemplates::seed_builtins_in(AppLanguage::Ru, &p, &dir);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 8);
        let std_path = dir.join("Standard.md");
        assert!(fs::read_to_string(&std_path).unwrap().contains("name: Стандартный"));
        assert_eq!(p.bool(SummaryTemplates::EVER_SEEDED_KEY), Some(true));
        assert_eq!(p.string(SummaryTemplates::SEEDED_LANGUAGE_KEY).as_deref(), Some("ru"));
        assert_eq!(p.i64(SummaryTemplates::TEMPLATES_VERSION_KEY), Some(5));
        // Same language + version: no rewrite.
        fs::write(&std_path, "custom").unwrap();
        SummaryTemplates::seed_builtins_in(AppLanguage::Ru, &p, &dir);
        assert_eq!(fs::read_to_string(&std_path).unwrap(), "custom");
        // Deleted built-in stays deleted on a language switch; present ones are rewritten.
        let daily = dir.join(SummaryTemplates::builtins()[1].file);
        fs::remove_file(&daily).unwrap();
        SummaryTemplates::seed_builtins_in(AppLanguage::En, &p, &dir);
        assert!(!daily.exists());
        assert!(fs::read_to_string(&std_path).unwrap().contains("name: Standard\n"));
        fs::remove_dir_all(&dir).unwrap();
    }
}

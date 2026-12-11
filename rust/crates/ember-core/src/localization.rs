//! `Localization/Localization.swift` + `LocalizedStrings.swift`: languages, the runtime
//! locale manager and the en/ru string tables (generated, see `gen/generate.sh`). Ember 2.0
//! dropped 1.7.1's Chinese (`zh`); users who had it are moved to English by
//! [`crate::chinese_removal`].

use crate::generated::strings;
use crate::models::{TranscriptionEngine, TranscriptionModelSpec};
use crate::prefs;

/// UI language (`AppLanguage`). Raw values are persisted under `ember.language`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AppLanguage {
    En,
    Ru,
}

impl AppLanguage {
    /// `AppLanguage.allCases` (declaration order).
    pub const ALL_CASES: [AppLanguage; 2] = [AppLanguage::En, AppLanguage::Ru];

    pub fn raw_value(self) -> &'static str {
        match self {
            AppLanguage::En => "en",
            AppLanguage::Ru => "ru",
        }
    }

    /// `AppLanguage(rawValue:)`.
    pub fn from_raw(raw: &str) -> Option<AppLanguage> {
        match raw {
            "en" => Some(AppLanguage::En),
            "ru" => Some(AppLanguage::Ru),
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
        }
    }

    pub fn bcp47(self) -> &'static str {
        match self {
            AppLanguage::En => "en-US",
            AppLanguage::Ru => "ru-RU",
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            AppLanguage::En => "🇬🇧",
            AppLanguage::Ru => "🇷🇺",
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
    /// first-launch system rule (`Locale.preferredLanguages.first`: `ru*`→ru, else en — a
    /// `zh*` system language is English since 2.0), which is persisted immediately.
    /// Localization.swift:52-64.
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

    /// First-launch rule on a BCP-47 tag (`hasPrefix("ru")` → ru, else en; 1.7.1's `zh` → zh
    /// arm is gone with the language).
    pub fn resolve_system_language(preferred: &str) -> AppLanguage {
        if crate::swift_str::has_prefix(preferred, "ru") { AppLanguage::Ru } else { AppLanguage::En }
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

/// Strings added by the Rust port (no Swift 1.7.1 counterpart): `(key, en, ru)`, sorted by
/// key. Consulted after the generated tables; a key must never shadow a generated one (tested).
/// Every crate adding user-facing text that Swift 1.7.1 did not have puts it here.
pub static RUST_ONLY_STRINGS: &[(&str, &str, &str)] = &[
    (
        "model.gigachat.desc",
        "Sber's GigaChat 3.1 Lightning, trained for Russian. Mixture of experts: 10B weights, only 1.8B active per token — runs about as fast as a 2–3B model",
        "GigaChat 3.1 Lightning от Сбера, обучена для русского языка. Смесь экспертов: 10B весов, на каждый токен работает только 1.8B — по скорости как модель на 2–3B",
    ),
    (
        "model.qwen35.desc",
        "New 2026 generation: hybrid linear attention keeps long meetings fast and light on memory; Russian transcripts take ~15% fewer tokens",
        "Новое поколение 2026 года: гибридное линейное внимание — длинные встречи обрабатываются быстрее и с меньшим расходом памяти; русская расшифровка занимает ~15% меньше токенов",
    ),
    (
        "model.qwen35_9b.desc",
        "Largest of the new generation and the most accurate on Russian benchmarks; about 2× slower than Qwen3.5 4B on long meetings. Takes ~6.5 GB of memory while summarizing — for Macs with 16 GB or more",
        "Самая крупная модель нового поколения и самая точная на русских бенчмарках; на длинных встречах примерно вдвое медленнее Qwen3.5 4B. Во время конспекта занимает ~6,5 ГБ памяти — для Маков с 16 ГБ и больше",
    ),
    ("models.group.next", "New generation — Qwen3.5 · GigaChat", "Новое поколение — Qwen3.5 · GigaChat"),
    ("overlay2.unavailable", "AI unavailable — check the cloud key, connection or local model. Retrying…", "ИИ недоступен — проверьте ключ облака, сеть или локальную модель. Пробую снова…"),
    ("settings.cloud.active", "Key active", "Ключ активен"),
    ("settings.cloud.checking", "Checking…", "Проверяю…"),
    ("settings.cloud.delete", "Delete key", "Удалить ключ"),
    ("settings.cloud.invalid", "The key didn't work — check it", "Ключ не подошёл — проверьте его"),
    ("settings.cloud.local", "On this Mac", "На Mac"),
    ("settings.cloud.localNote", "Nothing leaves your Mac.", "Ничего не уходит с Mac."),
    ("settings.cloud.model", "Model", "Модель"),
    ("settings.cloud.offline", "{name} is unreachable — using the local model", "{name} недоступен — работает локальная модель"),
    ("settings.cloud.privacy", "The transcript goes to {name} servers.", "Транскрипт уходит на серверы {name}."),
    ("settings.cloud.save", "Verify & save", "Проверить и сохранить"),
    ("settings.cloud.title", "Where to make summaries", "Где делать саммари"),
    ("settings.cloud.unreachable", "No connection to {name} — try later", "Нет связи с {name} — попробуйте позже"),
    ("settings2.autoSummary", "Summary after recording", "Саммари после записи"),
    ("settings2.autoSummary.desc", "When off, create it from the meeting", "Если выключено — создайте вручную в карточке встречи"),
    ("settings2.calendar.denied", "No access", "Нет доступа"),
    ("settings2.calendar.desc", "Uses the event that's on when recording starts", "Берём название события, которое идёт во время записи"),
    ("settings2.calendar.granted", "Access granted", "Доступ есть"),
    ("settings2.calendar.open", "Open Settings", "Открыть настройки"),
    ("settings2.data", "Data location", "Где хранятся данные"),
    ("settings2.data.desc", "Meetings, transcripts and summaries", "Встречи, расшифровки и саммари"),
    ("settings2.deferred", "Process after calls", "Обрабатывать после звонков"),
    ("settings2.deferred.desc", "Back-to-back calls? Processing waits so your Mac stays fast", "Звонки подряд? Расшифровка подождёт, чтобы Mac не тормозил"),
    ("settings2.deferred.needsAuto", "Works with automatic summaries (Summary tab)", "Работает вместе с автосаммари (вкладка «Саммари»)"),
    ("settings2.devices.desc", "Used for new recordings", "Будут использоваться в новых записях"),
    ("settings2.export", "Markdown folder", "Папка для Markdown"),
    ("settings2.export.desc", "Saved as .md in day folders (11.12.2026) — works as an Obsidian vault", "Сохраняются .md в папки по дням (11.12.2026) — подходит для Obsidian"),
    ("settings2.gigaam.ruOnly", "GigaAM recognizes Russian only", "GigaAM распознаёт только русскую речь"),
    ("settings2.group.calls", "Calls", "Звонки"),
    ("settings2.group.compact", "Compact — TinyASR", "Компактная — TinyASR"),
    ("settings2.group.data", "Data", "Данные"),
    ("settings2.group.export", "Export", "Экспорт"),
    ("settings2.group.live", "Live notes", "Подсказки во время звонка"),
    ("settings2.group.localModels", "Local models", "Локальные модели"),
    ("settings2.group.newGen", "New generation", "Новое поколение"),
    ("settings2.group.qwen3", "Qwen3 — previous generation", "Qwen3 — прошлое поколение"),
    ("settings2.group.russian", "Russian — GigaAM", "Для русского — GigaAM"),
    ("settings2.group.speechModels", "Recognition models", "Модели распознавания"),
    ("settings2.language.desc", "Speech language is set in the Speech tab", "Язык распознавания — во вкладке «Речь»"),
    ("settings2.launchAtLogin", "Open at login", "Открывать при входе в систему"),
    ("settings2.launchAtLogin.approve", "Allow it in System Settings → Login Items", "Разрешите в Настройках → Объекты входа"),
    ("settings2.launchAtLogin.desc", "So call recording is ready right away", "Чтобы автозапись звонков работала сразу"),
    ("settings2.live", "Live notes during calls", "Конспект поверх окон"),
    ("settings2.live.cloudNeedsKey", "Cloud needs a key — add it in the Summary tab", "Для облака нужен ключ — добавьте его во вкладке «Саммари»"),
    ("settings2.live.desc", "A small panel with topics and points as the call goes", "Темы и тезисы разговора в маленьком окне, по ходу звонка"),
    ("settings2.live.model", "Runs on", "Чем генерировать"),
    ("settings2.live.needsModel", "This model isn't downloaded yet", "Модель ещё не скачана"),
    ("settings2.live.unavailable", "Needs the Qwen3 1.7B model or a cloud key", "Нужна модель Qwen3 1.7B или ключ облака"),
    ("settings2.mcp.access", "Agent access to meetings", "Доступ агентов к встречам"),
    ("settings2.mcp.access.desc", "Claude Code, Codex, Cursor and others can read transcripts and summaries. Read-only, nothing leaves this Mac", "Claude Code, Codex, Cursor и другие смогут читать расшифровки и саммари. Только чтение, всё остаётся на Mac"),
    ("settings2.mcp.copied", "Copied", "Скопировано"),
    ("settings2.mcp.copy", "Copy", "Копировать"),
    ("settings2.mcp.group", "AI agents (MCP)", "ИИ-агенты (MCP)"),
    ("settings2.mcp.hint.cli", "Run in Terminal", "Выполните в Терминале"),
    ("settings2.mcp.hint.cursor", "Paste into ~/.cursor/mcp.json", "Вставьте в ~/.cursor/mcp.json"),
    ("settings2.mcp.hint.json", "Other agents: add under mcpServers", "Другие агенты: добавьте в mcpServers"),
    ("settings2.mcp.server", "Server command", "Команда сервера"),
    ("settings2.mcp.setup", "Connect an agent", "Подключить агента"),
    ("settings2.mcp.setup.desc", "Any MCP client works", "Подойдёт любой MCP-клиент"),
    ("settings2.model.gigaam.desc", "Best for Russian speech, no punctuation", "Лучше всех понимает русскую речь, без пунктуации"),
    ("settings2.model.tinyasr.desc", "Fast offline English, Russian and Ukrainian", "Быстро и офлайн: английский, русский, украинский"),
    ("settings2.notifications.desc", "When a recording starts and ends", "О начале и конце записи"),
    ("settings2.speechLanguage.desc", "Used by TinyASR", "Для модели TinyASR"),
    ("settings2.summaryModel.gigachat3.1:10b-a1.8b", "By Sber: strong in Russian, fast", "От Сбера: сильна в русском, быстрая"),
    ("settings2.summaryModel.qwen3.5:2b", "Fastest, but may miss details", "Самая быстрая, но может упустить детали"),
    ("settings2.summaryModel.qwen3.5:4b", "Best balance of speed and quality", "Лучший баланс скорости и качества"),
    ("settings2.summaryModel.qwen3.5:9b", "Most accurate, but slower", "Самая точная, но медленнее"),
    ("settings2.summaryModel.qwen3:1.7b", "Lightest Qwen3", "Самая лёгкая из Qwen3"),
    ("settings2.summaryModel.qwen3:1.7b-dwq", "Light, more accurate than plain 1.7B", "Лёгкая, точнее обычной 1.7B"),
    ("settings2.summaryModel.qwen3:4b", "Original Qwen3 4B", "Исходная Qwen3 4B"),
    ("settings2.summaryModel.qwen3:4b-2507", "Updated 4B, more accurate than the original", "Обновлённая 4B, точнее исходной"),
    ("settings2.summaryModel.qwen3:8b", "Largest Qwen3, the slowest", "Самая крупная из Qwen3, медленная"),
    ("settings2.summaryModel.qwen3:8b-dwq", "More accurate than plain 8B, same memory", "Точнее обычной 8B при той же памяти"),
    ("settings2.systemAudio", "Computer audio", "Звук компьютера"),
    ("settings2.systemDefault", "Default output", "Звук по умолчанию"),
    ("settings2.tab.integrations", "Integrations", "Интеграции"),
    ("settings2.tab.speech", "Speech", "Речь"),
    ("settings2.template.desc", "Templates are .md files in a folder you can edit", "Шаблоны — файлы .md в папке, их можно править"),
    ("speech.appleSiliconOnly", "Apple Silicon only", "Только для Apple Silicon"),
    (
        "speech.tinyasr.needsAppleSilicon",
        "TinyASR works only on Macs with Apple Silicon. Choose GigaAM in Settings → Speech.",
        "TinyASR работает только на Mac с Apple Silicon. Выберите GigaAM в Настройки → Речь.",
    ),
    ("toast.glmFellBack", "GLM unavailable — using the local model", "GLM недоступен — работает локальная модель"),
    ("whatsnew2.close", "Close", "Закрыть"),
    ("whatsnew2.cta", "Let's go", "Поехали"),
    ("whatsnew2.stat.hours", "after hours of use", "после часов работы"),
    ("whatsnew2.stat.idle", "memory at idle", "памяти в покое"),
    ("whatsnew2.stat.switch", "to switch meetings", "переключение встреч"),
    (
        "whatsnew2.subtitle",
        "Faster and lighter. Your meetings, templates and settings are all here.",
        "Быстрее и легче. Встречи, шаблоны и настройки — на месте.",
    ),
    (
        "whatsnew2.t.cloud.desc",
        "Pick a provider and model. If the cloud fails, the local model takes over.",
        "Выберите провайдера и модель. Облако недоступно — справится локальная.",
    ),
    ("whatsnew2.t.cloud.title", "DeepSeek and GLM", "DeepSeek и GLM"),
    (
        "whatsnew2.t.mcp.desc",
        "Any AI agent can search your meetings — only if you turn it on.",
        "Любой ИИ-агент может искать по вашим встречам — если вы включите.",
    ),
    ("whatsnew2.t.mcp.title", "MCP for AI agents", "MCP для ИИ-агентов"),
    ("whatsnew2.t.models.desc", "{models} — summaries right on your Mac.", "{models} — саммари прямо на Mac."),
    ("whatsnew2.t.models.title", "New local models", "Новые модели"),
    ("whatsnew2.t.native.desc", "AppKit and Core Animation: redraws in 2–3 ms.", "AppKit и Core Animation: перерисовка за 2–3 мс."),
    ("whatsnew2.t.native.title", "Native interface", "Нативный интерфейс"),
    (
        "whatsnew2.t.speakers.desc",
        "Sound from your speakers rarely shows up a second time as “Me”.",
        "Звук из динамиков почти не дублируется как «Я».",
    ),
    ("whatsnew2.t.speakers.title", "Cleaner “Me” and “Speaker”", "Точнее «Я» и «Собеседник»"),
    (
        "whatsnew2.t.speech.desc",
        "TinyASR and GigaAM replace Whisper: far smaller and faster. Real download progress.",
        "TinyASR и GigaAM вместо Whisper: в разы меньше и быстрее. Загрузка с честным прогрессом.",
    ),
    ("whatsnew2.t.speech.title", "Lighter speech models", "Лёгкие модели речи"),
    ("whatsnew2.title", "Rewritten from scratch in Rust", "Переписан с нуля на Rust"),
    ("whatsnew2.unit.mb", "MB", "МБ"),
    ("whatsnew2.unit.ms", "ms", "мс"),
];

/// The string tables (`LocalizedStrings`).
pub struct LocalizedStrings;

impl LocalizedStrings {
    /// The raw table of one language (`LocalizedStrings.en/ru`), sorted by key.
    pub fn table(language: AppLanguage) -> &'static [(&'static str, &'static str)] {
        match language {
            AppLanguage::En => strings::EN,
            AppLanguage::Ru => strings::RU,
        }
    }

    /// `table[language]?[key]`, then [`RUST_ONLY_STRINGS`].
    pub fn get(language: AppLanguage, key: &str) -> Option<&'static str> {
        let table = Self::table(language);
        if let Ok(i) = table.binary_search_by(|(k, _)| k.as_bytes().cmp(key.as_bytes())) {
            return Some(table[i].1);
        }
        let i = RUST_ONLY_STRINGS.binary_search_by(|(k, ..)| k.as_bytes().cmp(key.as_bytes())).ok()?;
        let (_, en, ru) = RUST_ONLY_STRINGS[i];
        Some(match language {
            AppLanguage::En => en,
            AppLanguage::Ru => ru,
        })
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
    }

    #[test]
    fn test_native_name() {
        assert_eq!(AppLanguage::En.native_name(), "English");
        assert_eq!(AppLanguage::Ru.native_name(), "Русский");
    }

    #[test]
    fn test_flag() {
        assert_eq!(AppLanguage::Ru.flag(), "🇷🇺");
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
        let (en, ru) = (keys(AppLanguage::En), keys(AppLanguage::Ru));
        assert_eq!(en, ru, "en↔ru key diff: {:?}", en.symmetric_difference(&ru).collect::<Vec<_>>());
    }

    /// Ember 2.0 ships English and Russian only.
    #[test]
    fn only_english_and_russian_are_offered() {
        assert_eq!(AppLanguage::ALL_CASES, [AppLanguage::En, AppLanguage::Ru]);
        assert_eq!(AppLanguage::from_raw("zh"), None);
        let p = MemoryPrefs::new();
        p.set_string(LocaleManager::STORAGE_KEY, "zh");
        assert_eq!(AppLanguage::current_in(&p), AppLanguage::En);
    }

    /// EmberTests.testLocalizationCompleteness (en/ru only since 2.0).
    #[test]
    fn test_localization_completeness() {
        let missing: Vec<_> = keys(AppLanguage::En).difference(&keys(AppLanguage::Ru)).copied().collect();
        assert!(missing.is_empty(), "Missing translations: {missing:?}");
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
        let m = LocaleManager::with_prefs(None, p.clone(), || Some("en-US".into()));
        assert_eq!(m.language, AppLanguage::Ru);
        // A Chinese system language is English since 2.0 (zh is no longer offered).
        let p2 = Arc::new(MemoryPrefs::new());
        assert_eq!(LocaleManager::with_prefs(None, p2.clone(), || Some("zh-Hans-CN".into())).language, AppLanguage::En);
        assert_eq!(p2.string(LocaleManager::STORAGE_KEY).as_deref(), Some("en"));
        let p3 = Arc::new(MemoryPrefs::new());
        assert_eq!(LocaleManager::with_prefs(None, p3.clone(), || None).language, AppLanguage::En);
        assert_eq!(p3.string(LocaleManager::STORAGE_KEY).as_deref(), Some("en"));
        let mut m = LocaleManager::with_prefs(None, p3.clone(), || Some("de".into()));
        m.set_language(AppLanguage::Ru);
        assert_eq!(p3.string(LocaleManager::STORAGE_KEY).as_deref(), Some("ru"));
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

    #[test]
    fn rust_only_strings_are_sorted_complete_and_never_shadow_generated_keys() {
        let keys: Vec<&str> = RUST_ONLY_STRINGS.iter().map(|(k, ..)| *k).collect();
        assert!(keys.windows(2).all(|w| w[0].as_bytes() < w[1].as_bytes()), "RUST_ONLY_STRINGS must be sorted, unique: {keys:?}");
        for (k, en, ru) in RUST_ONLY_STRINGS {
            assert!(!en.is_empty() && !ru.is_empty(), "{k}: every language needed");
            for lang in AppLanguage::ALL_CASES {
                let generated = LocalizedStrings::table(lang);
                assert!(generated.binary_search_by(|(g, _)| g.as_bytes().cmp(k.as_bytes())).is_err(), "{k} shadows a generated key");
            }
            assert_eq!(LocalizedStrings::lookup(AppLanguage::Ru, k), *ru);
            assert_eq!(LocalizedStrings::lookup(AppLanguage::En, k), *en);
        }
    }
}

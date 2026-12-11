# ember-core — public API

Pure logic ported from `native/Modules/Core/Core/Sources` (T08). Everything below is re-exported at
the crate root (`ember_core::X`) unless a module path is given. Swift names → snake_case; Swift
`static func` → associated fn on a unit struct; Swift `Int` → `i64`; `Date` → `SystemTime`.

## Localization (`localization`)
| Rust | Swift |
|---|---|
| `enum AppLanguage { En, Ru }` (1.7.1's `Zh` dropped in 2.0) — `ALL_CASES`, `raw_value()`, `from_raw(&str)` (`"zh"` → `None`), `id()`, `native_name()`, `bcp47()`, `flag()` | `AppLanguage` |
| `AppLanguage::current()` / `current_in(&dyn PrefsBackend)` — `ember.language`, missing/unknown → `En` | `AppLanguage.current` |
| `LocaleManager { pub language }`, `STORAGE_KEY = "ember.language"` | `LocaleManager` |
| `LocaleManager::new(Option<AppLanguage>)` — explicit → stored → first launch: `Locale.preferredLanguages.first` `ru*`→Ru, else En (`zh*` too), **persisted immediately** | `init(language:)` |
| `LocaleManager::with_prefs(lang, Arc<dyn PrefsBackend>, preferred_first: FnOnce()->Option<String>)`, `resolve_system_language(&str)` | (testable seams) |
| `set_language(lang)` (persists; animation is the UI's) · `t(key) -> String` · `t_args(key, &[("n","2")])` · `transcription_model_description(&TranscriptionModelSpec)` | `setLanguage`, `t`, `t(_:_:)`, `transcriptionModelDescription` |
| `LocalizedStrings::current(key)`, `current_args(key, args)`, `lookup(lang, key)` (lang → en → key), `get(lang, key) -> Option<&'static str>`, `table(lang) -> &[(&str,&str)]` (sorted by key) | `LocalizedStrings.current`, `.table`, `.en/.ru` |
| `RUST_ONLY_STRINGS: &[(key, en, ru)]` — port-only strings, sorted, never shadow generated keys | — |
| `chinese_removal::{run(), run_in(&dyn PrefsBackend, &Path) -> Option<Outcome { ui_language_reset, tiny_asr_auto, reseeded, kept }>, GUARD_KEY = "ember.chineseRemoved"}` — one-time 2.0 migration (`ember.language` zh → en; `ember.tinyASRLanguage` unset/`interface` under the zh UI → `auto`, 1.7.1's effective auto-detect; zh starter templates still byte-identical to 1.7.1 → re-seeded in the UI language, user-edited kept; `ember.templatesLanguage` → that language) | — |
| `localization::interpolate(String, args)`, `localization::preferred_language_first()` | `{name}` replace, `Locale.preferredLanguages.first` |

Tables are generated: `gen/generate.sh` compiles `LocalizedStrings.swift` unmodified with swiftc and
emits `src/generated/strings.rs` (252 keys × en/ru; the zh table is skipped since 2.0).

## Models (`models`)
- `TranscriptSource { Mic, System, Unknown }` — `raw_value()/from_raw()`, `tag()` (`[mic]`/`[mac]`/None); serde lowercase.
- `TranscriptSegment { id, meeting_id, text, start_seconds, end_seconds, source }` — `new(meeting_id, text, start, end, source)` (uppercase UUID id), `timecode()` (`mm:ss`).
- `Meeting { id, title, created_at, updated_at, duration_seconds: Option<f64>, participant_count: Option<i64>, folder_path: Option<String>, template_id }` — `Meeting::new(title)` = Swift defaults.
- `MeetingSummary { tldr, decisions, tasks, markdown, edited_at: Option<SystemTime> }` (Default) · `SummaryTask { id, text, assignee }` (serde = Swift Codable keys, `assignee` omitted when None), `SummaryTask::new(text, assignee)`.
- `ModelBadge { Recommended, Balanced }` · `ModelDownloadState { Absent, Downloading(f64), Ready, Failed(String) }`.
- `OnboardingLogic::{LANG_ORDER, title(lang), subtitle(ui, card), flag(lang), next_enabled(Option<&ModelDownloadState>)}`.
- `ProcessingStage { Queued, Transcribe, Summarize }` — `raw_value/from_raw`, `title_key()`, `plan(summarize)`; `ProcessingProgress { stage, step, total }`.
- `RecordingStatus { Idle, Starting, Recording, Paused, Completed }` — `raw_value/from_raw`.
- `SummaryModelSpec { id, repo_id, display_name, size_mb, context_tokens, ram_hint_gb, badge, note_key }` · `SummaryCatalog::{DEFAULT_ID, ALL, groups(), spec(id)}`.
- `TranscriptionEngine { WhisperKit, GigaAM, TinyASR }` · `TranscriptionModelSpec { id, display_name, size_mb, ram_hint_gb, engine }` · `TranscriptionCatalog::{TINY_ASR_ID, GIGAAM_ID, ALL, groups(), spec(id), engine(id), default_id(), is_available(id), badge(spec)}` (machine-aware: Intel Macs → default GigaAM, TinyASR unavailable) (unknown id → WhisperKit).
- `CatalogGroup<S> { title_key, models: Vec<&'static S> }`.
- `GigaAMFiles::{REPO, NAMES, url(name) -> String}`.
- `models::new_uuid_string()` — Swift `UUID().uuidString`.

## Logic (`logic`, `grounding`)
- `MeetingSearch::filter(&[Meeting], query, AppLanguage) -> Vec<Meeting>` (title or `HH:mm` clock match).
- `Nav::adjacent_index(count, current: Option<i64>, delta) -> Option<i64>`.
- `LiveMerge::apply(confirmed, fresh, confirmed_samples, total_samples) -> LiveMergeResult { confirmed, live, confirmed_samples }`; `apply_with_rate(…, sample_rate)`; `SAMPLE_RATE = 16000`.
- `TranscriptMerge::merge(mic, system)`, `merge_with(mic, system, MergeParams)` (`MergeParams::default()` = Swift defaults 6 / 0.6 / 0.85 / 3 / 0.65 / 5 / 1.5 plus Rust-only `span_threshold` 0.7, `span_gap` 1.5, `trim_threshold` 0.65 — spanning-bleed and sentence-trim tiers, PLAN.md §10; a threshold > 1 disables its tier; a trimmed mic segment keeps its id with shortened text/bounds); helpers `tokenize`, `tokenize_ordered` (alphanumeric runs; 1.7.1's CJK bigrams dropped in 2.0), `content_tokens`, `lcs_length` (generic over `T: PartialEq`), `containment_ratio`, `jaccard`.
- `SummaryMarkdown::{extract_title, tldr_title, title}` (`title(md)` = Swift `title(from:)`).
- `SummarySanitize::{dedupe_sections, clean(md, transcript), strip_speaker, is_bullet, is_section_heading, normalize_bullet, drop_empty_sections}`.
- `SpeakerLabel::{text(source, me, them), tag(source, me_short, them_short)}` → `Option<String>`.
- `SummaryGrounding::{roster(transcript), key_numbers(transcript, cap), key_numbers_default(transcript) /*cap 20*/, verified_facts(facts, transcript)}`.

## Settings (`settings`, `prefs`)
- `trait PrefsBackend` (NSUserDefaults semantics; missing = None): `contains, remove, bool, set_bool, string, set_string, f64, set_f64, i64, set_i64, date, set_date, data, set_data, strings, set_strings, integer` (0 if missing).
- `UserDefaultsPrefs` → `ember_platform::prefs` (exact CF types). `MemoryPrefs` (+ `value(key) -> Option<PrefValue>`) for tests/tools.
- `prefs::standard() -> Arc<dyn PrefsBackend>` (= `UserDefaults.standard`); `prefs::with_backend(Arc<B>, |b| …)` swaps it for the current thread (tests).
- `SettingsStore` (instance = Swift `@Published` properties; setters write immediately, then call observers): `new()`, `with_prefs(Arc<dyn PrefsBackend>)`, `observe(Fn(SettingsField))`; getters/setters `summary_model_id`, `whisper_model_id`, `tiny_asr_language`, `calendar_titles_enabled`, `auto_summary`, `notifications_enabled`, `export_folder_path`, `preferred_mic_uid`, `preferred_system_uid`, `deferred_processing`, `summary_template_id`, `deepseek_model`, `live_overlay`, `live_overlay_model`, `live_overlay_local_model` (`set_<name>`). Swift's `notifyOnStart` was dropped in 2.0 (recording start always shows the plain toast; a stored `ember.notifyOnStart` is ignored).
- Static getters: `calendar_titles_on()`, `cloud_model_id(p) -> Option<String>`, `current_summary_model_id()`, `current_whisper_model_id()`, `current_tiny_asr_language() -> Option<&'static str>`, `notifications_on()`, `auto_summary_on()`, `deferred_processing_on()`, `live_overlay_on()`, `live_overlay_model_route()`, `live_overlay_local_model_id()`, `current_summary_template_id()`, `preferred_mic_uid_static() -> Option<String>` (Swift static `preferredMicUID()`; renamed because the instance getter has that name), `default_export_folder()` (flavor dir via `ember_platform::paths::default_export_dir`), `export_folder()`.
- Key consts `SettingsStore::*_KEY`. **Cloud API keys live in `ember-store`** (`secret_store::cloud_key(p)`); deleting a key must also remove its model key (and `GLM_REGION_KEY`).
- Cloud providers (2.0, `cloud`): `CloudProvider { DeepSeek, Glm }` — `id`, `display_name`, `account` (SecretStore), `model_key`, `max_transcript_chars`; `CloudRegion { Global, China }` (GLM: api.z.ai / open.bigmodel.cn); `SummaryEngine { Local, Cloud(p) }` — `resolve(stored, has_key)` (nothing stored → DeepSeek iff it has a key = 1.x behaviour), `active_cloud(stored, has_key)`. `SettingsStore`: `glm_model`, `cloud_model(p)`/`set_cloud_model`, `cloud_region(p)`/`set_cloud_region`, `summary_engine(has_key)`/`set_summary_engine`; statics `cloud_model_id(p)`, `cloud_region_static(p)`, `active_cloud_provider(has_key)`.
- `TinyASRLanguage { Interface, Auto, En, Ru, Uk }` — `raw_value/from_raw`, `language_code(AppLanguage) -> Option<&'static str>`.
- `settings::keys::*` — every `ember.*` key of specs/08 §3 (ONBOARDED, LANGUAGE, THEME, ACCENT, SIDEBAR_WIDTH, OVERLAY_MAX_HEIGHT, …, UPDATE_LAST_CHECK (CFDate), UPDATE_NOTIFIED, SECRET_DELETED_PREFIX).
- `settings::live_context_ids::{LOCAL_MODEL_ID, ALLOWED_LOCAL_IDS}` (from `LiveContextLogic`; ember-summary re-uses them).

| Key | Type | Default (absent) |
|---|---|---|
| ember.summaryModel | String | `SettingsStore::default_summary_model_id`: not onboarded → `qwen3.5:4b` (`SummaryCatalog::DEFAULT_ID`); onboarded → `qwen3:4b-2507` (`SWIFT_DEFAULT_ID`, existing users never auto-switch); invalid → that default. Onboarding persists the choice on finish. |
| ember.whisperModel | String | `openai_whisper-large-v3_turbo` (invalid → default) |
| ember.tinyASRLanguage | String | `interface` (invalid → interface) |
| ember.autoSummary / notifications | Bool | true |
| ember.deferredProcessing / calendarTitles / liveOverlay | Bool | false |
| ember.exportFolder | String | `~/Documents/<dir_name>` (also when "") |
| ember.micDevice / systemDevice / deepseekModel / glmModel | String | "" |
| ember.summaryEngine (2.0) | String | absent → DeepSeek if its key exists, else local |
| ember.glmRegion (2.0) | String | "" = api.z.ai; `cn` = open.bigmodel.cn |
| ember.agentAccess (2.0) | Bool | false — opt-in for the bundled `ember-mcp`; the helper re-reads it on every tool call (`SettingsStore::agent_access`) |
| ember.summaryTemplate | String | `standard` (also when "" in static getter) |
| ember.liveOverlayModel | String | `auto` (unknown → auto) |
| ember.liveOverlayLocalModel | String | `qwen3:1.7b-dwq` (not allowed → default) |
| ember.language | String | first-launch system rule, written immediately; 1.7.1's `zh` → `en` once (`chinese_removal`) |
| ember.chineseRemoved (2.0) | Bool | false — guard of the one-time Chinese removal |
| ember.theme | String | `auto` · ember.accent String `ember` |
| ember.templatesLanguage String nil · ember.templatesVersion Int 0 · ember.seededStarterTemplates.v1 Bool false | | |

## Summary templates (`summary_templates`)
- `SummaryTemplate { id, name, description, body, is_standard, file_url: Option<PathBuf> }`, `ParsedTemplate { name, description, body }`.
- `SummaryTemplates::{STANDARD_ID, PLACEHOLDER, EVER_SEEDED_KEY, SEEDED_LANGUAGE_KEY, TEMPLATES_VERSION (5), TEMPLATES_VERSION_KEY}`.
- `folder()` (`ember_platform::paths::templates_dir()`, created), `file_content(name, desc, body)`, `parse(content, fallback_name)`, `restore_standard() -> Option<PathBuf>`, `all()` (seeds first; Standard first, then `localizedCaseInsensitiveCompare`), `template(id)`, `rendered_system(id, language_code) -> Option<String>`, `language_name(code)`, `slug(stem)`, `seed_builtins(lang)`, `seed_builtins_in(lang, &dyn PrefsBackend, &Path)`.
- `builtins() -> &'static [Builtin]` (8, generated from BuiltinTemplates.swift), `standard_builtin()`; `Builtin { file, ru, en }.variant(lang) -> &BuiltinVariant { name, description, body }`. The generator also emits `LEGACY_ZH_FINGERPRINTS` (FNV-1a 64 of each 1.7.1 zh starter file) for `chinese_removal`.

## Export (`export`)
`SummaryExport::{front_matter(md, title, created_at, type_label), strip_front_matter(content), date_folder(created_at) /*dd.MM.yyyy*/, file_name(title, created_at), write(md, title, created_at, type_label, folder) -> Option<PathBuf>}` — dates via `ember_platform::format::date_current_locale`.

## Theme state (`theme`) and toasts (`toast`)
- `AppTheme { Light, Dark, Auto }` — `raw_value/from_raw/id`, `color_scheme() -> Option<ColorScheme { Light, Dark }>`.
- `AccentPreset { id, base, text_dark, text_light }` (hex `RRGGBB`): `EMBER, EMERALD, BLUE, VIOLET, PINK, TEAL`, `ALL`, `preset(id)` (unknown → ember), `current()` (lazy from `ember.accent`).
- `ThemeManager { pub theme, pub accent_id }` — `new()`, `with_prefs(..)`, `set_theme(theme)`, `set_accent(preset)` (updates `AccentPreset::current()` + persists). Colors: ember-design.
- `ToastInfo { id: Uuid, text, tone: ToastTone { Info, Good, Warn, Error } }` — `new(text, tone)`, `info(text)`; `==` compares ids only.

## Swift string semantics (`swift_str`)
Helpers other crates may reuse for parity: `is_alphanumeric` (CharacterSet.alphanumerics), `is_decimal_digit`, `is_whitespace`, `is_whitespace_or_newline`, `character_is_number`, `lowercased`, `nfc`, `swift_eq`, `trim_ws`, `trim_wsnl`, `trim_chars`, `has_prefix`, `count`, `prefix`, `drop_first`, `first_index_of`, `split_graphemes`, `alphanumeric_words`, `find_case_insensitive`, `localized_case_insensitive_compare`, `localized_case_insensitive_contains`, `sort_by_less`.

## Not in ember-core
`Format`/`DateGroup`/`ModelPaths` → `ember_platform::{format, paths}`; `AudioLevel` → ember-audio; `LiveContext` → ember-summary; `SecretStore`, DeepSeek key fns, `TemplateStore` → ember-store; `ReleaseNotes`/`UpdateLogic` → ember-updater; `SummaryService`/`SummaryPrompts`/`ThinkStripper` → ember-summary; `ModelCardState` → ember-design.

# ember-core — porting notes

Source: `native/Modules/Core/Core/Sources/{Logic/{AppLogic,Diarization,SummaryGrounding},Models/* (− ModelPaths),
Localization/*, Summary/{SummaryTemplates,BuiltinTemplates}, Settings/SettingsStore, Theme/AppTheme (state),
Toast/ToastInfo, Export/SummaryExport}.swift` at release/1.7.1.

## Generated, not retyped
- `src/generated/strings.rs` and `src/generated/builtin_templates.rs` come from `gen/generate.sh`, which compiles
  `LocalizedStrings.swift` and `BuiltinTemplates.swift` **unmodified** (plus `gen/stubs.swift`) with swiftc and
  dumps the evaluated literals. Re-run after any Swift text change.

## Verification
- Swift tests ported 1:1 (same cases/expectations): LocalizationTests, DiarizationLogicTests, SummaryExportTests,
  SummaryTemplatesTests, SettingsStoreTests (non-secret), OnboardingTests (logic: language table, catalogs, groups,
  gating, accent presets, localization keys), MainFlowTests (search, nav, LiveMerge, title extraction, TranscriptMerge,
  ProcessingStage), SummaryLogicTests (title/TL;DR, sanitize, auto-summary setting, SummaryGroundingTests),
  TranscriptionLogicTests (`testCatalogEngineMapping`), EmberTests (`testCatalogs`, `testLocalizationCompleteness`).
- Differential oracle (`tests/oracle.rs`): `gen/oracle/run.sh` compiles the real Swift logic files and records outputs
  for an adversarial corpus (Greek final sigma, İ, ß, combining marks, Devanagari, full-width and
  Arabic digits, Kelvin sign / long s under case-insensitive regex, CRLF, NBSP/em space, ligatures, duplicate and
  equal-start segments, malformed YAML headers). The Rust port matches every output.

## Semantics reproduced
- Swift `Character` = extended grapheme cluster (`count`, `prefix`, `dropFirst`, `firstIndex(of:)`, `split`, `hasPrefix`
  boundary) via unicode-segmentation.
- `CharacterSet.alphanumerics` = General_Category L/M/N, `.decimalDigits` = Nd, `.whitespaces` = Zs + TAB,
  `.whitespacesAndNewlines` = Z* + LF…CR + NEL (icu_properties). `Character.isNumber` = Numeric_Type ≠ None.
- `String.lowercased()` = per-scalar full lowercase mapping (no final-sigma context; `ΟΔΟΣ` → `οδοσ`).
- `NSRegularExpression` patterns (`keyNumbers`, fact tags) run on the `regex` crate: same leftmost-first semantics,
  `\d` = Nd, case-insensitive simple folding (verified by the oracle incl. U+212A/U+017F).
- `localizedCaseInsensitiveCompare` / `localizedCaseInsensitiveContains` call NSString directly (current locale).
- Sorting with Swift `<` predicates is stable (`sort_by_less`), as Swift's `sorted(by:)`.
- Swift `String` equality/hashing is canonical equivalence: set/LCS keys (merge tokens, bullet keys, grounding words,
  roster dedup, generic-title match, search) are NFC-normalized. Observable outputs equal Swift's up to NFC (the only
  difference: `tokenize_ordered`/`normalize_bullet` return NFC strings; both are internal comparison keys).
- `UUID().uuidString` → uppercase hyphenated (`models::new_uuid_string`).
- `String.write(atomically:)` → temp file in the same directory + rename.
- Swift `Int(x)` from `Double` (LiveMerge) → `as i64` (truncation; Swift traps on NaN/overflow, Rust saturates — unreachable with real timecodes).

## Quirks kept as-is
- `SummaryExport.frontMatter` ignores `title`; `DateFormatter()` without locale (current locale/time zone).
- `seedBuiltins` gate exactly as Swift (`!everSeeded || lang changed || version bumped`); deleted built-ins stay deleted.
- `SettingsStore` setters write even when the value is unchanged (`didSet`).
- `LocaleManager` persists the system-derived language on first launch.

## Deviations (structural only, no behavior change)
- `UserDefaults.standard` → `prefs::standard()` (NSUserDefaults through `ember_platform::prefs`); tests swap it per thread
  with `prefs::with_backend` + `MemoryPrefs` instead of touching the real defaults domain.
- `SettingsStore.preferredMicUID()` (static) is `preferred_mic_uid_static()` — Rust can't overload it with the instance getter.
- `@Published`/`ObservableObject` → `SettingsStore::observe` callback; `withAnimation` in `setLanguage` is the UI's job.
- DeepSeek key accessors (`deepseekKey/setDeepseekKey/deleteDeepseekKey`) need `SecretStore` → implemented in ember-store.
- `AppTheme.colorScheme` returns `theme::ColorScheme` (no SwiftUI); accent hex → colors in ember-design.
- `SettingsStoreTests.testExportFolderDefaultsToDocumentsEmberSubfolder` asserts the flavor dir name
  (`Ember` prod / `Ember RS` dev) instead of the literal `Ember`.
- Tests of other crates' code in the same Swift files (SummaryService budgets/chunks/prompts, ThinkStripper,
  TranscriptionService, AudioLevel, Format, ModelPaths, MeetingStore, ModelCardState, SageIntegration) are ported by
  their owners.

## Ember 2.0: Chinese removed (owner decision, PLAN.md §10)
- `AppLanguage` = en/ru; `gen/main.swift` skips `LocalizedStrings.zh` and the zh built-in variants (Swift sources
  unchanged; the gen/oracle stubs keep `case zh` only so those sources compile). A `zh*` system language → English.
- Zh-only logic dropped: CJK character bigrams in `tokenize_ordered`/`content_tokens`, full-width sentence
  terminators in the bleed trim, zh generic titles/filler stems — only Whisper produced Chinese transcripts. The
  oracle corpus lost its CJK/kana/Hangul strings, the zh markdown/merge cases and the zh language codes
  (`oracle_expected.json` regenerated; the remaining outputs are unchanged).
- `chinese_removal` (first 2.0 launch, guard `ember.chineseRemoved`): `ember.language = zh` → `en`; with
  `ember.templatesLanguage = zh`, built-ins byte-identical to the 1.7.1 zh text (FNV-1a fingerprints from the
  generator) are rewritten in the UI language, user-edited ones are kept, deleted ones stay deleted, and
  `ember.templatesLanguage` is set to the UI language so the regular seeding does not overwrite the kept ones.

// Settings / Onboarding / What's New reference cases (T19). Names are the contract with
// rust/crates/ember-visual-diff/src/catalog/screens/settings.rs (fixtures mirrored there).
import Core
import DesignSystem
import SummaryService
import SwiftUI
import TranscriptionService
import UpdaterService

@MainActor final class Env {
    let transcription = TranscriptionService()
    let summary = SummaryService()
    let updater = UpdaterService()
    let settings = SettingsStore()
    let theme = ThemeManager()
    let templates = TemplateStore()
}

struct SettingsCase {
    let name: String
    let width: CGFloat
    let height: CGFloat
    let scheme: ColorScheme
    let language: AppLanguage
    let description: String
    /// Mutates fixtures/stores before the view is created.
    let setup: @MainActor (Env) -> Void
    let view: @MainActor (Env) -> AnyView
}

/// Baseline store values (Swift defaults + a fixed export folder).
@MainActor func baseline(_ e: Env) {
    let s = e.settings
    s.whisperModelId = TranscriptionCatalog.defaultId
    s.summaryModelId = SummaryCatalog.defaultId
    s.tinyASRLanguage = .interface
    s.autoSummary = true
    s.notificationsEnabled = true
    s.notifyOnStart = true
    s.deferredProcessing = false
    s.calendarTitlesEnabled = false
    s.liveOverlay = false
    s.liveOverlayModel = "auto"
    s.liveOverlayLocalModel = LiveContextLogic.localModelId
    s.exportFolderPath = "/Users/demo/Documents/Ember"
    s.preferredMicUID = ""
    s.preferredSystemUID = ""
    s.summaryTemplateId = "standard"
    s.deepseekModel = ""
    e.updater.phase = .idle
    e.updater.autoUpdate = true
}

private let release = UpdateRelease(version: "1.8.0", notes: "", downloadURL: URL(string: "https://example.com/e.zip")!,
                                    sha256: nil, sha256AssetURL: nil, sizeBytes: 1, publishedAt: nil, isPrerelease: false)

let notesShort = """
## Что нового
- **Живой контекст** — подсказки по ходу встречи
- Шаблоны саммари можно импортировать из `.md`
"""

let notesLong = """
## Highlights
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
- And another one, so the scroll variant is chosen
"""

let notesZh = """
## 新功能
- **实时上下文** — 会议进行中即可获得提示
- 可从 `.md` 导入摘要模板
"""

@MainActor private func settings(_ e: Env) -> AnyView {
    AnyView(SettingsView(transcription: e.transcription, summary: e.summary))
}

@MainActor private func onboarding(_ e: Env) -> AnyView {
    AnyView(OnboardingView(transcription: e.transcription, summary: e.summary, onComplete: {}))
}

private func sc(_ name: String, _ h: CGFloat, _ scheme: ColorScheme, _ lang: AppLanguage, _ desc: String,
                _ setup: @escaping @MainActor (Env) -> Void) -> SettingsCase {
    SettingsCase(name: name, width: 900, height: h, scheme: scheme, language: lang, description: desc,
                 setup: setup, view: settings)
}

private func ob(_ name: String, _ scheme: ColorScheme, _ lang: AppLanguage, _ step: String, mixed: Bool) -> SettingsCase {
    SettingsCase(name: name, width: 1000, height: 720, scheme: scheme, language: lang,
                 description: "OnboardingView step \(step)", setup: { e in
                     SettingsFixture.onboardingStep = step
                     if mixed {
                         e.transcription.states = ModelFixture.transcription
                         e.summary.states = ModelFixture.summary
                     }
                 }, view: onboarding)
}

private func wn(_ name: String, _ scheme: ColorScheme, _ lang: AppLanguage, _ md: String) -> SettingsCase {
    SettingsCase(name: name, width: 1000, height: 720, scheme: scheme, language: lang,
                 description: "WhatsNewOverlay", setup: { _ in },
                 view: { _ in AnyView(WhatsNewOverlay(version: "1.7.1", markdown: md, onClose: {})) })
}

@MainActor let settingsCases: [SettingsCase] = [
    sc("settings_general_dark_ru", 1500, .dark, .ru, "General tab") { _ in },
    sc("settings_general_light_en", 1500, .light, .en, "General tab") { _ in },
    sc("settings_general_dark_zh", 1500, .dark, .zh, "General tab") { _ in },
    sc("settings_general_calendar_light_ru", 1500, .light, .ru, "Calendar denied + login approval") { e in
        e.settings.calendarTitlesEnabled = true
        FixtureCalendar.access = .denied
        FixtureLogin.enabled = true
        FixtureLogin.approval = true
    },
    sc("settings_general_calendar_granted_dark_en", 1500, .dark, .en, "Calendar granted") { e in
        e.settings.calendarTitlesEnabled = true
        FixtureCalendar.access = .granted
    },
    sc("settings_recording_overlay_dark_ru", 1300, .dark, .ru, "Recording tab, overlay on (local)") { e in
        SettingsFixture.tab = "recording"
        e.summary.states = ModelFixture.summary
        e.settings.liveOverlay = true
        e.settings.liveOverlayModel = "local"
        e.settings.liveOverlayLocalModel = "qwen3:1.7b"
    },
    sc("settings_recording_unusable_light_en", 1300, .light, .en, "Recording tab, overlay unavailable") { e in
        SettingsFixture.tab = "recording"
        e.settings.autoSummary = false
    },
    sc("settings_recording_cloud_dark_zh", 1300, .dark, .zh, "Recording tab, overlay cloud route") { e in
        SettingsFixture.tab = "recording"
        FixtureSecrets.key = "sk-fixture"
        DeepSeekClient.fixtureModels = ["deepseek-chat"]
        e.settings.liveOverlay = true
        e.settings.liveOverlayModel = "cloud"
    },
    sc("settings_transcription_dark_ru", 1500, .dark, .ru, "Transcription tab, mixed states") { e in
        SettingsFixture.tab = "transcription"
        e.transcription.states = ModelFixture.transcription
    },
    sc("settings_transcription_tinyasr_light_en", 1500, .light, .en, "Transcription tab, TinyASR selected") { e in
        SettingsFixture.tab = "transcription"
        var st = ModelFixture.transcription
        st[TranscriptionCatalog.tinyASRId] = .ready
        e.transcription.states = st
        e.settings.whisperModelId = TranscriptionCatalog.tinyASRId
    },
    sc("settings_summary_dark_ru", 2700, .dark, .ru, "Summary tab, mixed states, no key") { e in
        SettingsFixture.tab = "summary"
        e.summary.states = ModelFixture.summary
    },
    sc("settings_summary_key_light_en", 2700, .light, .en, "Summary tab, DeepSeek key + models") { e in
        SettingsFixture.tab = "summary"
        e.summary.states = ModelFixture.summary
        FixtureSecrets.key = "sk-fixture"
        DeepSeekClient.fixtureModels = ["deepseek-chat", "deepseek-reasoner"]
        e.settings.deepseekModel = "deepseek-chat"
    },
    sc("settings_summary_error_dark_zh", 2700, .dark, .zh, "Summary tab, invalid key error") { e in
        SettingsFixture.tab = "summary"
        SettingsFixture.deepseekDraft = "sk-bad"
        SettingsFixture.deepseekError = LocalizedStrings.current("settings.deepseek.invalid")
    },
    sc("settings_updates_dark_ru", 420, .dark, .ru, "Updates tab, idle") { _ in SettingsFixture.tab = "updates" },
    sc("settings_updates_available_light_en", 420, .light, .en, "Updates tab, available") { e in
        SettingsFixture.tab = "updates"
        e.updater.phase = .available(release)
    },
    sc("settings_updates_downloading_dark_zh", 420, .dark, .zh, "Updates tab, downloading") { e in
        SettingsFixture.tab = "updates"
        e.updater.phase = .downloading(0.37)
        e.updater.autoUpdate = false
    },
    sc("settings_updates_ready_light_ru", 420, .light, .ru, "Updates tab, ready to install") { e in
        SettingsFixture.tab = "updates"
        e.updater.phase = .readyToInstall(release)
    },
    sc("settings_delete_dialog_dark_ru", 800, .dark, .ru, "Delete-model confirm dialog") { e in
        SettingsFixture.tab = "transcription"
        e.transcription.states = ModelFixture.transcription
        let m = TranscriptionCatalog.all.first { $0.id == "gigaam-v3-rnnt" }!
        SettingsFixture.pendingDelete = PendingFixture(name: m.displayName, size: "\(m.sizeMB) МБ", isWhisper: true,
                                                       id: m.id, repoId: "")
    },
    ob("onboarding_language_dark_ru", .dark, .ru, "language", mixed: false),
    ob("onboarding_language_light_en", .light, .en, "language", mixed: false),
    ob("onboarding_language_dark_zh", .dark, .zh, "language", mixed: false),
    ob("onboarding_welcome_dark_ru", .dark, .ru, "welcome", mixed: false),
    ob("onboarding_welcome_light_en", .light, .en, "welcome", mixed: false),
    ob("onboarding_summary_dark_ru", .dark, .ru, "summary", mixed: false),
    ob("onboarding_summary_mixed_light_en", .light, .en, "summary", mixed: true),
    ob("onboarding_whisper_dark_zh", .dark, .zh, "whisper", mixed: true),
    wn("whatsnew_short_dark_ru", .dark, .ru, notesShort),
    wn("whatsnew_long_light_en", .light, .en, notesLong),
    wn("whatsnew_zh_dark", .dark, .zh, notesZh),
]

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

// Ember 2.0: the Settings screen is a deliberate redesign (no 1.7.1 reference) and Chinese is gone,
// and the onboarding model steps changed deliberately (new catalog, short descriptions), so only the
// onboarding language/welcome and What's New cases remain.
@MainActor let settingsCases: [SettingsCase] = [
    ob("onboarding_language_dark_ru", .dark, .ru, "language", mixed: false),
    ob("onboarding_language_light_en", .light, .en, "language", mixed: false),
    ob("onboarding_welcome_dark_ru", .dark, .ru, "welcome", mixed: false),
    ob("onboarding_welcome_light_en", .light, .en, "welcome", mixed: false),
    wn("whatsnew_short_dark_ru", .dark, .ru, notesShort),
    wn("whatsnew_long_light_en", .light, .en, notesLong),
]

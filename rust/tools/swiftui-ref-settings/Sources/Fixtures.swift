// Fixture globals read by the patched @State initialisers / platform redirects (see build.sh).
// Mirrored 1:1 by rust/crates/ember-visual-diff/src/catalog/screens/settings.rs.
import Core
import Foundation
import SummaryService

struct PendingFixture {
    let name: String
    let size: String
    let isWhisper: Bool
    let id: String
    let repoId: String
}

@MainActor enum SettingsFixture {
    static var tab = "general"
    static var pendingDelete: PendingFixture?
    static var deepseekDraft = ""
    static var deepseekError: String?
    static var onboardingStep = "language"

    static func reset() {
        tab = "general"
        pendingDelete = nil
        deepseekDraft = ""
        deepseekError = nil
        onboardingStep = "language"
        FixtureCalendar.access = .notDetermined
        FixtureLogin.enabled = false
        FixtureLogin.approval = false
        FixtureSecrets.key = nil
        DeepSeekClient.fixtureModels = nil
    }
}

extension OnboardingView.Step {
    init(fixture: String) {
        switch fixture {
        case "welcome": self = .welcome
        case "summary": self = .summary
        case "whisper": self = .whisper
        default: self = .language
        }
    }
}

enum FixtureCalendar {
    typealias Access = CalendarTitles.Access
    nonisolated(unsafe) static var access: CalendarTitles.Access = .notDetermined
    static func accessStatus() -> CalendarTitles.Access { access }
    static func requestAccess() async -> Bool { access == .granted }
}

enum FixtureLogin {
    nonisolated(unsafe) static var enabled = false
    nonisolated(unsafe) static var approval = false
    static var isEnabled: Bool { enabled }
    static var needsApproval: Bool { approval }
    static func setEnabled(_ on: Bool) -> Bool { enabled = on; return on }
    static func openSystemSettings() {}
}

enum FixtureSecrets {
    nonisolated(unsafe) static var key: String?
    static func deepseekKey() -> String? { key }
    static func setDeepseekKey(_ k: String) { key = k }
    static func deleteDeepseekKey() { key = nil }
}

/// Model download states shared with the Rust fixtures.
enum ModelFixture {
    /// "mixed": a realistic library (selected ready, other ready, downloading, failed, absent).
    static let transcription: [String: ModelDownloadState] = [
        "openai_whisper-large-v3_turbo": .ready,
        "gigaam-v3-rnnt": .ready,
        "openai_whisper-medium": .downloading(0.42),
        "openai_whisper-small": .failed("Network connection lost"),
    ]
    static let summary: [String: ModelDownloadState] = [
        "qwen3:4b-2507": .ready,
        "qwen3:1.7b-dwq": .ready,
        "qwen3:8b-dwq": .downloading(0.63),
        "qwen3:4b": .failed("Not enough memory"),
    ]
}

import Core
import DesignSystem
import SummaryService
import SwiftUI

/// Fixture shared with the Rust catalog (rust/crates/ember-visual-diff/src/catalog/screens/meeting.rs).
enum Fixture {
    static let created = Date(timeIntervalSince1970: 1_784_109_600) // 2026-07-15 10:00 UTC
    static let meetingId = "M-FIXTURE"
    static func meeting(_ lang: AppLanguage) -> Meeting {
        Meeting(id: meetingId, title: lang == .ru ? "Планёрка · Sprint review" : "Sprint review",
                createdAt: created, updatedAt: created, durationSeconds: 2537, participantCount: 3)
    }
    static func segments(_ lang: AppLanguage) -> [TranscriptSegment] {
        let ru = ["Всем привет, начинаем планёрку. Сегодня обсуждаем релиз 1.7.1 и сроки.",
                  "Сборка готова, осталось проверить обновление и экспорт в Obsidian.",
                  "Хорошо. Кто возьмёт регрессию на macOS 26?",
                  "Я возьму, к пятнице будет отчёт."]
        let en = ["Hi everyone, let's start. Today we discuss the 1.7.1 release and the timeline.",
                  "The build is ready, we still need to check the updater and the Obsidian export.",
                  "Good. Who takes the regression pass on macOS 26?",
                  "I will, the report will be ready by Friday."]
        let texts = lang == .ru ? ru : en
        let starts: [Double] = [0, 14.4, 75, 3725]
        let sources: [TranscriptSource] = [.mic, .system, .unknown, .mic]
        return texts.indices.map {
            TranscriptSegment(id: "S\($0)", meetingId: meetingId, text: texts[$0], startSeconds: starts[$0],
                              endSeconds: starts[$0] + 10, source: sources[$0])
        }
    }
    static let markdown = "# Планёрка\n\n> [!tip] Итог\n> Релиз 1.7.1 в пятницу.\n\n## Задачи\n- [ ] Регрессия macOS 26"
}

struct MeetingCase {
    let name: String
    let width: CGFloat
    let height: CGFloat
    let scheme: ColorScheme
    let language: AppLanguage
    let description: String
    let view: () -> AnyView
}

@MainActor let sharedEditor = SummaryEditorModel()

@MainActor func details(_ lang: AppLanguage, segments: Bool = true, summary: Bool = false, processing: Bool = false,
                        progress: ProcessingProgress? = nil) -> AnyView {
    let s = summary ? MeetingSummary(markdown: Fixture.markdown) : nil
    if summary { sharedEditor.open(meetingId: Fixture.meetingId, markdown: Fixture.markdown, fileURL: nil) }
    return AnyView(MeetingDetailsView(meeting: Fixture.meeting(lang), segments: segments ? Fixture.segments(lang) : [],
                                      summary: s, isProcessing: processing, progress: progress,
                                      summaryService: SummaryService(), editor: sharedEditor,
                                      onRegenerate: {}))
}

@MainActor let meetingCases: [MeetingCase] = [
    MeetingCase(name: "meeting_empty_ru_dark", width: 1000, height: 640, scheme: .dark, language: .ru,
                description: "Meeting detail: transcript with speaker tags, no summary (empty state + template chip)") {
        details(.ru)
    },
    MeetingCase(name: "meeting_empty_en_light", width: 1000, height: 640, scheme: .light, language: .en,
                description: "Meeting detail, light, English") { details(.en) },
    MeetingCase(name: "meeting_no_transcript_ru_dark", width: 900, height: 560, scheme: .dark, language: .ru,
                description: "No segments yet → meeting.processing placeholder") { details(.ru, segments: false) },
    MeetingCase(name: "meeting_processing_step_ru_dark", width: 1000, height: 640, scheme: .dark, language: .ru,
                description: "Processing: step 1/2 transcribe + dots") {
        details(.ru, segments: false, processing: true, progress: ProcessingProgress(stage: .transcribe, step: 1, total: 2))
    },
    MeetingCase(name: "meeting_processing_queued_en_light", width: 1000, height: 640, scheme: .light, language: .en,
                description: "Processing: queued 2/3") {
        details(.en, segments: false, processing: true, progress: ProcessingProgress(stage: .queued, step: 2, total: 3))
    },
    MeetingCase(name: "meeting_generating_ru_dark", width: 1000, height: 640, scheme: .dark, language: .ru,
                description: "Regenerate: processing without step (single-step) → meeting.generating") {
        details(.ru, processing: true)
    },
    MeetingCase(name: "meeting_summary_skeleton_ru_dark", width: 1000, height: 640, scheme: .dark, language: .ru,
                description: "Summary ready, editor not yet visible → skeleton + footer") { details(.ru, summary: true) },
    MeetingCase(name: "meeting_summary_skeleton_en_light", width: 1000, height: 640, scheme: .light, language: .en,
                description: "Summary ready, light") { details(.en, summary: true) },
    MeetingCase(name: "meeting_narrow_ru_dark", width: 700, height: 520, scheme: .dark, language: .ru,
                description: "Narrow window: split clamps to minPane 320") { details(.ru) },
    MeetingCase(name: "summary_skeleton_dark", width: 420, height: 360, scheme: .dark, language: .ru,
                description: "SummarySkeleton alone") { AnyView(SummarySkeleton().padding(16)) },
]

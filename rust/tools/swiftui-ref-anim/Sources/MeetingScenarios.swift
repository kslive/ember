// Meeting summary pane animations (owner: Meeting): the ORIGINAL MeetingDetailsView / SummarySkeleton
// while a summary is generated and once it is ready. Mirrored 1:1 by
// rust/crates/ember-visual-diff/src/anim/meeting.rs (names, sizes, ROIs, step times, fixtures).
import Core
import SummaryService
import SwiftUI

final class MeetingPaneModel: ObservableObject {
    @Published var processing: Bool
    @Published var progress: ProcessingProgress?
    @Published var hasSummary: Bool
    init(processing: Bool, progress: ProcessingProgress?, hasSummary: Bool) {
        self.processing = processing
        self.progress = progress
        self.hasSummary = hasSummary
    }
}

enum MeetingAnimFixture {
    static let created = Date(timeIntervalSince1970: 1_784_109_600)
    static let meeting = Meeting(id: "M-ANIM", title: "Планёрка · Sprint review", createdAt: created, updatedAt: created,
                                 durationSeconds: 30)
    static let segments: [TranscriptSegment] = ["Наблюдаем за поведением участников на встрече.",
                                                "Отмечаем, кто говорит чаще всего.", "Итоги соберём в саммари."]
        .enumerated().map { i, t in
            TranscriptSegment(id: "S\(i)", meetingId: "M-ANIM", text: t, startSeconds: Double(i) * 9,
                              endSeconds: Double(i) * 9 + 8, source: .mic)
        }
    static let markdown = "# План\n\n> [!tip] Итог\n> Наблюдение за поведением участников.\n\n## Задачи\n- [ ] Свести заметки"
}

struct MeetingPaneHost: View {
    @ObservedObject var model: MeetingPaneModel
    let editor: SummaryEditorModel
    let service: SummaryService
    var body: some View {
        MeetingDetailsView(meeting: MeetingAnimFixture.meeting, segments: MeetingAnimFixture.segments,
                           summary: model.hasSummary ? MeetingSummary(markdown: MeetingAnimFixture.markdown) : nil,
                           isProcessing: model.processing, progress: model.progress,
                           summaryService: service, editor: editor, onRegenerate: {})
    }
}

@MainActor func meetingScenarios() -> [Scenario] {
    let processingROI = CGRect(x: 568, y: 250, width: 400, height: 220)
    let labelROI = CGRect(x: 560, y: 96, width: 160, height: 40)
    func pane(_ m: MeetingPaneModel) -> AnyView {
        wrap(MeetingPaneHost(model: m, editor: SummaryEditorModel(), service: SummaryService()))
    }
    var all: [Scenario] = []
    all.append(sc("meeting_generating_spinner", 1000, 640, roi: processingROI, duration: 1.6, []) {
        pane(MeetingPaneModel(processing: true, progress: ProcessingProgress(stage: .summarize, step: 2, total: 2), hasSummary: false))
    })
    all.append(sc("meeting_regenerate_spinner", 1000, 640, roi: processingROI, duration: 1.6, []) {
        pane(MeetingPaneModel(processing: true, progress: ProcessingProgress(stage: .summarize, step: 1, total: 1), hasSummary: true))
    })
    let step = MeetingPaneModel(processing: true, progress: ProcessingProgress(stage: .transcribe, step: 1, total: 2), hasSummary: false)
    all.append(sc("meeting_processing_step", 1000, 640, roi: processingROI, duration: 0.9, [
        Step(at: 0, kind: .run("progress → summarize 2/2") { step.progress = ProcessingProgress(stage: .summarize, step: 2, total: 2) }),
    ]) {
        step.progress = ProcessingProgress(stage: .transcribe, step: 1, total: 2)
        return pane(step)
    })
    let done = MeetingPaneModel(processing: true, progress: ProcessingProgress(stage: .summarize, step: 2, total: 2), hasSummary: false)
    all.append(sc("meeting_generation_done", 1000, 640, roi: CGRect(x: 536, y: 80, width: 464, height: 560), duration: 0.6, [
        Step(at: 0, kind: .run("summary saved, processing ends") {
            done.hasSummary = true
            done.processing = false
        }),
    ]) {
        done.processing = true
        done.hasSummary = false
        return pane(done)
    })
    all.append(sc("meeting_ready_pulse", 1000, 640, roi: labelROI, duration: 3.2, []) {
        pane(MeetingPaneModel(processing: false, progress: nil, hasSummary: true))
    })
    all.append(sc("meeting_skeleton_shimmer", 420, 360, duration: 2.6, []) {
        wrap(SummarySkeleton().padding(16).frame(width: 420, height: 360, alignment: .topLeading))
    })
    return all
}

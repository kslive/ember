// Shell screen reference cases (T17). Names are the contract with
// rust/crates/ember-visual-diff/src/catalog/screens/shell.rs; fixtures are mirrored there.
import AudioService
import Core
import DesignSystem
import SwiftUI

/// `enum AppRoute` (App/Sources/AppModel.swift:13) — Sidebar.swift binds to it.
enum AppRoute: Hashable { case home, meetings, settings }

enum Fixture {
    static var today: Date { Calendar.current.startOfDay(for: Date()) }
    static func at(_ dayOffset: Int, _ h: Int, _ m: Int) -> Date {
        let d = Calendar.current.date(byAdding: .day, value: dayOffset, to: today)!
        return Calendar.current.date(bySettingHour: h, minute: m, second: 0, of: d)!
    }
    static var lastYear: Date {
        let y = Calendar.current.component(.year, from: Date()) - 1
        return Calendar.current.date(from: DateComponents(year: y, month: 12, day: 1, hour: 14, minute: 0))!
    }
    static var meetings: [Meeting] {
        [
            Meeting(id: "m1", title: "Планёрка · Sprint review", createdAt: at(0, 10, 30), durationSeconds: 2730),
            Meeting(id: "m2", title: "Design sync", createdAt: at(0, 9, 5), durationSeconds: 42),
            Meeting(id: "m3", title: "Интервью с кандидатом на позицию iOS-разработчика", createdAt: at(-1, 16, 20),
                    durationSeconds: 5400),
            Meeting(id: "m4", title: "Customer call — Acme", createdAt: at(-3, 11, 0)),
            Meeting(id: "m5", title: "Retro Q3", createdAt: lastYear, durationSeconds: 1800),
        ]
    }
    static func segments(_ lang: AppLanguage) -> [TranscriptSegment] {
        let ru = ["Всем привет, начинаем планёрку. Сегодня у нас три пункта на повестке.",
                  "Да, у меня обновления по релизу и по нагрузочным тестам.",
                  "Отлично, давай начнём с релиза."]
        let en = ["Hi everyone, let's start the stand-up. We have three items on the agenda today.",
                  "Yes, I have updates on the release and on the load tests.",
                  "Great, let's start with the release."]
        let t = lang == .ru ? ru : en
        return [
            TranscriptSegment(id: "s1", meetingId: "live", text: t[0], startSeconds: 4, endSeconds: 10, source: .mic),
            TranscriptSegment(id: "s2", meetingId: "live", text: t[1], startSeconds: 12, endSeconds: 18, source: .system),
            TranscriptSegment(id: "s3", meetingId: "live", text: t[2], startSeconds: 27, endSeconds: 30, source: .mic),
        ]
    }
    static let levels: [CGFloat] = [0.05, 0.1, 0.2, 0.35, 0.5, 0.42, 0.3, 0.6, 0.75, 0.9, 0.7, 0.55, 0.4, 0.25, 0.15]
}

struct ShellCase {
    let name: String
    let width: CGFloat
    let height: CGFloat
    let scheme: ColorScheme
    let language: AppLanguage
    let description: String
    /// Text typed into the sidebar search field after the first layout.
    var search: String? = nil
    let view: () -> AnyView
}

private func sidebarView(route: AppRoute, selected: String?, meetings: [Meeting], recording: Bool) -> some View {
    Sidebar(route: .constant(route), selectedMeetingId: .constant(selected), meetings: meetings, width: 266,
            isRecording: recording, recordingElapsed: 754)
}

private func home(_ isEmpty: Bool, banner: String? = nil) -> some View {
    HomeIdleView(isEmpty: isEmpty, updateBanner: banner, onUpdate: {}, onStart: {})
}

private func recording(_ lang: AppLanguage, status: RecordingStatus, segments: Bool) -> some View {
    RecordingView(engine: RecordingEngine(status: status, elapsed: 754, levels: Fixture.levels),
                  segments: segments ? Fixture.segments(lang) : [], onStop: {})
}

/// AppShell.swift:23-37 layout (Sidebar | 1pt divider | content) + toast slot (:54-60). AppShell itself
/// needs AppModel/Settings/Meetings modules, so this mirrors its body with the original child views.
private func shell<C: View>(route: AppRoute, selected: String?, recording: Bool, toast: ToastInfo?,
                            @ViewBuilder content: () -> C) -> some View {
    HStack(spacing: 0) {
        sidebarView(route: route, selected: selected, meetings: Fixture.meetings, recording: recording)
        Rectangle().fill(EmberColor.border).frame(width: 1)
        content().frame(maxWidth: .infinity, maxHeight: .infinity)
    }
    .background(EmberColor.bg)
    .overlay(alignment: .bottom) {
        if let toast { EmberToast(info: toast).padding(.bottom, 28) }
    }
}

func pairs(_ base: String, _ w: CGFloat, _ h: CGFloat, _ d: String, search: String? = nil,
           _ v: @escaping (AppLanguage) -> AnyView) -> [ShellCase] {
    [
        ShellCase(name: "\(base)_en_dark", width: w, height: h, scheme: .dark, language: .en, description: d,
                  search: search, view: { v(.en) }),
        ShellCase(name: "\(base)_ru_light", width: w, height: h, scheme: .light, language: .ru, description: d,
                  search: search, view: { v(.ru) }),
        ShellCase(name: "\(base)_ru_dark", width: w, height: h, scheme: .dark, language: .ru, description: d,
                  search: search, view: { v(.ru) }),
        ShellCase(name: "\(base)_en_light", width: w, height: h, scheme: .light, language: .en, description: d,
                  search: search, view: { v(.en) }),
    ]
}

let shellCases: [ShellCase] =
    pairs("shell_home_idle", 760, 640, "HomeIdleView ready (has meetings)") { _ in AnyView(home(false)) }
    + pairs("shell_home_empty", 760, 640, "HomeIdleView first run (no meetings)") { _ in AnyView(home(true)) }
    + pairs("shell_home_update", 760, 640, "HomeIdleView with the update pill (available 1.8.0)") { l in
        AnyView(home(false, banner: LocalizedStrings.table[l]?["update.available"].map { $0.replacingOccurrences(of: "{v}", with: "1.8.0") }))
    }
    + pairs("shell_recording", 760, 640, "RecordingView recording, 3 segments, live row fully revealed") { l in
        AnyView(recording(l, status: .recording, segments: true))
    }
    + pairs("shell_recording_paused", 760, 640, "RecordingView paused (play icon, flat amber equalizer)") { l in
        AnyView(recording(l, status: .paused, segments: true))
    }
    + pairs("shell_recording_empty", 760, 640, "RecordingView starting, no segments (blinking caret)") { l in
        AnyView(recording(l, status: .starting, segments: false))
    }
    + pairs("shell_sidebar_groups", 266, 640, "Sidebar on Home: grouped meetings (today/yesterday/day/last year)") { _ in
        AnyView(sidebarView(route: .home, selected: nil, meetings: Fixture.meetings, recording: false))
    }
    + pairs("shell_sidebar_selected", 266, 640, "Sidebar on Meetings with m3 selected + recording badge") { _ in
        AnyView(sidebarView(route: .meetings, selected: "m3", meetings: Fixture.meetings, recording: true))
    }
    + pairs("shell_sidebar_settings", 266, 640, "Sidebar on Settings route") { _ in
        AnyView(sidebarView(route: .settings, selected: nil, meetings: Fixture.meetings, recording: false))
    }
    + pairs("shell_sidebar_empty", 266, 640, "Sidebar without meetings (empty-state box)") { _ in
        AnyView(sidebarView(route: .home, selected: nil, meetings: [], recording: false))
    }
    + pairs("shell_sidebar_noresults", 266, 640, "Sidebar search 'zzz' with no matches", search: "zzz") { _ in
        AnyView(sidebarView(route: .home, selected: nil, meetings: Fixture.meetings, recording: false))
    }
    + pairs("shell_sidebar_search_time", 266, 640, "Sidebar search '10:30' (time match)", search: "10:30") { _ in
        AnyView(sidebarView(route: .home, selected: nil, meetings: Fixture.meetings, recording: false))
    }
    + pairs("shell_full_home", 1027, 640, "Shell layout: sidebar + divider + HomeIdleView") { _ in
        AnyView(shell(route: .home, selected: nil, recording: false, toast: nil) { home(false) })
    }
    + pairs("shell_full_recording_toast", 1027, 640, "Shell layout on Home while recording + info toast") { l in
        AnyView(shell(route: .home, selected: nil, recording: true,
                      toast: ToastInfo(LocalizedStrings.table[l]?["toast.recStarted"] ?? "", tone: .info)) {
            recording(l, status: .recording, segments: true)
        })
    }

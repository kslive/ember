// Animation scenarios (T27). Names, sizes, ROIs, capture scale and step times are the contract with
// rust/crates/ember-visual-diff/src/anim/scenarios.rs. Views are the ORIGINAL sources (DesignSystem,
// SettingsView, OnboardingView, Sidebar, HomeIdleView, RecordingView, LiveOverlay); `MiniShell` mirrors the
// overlay/animation chain of AppShell.swift:22-62 (AppShell itself needs AppModel) around original children.
import AudioService
import Core
import DesignSystem
import SummaryService
import SwiftUI
import TranscriptionService
import UpdaterService

// MARK: - Drivers

final class Flag: ObservableObject { @Published var on: Bool; init(_ v: Bool) { on = v } }

final class CardModel: ObservableObject { @Published var state: ModelCardState; init(_ s: ModelCardState) { state = s } }

final class DotsModel: ObservableObject { @Published var active = 0 }

final class SegmentsModel: ObservableObject {
    @Published var segments: [TranscriptSegment]
    init(_ s: [TranscriptSegment]) { segments = s }
}

final class ShellModel: ObservableObject {
    @Published var toast: ToastInfo?
    @Published var deleting: Meeting?
    @Published var whatsNew: Bool = false
}

struct ToggleHost: View {
    @ObservedObject var m: Flag
    var body: some View { EmberToggle(isOn: $m.on).padding(8) }
}

struct CardHost: View {
    @ObservedObject var m: CardModel
    var body: some View {
        EmberModelCard(name: "Whisper Large v3 Turbo", desc: "Лучшее качество", meta: "1.6 ГБ · 99 языков",
                       state: m.state, totalMB: 1600, onAction: {})
            .frame(width: 560).padding(20)
    }
}

struct DotsHost: View {
    @ObservedObject var m: DotsModel
    var body: some View { OnboardingDots(active: m.active).padding(20) }
}

struct SidebarHost: View {
    @State var route: AppRoute = .home
    @State var selected: String?
    var body: some View {
        Sidebar(route: $route, selectedMeetingId: $selected, meetings: Fixture.meetings, width: 266,
                isRecording: false, recordingElapsed: 0)
    }
}

struct RecordingHost: View {
    @ObservedObject var model: SegmentsModel
    let engine: RecordingEngine
    var body: some View { RecordingView(engine: engine, segments: model.segments, onStop: {}) }
}

/// AppShell.swift:22-62 with the original children; only `model.*` is replaced by `ShellModel`.
struct MiniShell: View {
    @ObservedObject var model: ShellModel
    @EnvironmentObject var locale: LocaleManager
    var body: some View {
        HStack(spacing: 0) {
            Sidebar(route: .constant(.home), selectedMeetingId: .constant(nil), meetings: Fixture.meetings, width: 266,
                    isRecording: false, recordingElapsed: 0)
            Rectangle().fill(EmberColor.border).frame(width: 1)
            HomeIdleView(isEmpty: false, updateBanner: nil, onUpdate: {}, onStart: {})
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .contentTransition(.opacity)
        .animation(.easeInOut(duration: 0.3), value: locale.language)
        .background(EmberColor.bg)
        .overlay {
            dialogs
                .animation(.easeInOut(duration: 0.18), value: model.deleting)
        }
        .overlay {
            if model.whatsNew {
                WhatsNewOverlay(version: "1.7.1", markdown: notesShort, onClose: {})
                    .transition(.opacity.combined(with: .scale(scale: 0.97)))
            }
        }
        .overlay(alignment: .bottom) {
            if let toast = model.toast {
                EmberToast(info: toast)
                    .padding(.bottom, 28)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .animation(.spring(response: 0.4, dampingFraction: 0.85), value: model.toast)
    }

    @ViewBuilder private var dialogs: some View {
        if model.deleting != nil {
            EmberDialog(tone: .danger, title: locale.t("dialog.delete.title"), message: locale.t("dialog.delete.msg"),
                        confirmLabel: locale.t("common.delete"), cancelLabel: locale.t("common.cancel"),
                        onConfirm: {}, onCancel: {})
                .transition(.opacity.combined(with: .scale(scale: 0.97)))
        }
    }
}

// MARK: - Environment

@MainActor var keepAlive: [AnyObject] = []

@MainActor func settingsEnv(_ lang: AppLanguage) -> (Env, LocaleManager) {
    SettingsFixture.reset()
    UserDefaults.standard.set(lang.rawValue, forKey: "ember.language")
    let env = Env()
    baseline(env)
    env.theme.setTheme(.dark)
    env.theme.setAccent(AccentPreset.preset(id: "ember"))
    let locale = LocaleManager(language: lang)
    keepAlive = [env, locale]
    return (env, locale)
}

@MainActor func wrap(_ v: some View, _ lang: AppLanguage = .ru) -> AnyView {
    let (env, locale) = settingsEnv(lang)
    return AnyView(v
        .environmentObject(locale)
        .environmentObject(env.theme)
        .environmentObject(env.settings)
        .environmentObject(env.updater)
        .environmentObject(env.templates))
}

func seg(_ id: String, _ text: String, _ start: Double, _ src: TranscriptSource) -> TranscriptSegment {
    TranscriptSegment(id: id, meetingId: "live", text: text, startSeconds: start, endSeconds: start + 5, source: src)
}

func sc(_ name: String, _ w: CGFloat, _ h: CGFloat, roi: CGRect? = nil, duration: Double, _ steps: [Step],
        prepare: [StepKind] = [], view: @escaping @MainActor () -> AnyView) -> Scenario {
    Scenario(name: name, width: w, height: h, roi: roi ?? CGRect(x: 0, y: 0, width: w, height: h), scheme: .dark,
             duration: duration, steps: steps, view: view, prepare: prepare)
}

// MARK: - Scenarios

@MainActor func allScenarios() -> [Scenario] {
    let liveA = "Всем привет, начинаем планёрку. Сегодня у нас три пункта на повестке."
    let liveB = "Да, у меня обновления по релизу и по нагрузочным тестам."
    let liveC0 = "Отлично, давай"
    let liveC1 = "Отлично, давай начнём с релиза, а потом обсудим нагрузочные тесты."
    let liveD = "Хорошо, тогда я расскажу про метрики."
    let recSegs = [seg("s1", liveA, 4, .mic), seg("s2", liveB, 12, .system), seg("s3", liveC0, 27, .mic)]
    let levels0: [CGFloat] = [0.05, 0.1, 0.2, 0.35, 0.5, 0.42, 0.3, 0.6, 0.75, 0.9, 0.7, 0.55, 0.4, 0.25, 0.15]
    let levels1: [CGFloat] = levels0.reversed()

    func settingsView() -> AnyView {
        let (env, locale) = settingsEnv(.ru)
        return AnyView(SettingsView(transcription: env.transcription, summary: env.summary)
            .environmentObject(locale).environmentObject(env.theme).environmentObject(env.settings)
            .environmentObject(env.updater).environmentObject(env.templates))
    }
    func recording(_ m: SegmentsModel, _ e: RecordingEngine) -> AnyView { wrap(RecordingHost(model: m, engine: e)) }

    var all: [Scenario] = primitiveScenarios()

    // Design-system controls.
    let toggle = Flag(false)
    all.append(sc("ds_toggle_on", 60, 40, duration: 0.8, [Step(at: 0, kind: .click(CGPoint(x: 30, y: 20)))]) {
        toggle.on = false
        return wrap(ToggleHost(m: toggle))
    })
    let card = CardModel(.downloading(0.3))
    all.append(sc("ds_model_card_progress", 600, 120, duration: 0.6,
                  [Step(at: 0, kind: .run("downloading 0.3 → 0.6") { card.state = .downloading(0.6) })]) {
        card.state = .downloading(0.3)
        return wrap(CardHost(m: card))
    })
    let card2 = CardModel(.downloading(0.9))
    all.append(sc("ds_model_card_ready", 600, 120, duration: 0.6,
                  [Step(at: 0, kind: .run("downloading 0.9 → ready") { card2.state = .ready })]) {
        card2.state = .downloading(0.9)
        return wrap(CardHost(m: card2))
    })
    let dots = DotsModel()
    all.append(sc("ds_onboarding_dots", 120, 46, duration: 0.8,
                  [Step(at: 0, kind: .run("active 0 → 1") { dots.active = 1 })]) {
        dots.active = 0
        return wrap(DotsHost(m: dots))
    })

    // Settings.
    all.append(sc("settings_tab_bar", 900, 640, roi: CGRect(x: 30, y: 88, width: 660, height: 50), duration: 0.8,
                  [Step(at: 0, kind: .click(CGPoint(x: 316, y: 113)))]) { settingsView() })
    all.append(sc("settings_tab_content", 900, 640, roi: CGRect(x: 0, y: 140, width: 900, height: 500), duration: 0.8,
                  [Step(at: 0, kind: .click(CGPoint(x: 316, y: 113)))]) { settingsView() })
    // Every tab in turn (user recording: card layers morphed between tabs), back to General.
    all.append(sc("settings_tabs_all", 900, 640, roi: CGRect(x: 0, y: 140, width: 900, height: 500), duration: 3.4,
                  [188.0, 316, 450, 572, 88].enumerated().map { i, x in
                      Step(at: Double(i) * 0.65, kind: .click(CGPoint(x: x, y: 113)))
                  }) { settingsView() })
    all.append(sc("settings_seg_language", 900, 640, roi: CGRect(x: 50, y: 555, width: 380, height: 56), duration: 0.8,
                  [Step(at: 0, kind: .click(CGPoint(x: 115, y: 582)))]) { settingsView() })
    all.append(sc("settings_accent", 900, 640, roi: CGRect(x: 52, y: 412, width: 270, height: 46), duration: 0.4,
                  [Step(at: 0, kind: .click(CGPoint(x: 163, y: 435)))]) { settingsView() })

    // Sidebar.
    all.append(sc("sidebar_hover", 266, 640, roi: CGRect(x: 0, y: 300, width: 266, height: 90), duration: 0.6,
                  [Step(at: 0, kind: .hover(CGPoint(x: 92, y: 344))), Step(at: 0.3, kind: .exit)]) {
        wrap(SidebarHost())
    })
    all.append(sc("sidebar_select", 266, 640, roi: CGRect(x: 0, y: 140, width: 266, height: 260), duration: 0.5,
                  [Step(at: 0, kind: .click(CGPoint(x: 92, y: 344)))]) { wrap(SidebarHost()) })

    // Home.
    all.append(sc("home_record_hover", 760, 640, roi: CGRect(x: 350, y: 375, width: 60, height: 60), duration: 0.6,
                  [Step(at: 0, kind: .hover(CGPoint(x: 380, y: 405))), Step(at: 0.3, kind: .exit)]) {
        wrap(HomeIdleView(isEmpty: false, updateBanner: nil, onUpdate: {}, onStart: {}))
    })
    all.append(sc("home_record_press", 760, 640, roi: CGRect(x: 350, y: 375, width: 60, height: 60), duration: 0.8,
                  [Step(at: 0, kind: .down(CGPoint(x: 380, y: 405))), Step(at: 0.35, kind: .up(CGPoint(x: 380, y: 405)))]) {
        wrap(HomeIdleView(isEmpty: false, updateBanner: nil, onUpdate: {}, onStart: {}))
    })
    all.append(sc("home_halo", 760, 640, roi: CGRect(x: 300, y: 325, width: 160, height: 160), duration: 4.0, []) {
        wrap(HomeIdleView(isEmpty: false, updateBanner: nil, onUpdate: {}, onStart: {}))
    })

    // Recording.
    let revealModel = SegmentsModel(recSegs)
    all.append(sc("rec_reveal", 760, 640, roi: CGRect(x: 30, y: 185, width: 730, height: 50), duration: 1.0,
                  [Step(at: 0, kind: .run("hypothesis grows") { revealModel.segments[2].text = liveC1 })]) {
        revealModel.segments = recSegs
        return recording(revealModel, RecordingEngine(status: .recording, elapsed: 754, levels: levels0))
    })
    let newSegModel = SegmentsModel(recSegs)
    all.append(sc("rec_new_segment", 760, 640, roi: CGRect(x: 0, y: 60, width: 760, height: 300), duration: 1.2,
                  [Step(at: 0, kind: .run("segment appended") {
                      newSegModel.segments[2].text = liveC1
                      newSegModel.segments.append(seg("s4", liveD, 34, .system))
                  })]) {
        newSegModel.segments = recSegs
        return recording(newSegModel, RecordingEngine(status: .recording, elapsed: 754, levels: levels0))
    })
    let timerEngine = RecordingEngine(status: .recording, elapsed: 754, levels: levels0)
    all.append(sc("rec_timer", 760, 640, roi: CGRect(x: 440, y: 568, width: 80, height: 40), duration: 0.5,
                  [Step(at: 0.1, kind: .run("elapsed 754 → 755") { timerEngine.elapsed = 755 })]) {
        timerEngine.elapsed = 754
        return recording(SegmentsModel(recSegs), timerEngine)
    })
    let badgeEngine = RecordingEngine(status: .recording, elapsed: 754, levels: levels0)
    all.append(sc("rec_timer_badge", 760, 640, roi: CGRect(x: 130, y: 15, width: 70, height: 30), duration: 0.5,
                  [Step(at: 0.1, kind: .run("elapsed 754 → 755") { badgeEngine.elapsed = 755 })]) {
        badgeEngine.elapsed = 754
        return recording(SegmentsModel(recSegs), badgeEngine)
    })
    let levelsEngine = RecordingEngine(status: .recording, elapsed: 754, levels: levels0)
    all.append(sc("rec_levels", 760, 640, roi: CGRect(x: 240, y: 550, width: 120, height: 70), duration: 0.4,
                  [Step(at: 0, kind: .run("levels reversed") { levelsEngine.levels = levels1 })]) {
        levelsEngine.levels = levels0
        return recording(SegmentsModel(recSegs), levelsEngine)
    })
    all.append(sc("rec_caret_empty", 760, 640, roi: CGRect(x: 30, y: 80, width: 200, height: 80), duration: 2.2, []) {
        recording(SegmentsModel([]), RecordingEngine(status: .starting, elapsed: 0, levels: levels0))
    })
    all.append(sc("rec_stop_press", 760, 640, roi: CGRect(x: 330, y: 540, width: 130, height: 100), duration: 0.8,
                  [Step(at: 0, kind: .down(CGPoint(x: 396, y: 588))), Step(at: 0.35, kind: .up(CGPoint(x: 10, y: 10)))]) {
        recording(SegmentsModel(recSegs), RecordingEngine(status: .recording, elapsed: 754, levels: levels0))
    })

    // Shell overlays.
    let toastIn = ShellModel()
    all.append(sc("shell_toast_in", 1027, 640, roi: CGRect(x: 380, y: 520, width: 540, height: 120), duration: 0.9,
                  [Step(at: 0, kind: .run("toast = info") { toastIn.toast = ToastInfo("Запись началась", tone: .info) })]) {
        toastIn.toast = nil
        return wrap(MiniShell(model: toastIn))
    })
    let toastOut = ShellModel()
    all.append(sc("shell_toast_out", 1027, 640, roi: CGRect(x: 380, y: 520, width: 540, height: 120), duration: 0.9,
                  [Step(at: 0, kind: .run("toast = nil") { toastOut.toast = nil })]) {
        toastOut.toast = ToastInfo("Запись началась", tone: .info)
        return wrap(MiniShell(model: toastOut))
    })
    let dialogIn = ShellModel()
    all.append(sc("shell_dialog_in", 1027, 640, duration: 0.4,
                  [Step(at: 0, kind: .run("deleting = m2") { dialogIn.deleting = Fixture.meetings[1] })]) {
        dialogIn.deleting = nil
        return wrap(MiniShell(model: dialogIn))
    })
    let dialogOut = ShellModel()
    all.append(sc("shell_dialog_out", 1027, 640, duration: 0.4,
                  [Step(at: 0, kind: .run("deleting = nil") { dialogOut.deleting = nil })]) {
        dialogOut.deleting = Fixture.meetings[1]
        return wrap(MiniShell(model: dialogOut))
    })
    let wn = ShellModel()
    all.append(sc("shell_whatsnew_in", 1027, 640, duration: 0.4,
                  [Step(at: 0, kind: .run("whatsNew = 1.7.1") { wn.whatsNew = true })]) {
        wn.whatsNew = false
        return wrap(MiniShell(model: wn))
    })

    // Live overlay.
    func overlay(collapsed: Bool, phase: LiveContextEngine.Phase) -> AnyView {
        let engine = LiveContextEngine()
        engine.phase = phase
        let ui = OverlayUIState()
        ui.collapsed = collapsed
        ui.bloomAnchor = .topLeading
        keepAlive.append(engine)
        keepAlive.append(ui)
        return wrap(LiveContextOverlayView(engine: engine, ui: ui, onClose: {}))
    }
    all.append(sc("overlay_bloom", 352, 140, duration: 0.8, [Step(at: 0, kind: .click(CGPoint(x: 40, y: 22)))]) {
        overlay(collapsed: true, phase: .waiting)
    })
    all.append(sc("overlay_collapse", 352, 140, duration: 0.4, [Step(at: 0, kind: .click(CGPoint(x: 286, y: 24)))]) {
        overlay(collapsed: false, phase: .waiting)
    })
    all.append(sc("overlay_pill_hover", 120, 60, duration: 0.7,
                  [Step(at: 0, kind: .hover(CGPoint(x: 40, y: 22))), Step(at: 0.35, kind: .exit)]) {
        overlay(collapsed: true, phase: .waiting)
    })
    // The waiting card runs two independent loops (shimmer 1.3 s, LIVE dot recPulse 1.4 s): one
    // region each, so each compares at its own phase.
    all.append(sc("overlay_shimmer", 352, 140, roi: CGRect(x: 10, y: 38, width: 300, height: 50), duration: 2.6, []) {
        overlay(collapsed: false, phase: .waiting)
    })
    all.append(sc("overlay_live_dot", 352, 140, roi: CGRect(x: 10, y: 13, width: 20, height: 20), duration: 3.0, []) {
        overlay(collapsed: false, phase: .waiting)
    })

    // Onboarding.
    func onboarding() -> AnyView {
        let (env, locale) = settingsEnv(.ru)
        return AnyView(OnboardingView(transcription: env.transcription, summary: env.summary, onComplete: {})
            .environmentObject(locale).environmentObject(env.theme).environmentObject(env.settings)
            .environmentObject(env.updater).environmentObject(env.templates))
    }
    all.append(sc("onboarding_step", 1000, 720, duration: 0.6, [Step(at: 0, kind: .click(CGPoint(x: 500, y: 573)))]) {
        onboarding()
    })
    all.append(sc("onboarding_language", 1000, 720, roi: CGRect(x: 270, y: 300, width: 460, height: 240), duration: 0.5,
                  [Step(at: 0, kind: .click(CGPoint(x: 500, y: 418)))]) { onboarding() })
    all += meetingScenarios()
    return all
}

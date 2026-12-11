// `swiftui-ref-shell timeline <outdir> <scenario|all>`: frame captures of the ORIGINAL RecordingView
// over scripted live-transcript scenarios, mirrored 1:1 by the Rust driver
// rust/crates/ember-visual-diff/examples/shell_timeline.rs (same texts, ids, schedule).
// Scenarios: silence, reveal, final, overflow. Frames: `swift_<scenario>_<ms>.png` (2×).
import AppKit
import AudioService
import Core
import SwiftUI

final class TimelineModel: ObservableObject {
    @Published var segments: [TranscriptSegment]
    init(_ s: [TranscriptSegment]) { segments = s }
}

struct TimelineRoot: View {
    @ObservedObject var model: TimelineModel
    let engine: RecordingEngine
    var body: some View { RecordingView(engine: engine, segments: model.segments, onStop: {}) }
}

/// Renders the presentation tree; PNGs are encoded after the run (encoding between frames would
/// let wall-clock animations run ahead of the scripted clock).
@MainActor func captureLayer(_ host: NSView, _ w: CGFloat, _ h: CGFloat) -> CGImage {
    host.layoutSubtreeIfNeeded()
    host.display()
    CATransaction.flush()
    let cs = CGColorSpace(name: CGColorSpace.sRGB)!
    let ctx = CGContext(data: nil, width: Int(w * 2), height: Int(h * 2), bitsPerComponent: 8, bytesPerRow: 0, space: cs,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.scaleBy(x: 2, y: 2)
    ctx.translateBy(x: 0, y: h)
    ctx.scaleBy(x: 1, y: -1)
    (host.layer!.presentation() ?? host.layer!).render(in: ctx)
    return ctx.makeImage()!
}

enum Script {
    static let short = "Расходы на"
    static let long = "Расходы на маркетинг выросли на двадцать процентов за квартал, и основную часть съели контекстная реклама и два больших офлайн-мероприятия в Москве"
    static let longFinal = "Расходы на маркетинг выросли на двадцать процентов за квартал, основную часть съели контекстная реклама и два больших офлайн-мероприятия в Москве."
    static let next = "А по срокам что у нас?"
    static func filler(_ i: Int) -> String {
        "Реплика номер \(i): обсуждаем план релиза, сроки и кто за что отвечает на этой неделе."
    }
    static func seg(_ id: String, _ t: String, _ s: Double, _ src: TranscriptSource) -> TranscriptSegment {
        TranscriptSegment(id: id, meetingId: "live", text: t, startSeconds: s, endSeconds: s + 4, source: src)
    }
    static var base: [TranscriptSegment] {
        [seg("s1", "Всем привет, начинаем планёрку.", 1, .mic), seg("s2", "Да, у меня обновления по релизу.", 5, .system)]
    }
}

struct Scenario {
    let segments: [TranscriptSegment]
    let preroll: Double
    let steps: [(Double, (TimelineModel, RecordingEngine) -> Void)]
    let every: Double
    let duration: Double
}

func scenario(_ name: String) -> Scenario {
    switch name {
    case "silence":
        return Scenario(segments: [], preroll: 0, steps: [
            (1, { _, e in e.elapsed = 1 }), (2, { _, e in e.elapsed = 2 }), (3, { _, e in e.elapsed = 3 }),
        ], every: 0.1, duration: 3)
    case "reveal":
        return Scenario(segments: Script.base, preroll: 1, steps: [
            (0, { m, _ in m.segments.append(Script.seg("s3", Script.short, 9, .mic)) }),
            (0.6, { m, _ in m.segments[2].text = Script.long }),
        ], every: 0.05, duration: 1.6)
    case "reveal_sparse":
        let r = scenario("reveal")
        return Scenario(segments: r.segments, preroll: r.preroll, steps: r.steps, every: 0.2, duration: r.duration)
    case "final":
        return Scenario(segments: Script.base + [Script.seg("s3", Script.long, 9, .mic)], preroll: 2, steps: [
            (0, { m, _ in
                m.segments[2].text = Script.longFinal
                m.segments.append(Script.seg("s4", Script.next, 17, .system))
            }),
        ], every: 0.05, duration: 1.0)
    case "overflow":
        let s = (0..<12).map { i in
            Script.seg("f\(i)", Script.filler(i), 2 + 4 * Double(i), i % 2 == 0 ? .mic : .system)
        }
        return Scenario(segments: s, preroll: 2, steps: [
            (0, { m, _ in m.segments.append(Script.seg("f12", Script.filler(12), 50, .mic)) }),
        ], every: 0.03, duration: 0.6)
    default:
        fatalError("unknown scenario \(name)")
    }
}

@MainActor func runTimeline(dir: URL, name: String) {
    let w: CGFloat = 760, h: CGFloat = 640
    let sc = scenario(name)
    let model = TimelineModel(sc.segments)
    let engine = RecordingEngine(status: .recording, elapsed: 0, levels: Array(repeating: 0.3, count: 15))
    let root = TimelineRoot(model: model, engine: engine)
        .frame(width: w, height: h, alignment: .topLeading)
        .background(Color(red: 0x0E / 255, green: 0x0E / 255, blue: 0x10 / 255))
        .environment(\.colorScheme, .dark)
        .environmentObject(LocaleManager(language: .ru))
    let host = NSHostingView(rootView: root)
    host.wantsLayer = true
    host.appearance = NSAppearance(named: .darkAqua)
    // Parked far off screen, ordered back only (never key, never activated), closed at the end.
    let win = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: w, height: h), styleMask: [.borderless],
                       backing: .buffered, defer: false)
    win.isReleasedWhenClosed = false
    win.appearance = host.appearance
    win.contentView = host
    win.orderBack(nil)
    defer { win.orderOut(nil); win.close() }
    if sc.preroll > 0 { RunLoop.main.run(until: Date().addingTimeInterval(sc.preroll)) }
    // Same wall clock as the Rust driver: apply due steps, run one interval (16 ms first), capture,
    // label with the real elapsed time.
    var frames: [(URL, CGImage)] = []
    let t0 = Date()
    var next = 0, first = true
    while true {
        let now = Date().timeIntervalSince(t0)
        if now > sc.duration + sc.every { break }
        while next < sc.steps.count, sc.steps[next].0 <= now + 1e-9 {
            sc.steps[next].1(model, engine)
            next += 1
        }
        RunLoop.main.run(until: Date().addingTimeInterval(first ? 0.016 : sc.every))
        first = false
        let clock = Date().timeIntervalSince(t0)
        frames.append((dir.appendingPathComponent(String(format: "swift_%@_%04d.png", name, Int((clock * 1000).rounded()))),
                       captureLayer(host, w, h)))
    }
    for (url, img) in frames {
        try! NSBitmapImageRep(cgImage: img).representation(using: .png, properties: [:])!.write(to: url)
    }
}

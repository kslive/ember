// `swiftui-ref-shell timeline <outdir> [ru|en]`: frame captures of the ORIGINAL RecordingView over the
// same scripted timeline as the Rust capture (hypothesis update + timer tick, then a tick mid-scroll).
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

@MainActor func captureLayer(_ host: NSView, _ w: CGFloat, _ h: CGFloat, to url: URL) {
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
    let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    try! rep.representation(using: .png, properties: [:])!.write(to: url)
}

@MainActor func runTimeline(dir: URL, lang: AppLanguage) {
    let w: CGFloat = 760, h: CGFloat = 640
    let ru = lang == .ru
    let a = ru ? "Всем привет, начинаем планёрку." : "Hi everyone, let's start."
    let b = ru ? "Да, у меня обновления по релизу." : "Yes, I have release updates."
    let c0 = ru ? "Расходы на" : "Marketing spend"
    let c1 = ru ? "Расходы на маркетинг выросли на двадцать процентов за квартал"
        : "Marketing spend grew by twenty percent over the quarter"
    func seg(_ id: String, _ t: String, _ s: Double, _ src: TranscriptSource) -> TranscriptSegment {
        TranscriptSegment(id: id, meetingId: "live", text: t, startSeconds: s, endSeconds: s + 5, source: src)
    }
    let model = TimelineModel([seg("s1", a, 1, .mic), seg("s2", b, 2, .system), seg("s3", c0, 3, .mic)])
    let engine = RecordingEngine(status: .recording, elapsed: 3, levels: Array(repeating: 0.3, count: 15))
    let root = TimelineRoot(model: model, engine: engine)
        .frame(width: w, height: h, alignment: .topLeading)
        .background(Color(red: 0x0E / 255, green: 0x0E / 255, blue: 0x10 / 255))
        .environment(\.colorScheme, .dark)
        .environmentObject(LocaleManager(language: lang))
    let host = NSHostingView(rootView: root)
    host.wantsLayer = true
    host.appearance = NSAppearance(named: .darkAqua)
    let win = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: w, height: h), styleMask: [.borderless],
                       backing: .buffered, defer: false)
    win.isReleasedWhenClosed = false
    win.appearance = host.appearance
    win.contentView = host
    win.orderBack(nil)
    defer { win.orderOut(nil); win.close() }
    RunLoop.main.run(until: Date().addingTimeInterval(1.0))
    captureLayer(host, w, h, to: dir.appendingPathComponent("swift_t0_settled.png"))
    model.segments[2].text = c1
    engine.elapsed = 4
    var t = 0.0
    for (i, dt) in [0.02, 0.04, 0.04, 0.05, 0.05, 0.1, 0.2, 0.5].enumerated() {
        if i == 3 { engine.elapsed = 5 }
        RunLoop.main.run(until: Date().addingTimeInterval(dt))
        t += dt
        captureLayer(host, w, h, to: dir.appendingPathComponent(String(format: "swift_t%03d.png", Int((t * 1000).rounded()))))
    }
}

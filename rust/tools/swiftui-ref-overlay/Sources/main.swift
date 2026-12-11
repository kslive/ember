// swiftui-ref-overlay render <outdir> [name-filter]
// Renders the ORIGINAL `LiveContextOverlayView` (LiveOverlay.swift) for fixed overlay states. Each case is
// `view.frame(w, h, .topLeading).background(bg).environment(\.colorScheme)` hosted in an NSHostingView inside
// a borderless window parked at (-20000, -20000), ordered back (never activated), rendered with
// `CALayer.render(in:)` at scale 2, then closed. Implicit animations are disabled (`transaction`) so the
// repeat-forever pulse/shimmer settle on their model values — the state `ember_ui::snapshot` renders.
// Names/fixtures are the contract with rust/crates/ember-visual-diff/src/catalog/screens/overlay.rs and
// rust/crates/ember-app/src/ui/overlay/fixtures.rs.
import AppKit
import Core
import EmberDS
import SwiftUI

struct OverlayCase {
    let name: String
    let width: CGFloat
    let height: CGFloat
    let scheme: ColorScheme
    let description: String
    let collapsed: Bool
    let phase: LiveContextEngine.Phase
}

@MainActor func fixtureEntries() -> [LiveContextEntry] {
    [
        LiveContextEntry(id: UUID(), at: 9, context: LiveContext(
            topic: "Шоу на ютубе",
            points: ["Шоу вытеснили **простое** общение", "Зрители устали от монтажа"])),
        LiveContextEntry(id: UUID(), at: 95, context: LiveContext(
            topic: "Интервью на вписке",
            points: ["Пять миллионов просмотров"],
            question: "как это возможно при блокировке?",
            answer: "Сослаться на `VPN` и зеркала")),
    ]
}

@MainActor let overlayCases: [OverlayCase] = [ColorScheme.dark, .light].flatMap { s -> [OverlayCase] in
    let tag = s == .dark ? "dark" : "light"
    return [
        OverlayCase(name: "overlay_pill_\(tag)", width: 100, height: 56, scheme: s,
                    description: "collapsed LIVE pill", collapsed: true, phase: .waiting),
        OverlayCase(name: "overlay_waiting_\(tag)", width: 352, height: 110, scheme: s,
                    description: "expanded card, waiting (shimmer)", collapsed: false, phase: .waiting),
        OverlayCase(name: "overlay_active_\(tag)", width: 352, height: 400, scheme: s,
                    description: "expanded card, 2-entry feed + grip", collapsed: false, phase: .active),
        OverlayCase(name: "overlay_degraded_\(tag)", width: 352, height: 110, scheme: s,
                    description: "expanded card, AI unavailable note", collapsed: false, phase: .degraded),
    ]
}

@MainActor func render(_ c: OverlayCase, into dir: URL) throws -> [String: Any] {
    let engine = LiveContextEngine()
    engine.phase = c.phase
    engine.entries = c.phase == .active ? fixtureEntries() : []
    let ui = OverlayUIState()
    ui.collapsed = c.collapsed
    let bg = c.scheme == .dark ? Color(red: 0x0E / 255, green: 0x0E / 255, blue: 0x10 / 255)
        : Color(red: 0xFA / 255, green: 0xF9 / 255, blue: 0xF7 / 255)
    let root = LiveContextOverlayView(engine: engine, ui: ui, onClose: {})
        .frame(width: c.width, height: c.height, alignment: .topLeading)
        .background(bg)
        .environment(\.colorScheme, c.scheme)
        .transaction { t in
            t.animation = nil
            t.disablesAnimations = true
        }
    let host = NSHostingView(rootView: root)
    host.wantsLayer = true
    host.appearance = NSAppearance(named: c.scheme == .dark ? .darkAqua : .aqua)
    let rect = NSRect(x: -20000, y: -20000, width: c.width, height: c.height)
    let win = NSWindow(contentRect: rect, styleMask: [.borderless], backing: .buffered, defer: false)
    win.isReleasedWhenClosed = false
    win.appearance = host.appearance
    win.contentView = host
    win.orderBack(nil)
    defer { win.orderOut(nil); win.close() }
    RunLoop.main.run(until: Date().addingTimeInterval(0.6))
    host.layoutSubtreeIfNeeded()
    host.display()
    CATransaction.flush()
    let scale: CGFloat = 2
    let w = Int(c.width * scale), h = Int(c.height * scale)
    let cs = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: cs,
                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { throw Err("ctx") }
    ctx.scaleBy(x: scale, y: scale)
    ctx.translateBy(x: 0, y: c.height)
    ctx.scaleBy(x: 1, y: -1)
    host.layer!.render(in: ctx)
    guard let img = ctx.makeImage() else { throw Err("image") }
    let rep = NSBitmapImageRep(cgImage: img)
    guard let png = rep.representation(using: .png, properties: [:]) else { throw Err("png") }
    try png.write(to: dir.appendingPathComponent("\(c.name).png"))
    return ["name": c.name, "category": "screens", "scheme": c.scheme == .dark ? "dark" : "light",
            "width": Double(c.width), "height": Double(c.height), "description": c.description]
}

struct Err: Error, CustomStringConvertible {
    let description: String
    init(_ d: String) { description = d }
}

@main enum Main {
    @MainActor static func main() {
        let args = CommandLine.arguments
        guard args.count >= 3, args[1] == "render" else {
            FileHandle.standardError.write(Data("usage: swiftui-ref-overlay render <outdir> [filter]\n".utf8))
            exit(2)
        }
        _ = NSApplication.shared
        NSApp.setActivationPolicy(.prohibited)
        EmberFonts.register()
        AccentPreset.current = AccentPreset.preset(id: "ember")
        let dir = URL(fileURLWithPath: args[2])
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let filter = args.count > 3 ? args[3] : nil
        var manifest: [[String: Any]] = []
        for c in overlayCases where filter.map({ c.name.contains($0) }) ?? true {
            do { manifest.append(try render(c, into: dir)) } catch {
                FileHandle.standardError.write(Data("\(c.name): \(error)\n".utf8))
                exit(1)
            }
        }
        let data = try! JSONSerialization.data(withJSONObject: manifest, options: [.prettyPrinted, .sortedKeys])
        try! data.write(to: dir.appendingPathComponent("manifest.json"))
        print("rendered \(manifest.count) cases into \(dir.path)")
    }
}

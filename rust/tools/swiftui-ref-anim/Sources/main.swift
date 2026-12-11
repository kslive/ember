// swiftui-ref-anim capture <outdir> [name-filter]   (run via run.sh: scratch CFFIXED_USER_HOME)
//
// Animation ground truth (T27): hosts the ORIGINAL SwiftUI views in an NSHostingView inside a borderless
// window parked at (-20000, -20000), ordered back (activation policy prohibited, never on a display), lets
// the view settle, then runs the scenario's scripted steps (clicks through `NSWindow.sendEvent`, hover
// through the hosting view's own tracking area, model mutations) and captures the scenario's region of
// interest every display frame (1/60 s) in real time with `CALayer.render(in:)` of the presentation tree.
//
// Output per scenario `<outdir>/<name>/`: `pre.png` (settled, before the first step), `fNNN.png` frames
// (scale 2, 8-bit sRGB) and `frames.json` = {name, roi:[x,y,w,h], scale, steps:[{at, what}],
// frames:[{t, file}]} with `t` = seconds since the first step ran. Scenario names, sizes, ROIs and step
// times are the contract with rust/crates/ember-visual-diff/src/anim (the Rust capture of the same
// scenario).
import AppKit
import Core
import EmberDS
import SwiftUI

enum StepKind {
    /// Mouse down + up at a point (host coordinates, top-left origin).
    case click(CGPoint)
    case down(CGPoint)
    case up(CGPoint)
    /// Pointer enters / moves inside the view at a point.
    case hover(CGPoint)
    /// Pointer leaves the view.
    case exit
    /// Model mutation.
    case run(String, @MainActor () -> Void)
}

struct Step {
    let at: Double
    let kind: StepKind
    var label: String {
        switch kind {
        case let .click(p): "click \(Int(p.x)),\(Int(p.y))"
        case let .down(p): "down \(Int(p.x)),\(Int(p.y))"
        case let .up(p): "up \(Int(p.x)),\(Int(p.y))"
        case let .hover(p): "hover \(Int(p.x)),\(Int(p.y))"
        case .exit: "exit"
        case let .run(what, _): what
        }
    }
}

struct Scenario {
    let name: String
    let width: CGFloat
    let height: CGFloat
    /// Captured region (points, top-left origin).
    let roi: CGRect
    let scheme: ColorScheme
    /// Seconds captured after the first step.
    let duration: Double
    let steps: [Step]
    let view: @MainActor () -> AnyView
    /// Steps run before `pre.png` (initial hover etc.), not timed.
    var prepare: [StepKind] = []
    /// Capture scale: 2 (Retina) for small regions, 1 above 150 000 pt² (keeps the capture near 60 Hz).
    var scale: CGFloat { roi.width * roi.height > 150_000 ? 1 : 2 }
}

@MainActor final class Capturer {
    let host: NSView
    let win: NSWindow
    let s: Scenario
    let scale: CGFloat
    init(_ s: Scenario) {
        self.s = s
        scale = s.scale
        let bg = s.scheme == .dark ? Color(red: 0x0E / 255, green: 0x0E / 255, blue: 0x10 / 255)
            : Color(red: 0xFA / 255, green: 0xF9 / 255, blue: 0xF7 / 255)
        let root = s.view()
            .frame(width: s.width, height: s.height, alignment: .topLeading)
            .background(bg)
            .environment(\.colorScheme, s.scheme)
        let h = NSHostingView(rootView: root)
        h.wantsLayer = true
        h.appearance = NSAppearance(named: s.scheme == .dark ? .darkAqua : .aqua)
        host = h
        win = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: s.width, height: s.height),
                       styleMask: [.borderless], backing: .buffered, defer: false)
        win.isReleasedWhenClosed = false
        win.appearance = h.appearance
        win.contentView = h
        win.orderBack(nil)
    }

    func close() {
        win.orderOut(nil)
        win.close()
    }

    func windowPoint(_ p: CGPoint) -> NSPoint {
        host.convert(NSPoint(x: p.x, y: host.isFlipped ? p.y : s.height - p.y), to: nil)
    }

    func mouse(_ type: NSEvent.EventType, _ p: CGPoint) {
        let e = NSEvent.mouseEvent(with: type, location: windowPoint(p), modifierFlags: [],
                                   timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: win.windowNumber,
                                   context: nil, eventNumber: 0, clickCount: 1,
                                   pressure: type == .leftMouseDown ? 1 : 0)!
        win.sendEvent(e)
    }

    /// SwiftUI's hover reads tracking areas (the hosting view's own, and those of hosting views inside
    /// scroll views): the window is off every display, so the window server never generates enter/exit/move
    /// events — deliver them to every tracking-area owner directly.
    func trackingViews(_ v: NSView) -> [NSView] {
        (v.trackingAreas.isEmpty ? [] : [v]) + v.subviews.flatMap(trackingViews)
    }

    func pointer(_ type: NSEvent.EventType, _ p: CGPoint) {
        let loc = windowPoint(p)
        let now = ProcessInfo.processInfo.systemUptime
        for v in trackingViews(host) {
            for ta in v.trackingAreas {
                let inRect = ta.options.contains(.inVisibleRect) || ta.rect.contains(v.convert(loc, from: nil))
                if type == .mouseEntered && !inRect { continue }
                if type == .mouseEntered || type == .mouseExited {
                    let e = NSEvent.enterExitEvent(with: type, location: loc, modifierFlags: [], timestamp: now,
                                                   windowNumber: win.windowNumber, context: nil, eventNumber: 0,
                                                   trackingNumber: unsafeBitCast(ta, to: Int.self), userData: nil)!
                    let owner = (ta.owner as? NSResponder) ?? v
                    if type == .mouseEntered { owner.mouseEntered(with: e) } else { owner.mouseExited(with: e) }
                }
            }
            if type != .mouseExited {
                let mv = NSEvent.mouseEvent(with: .mouseMoved, location: loc, modifierFlags: [], timestamp: now,
                                            windowNumber: win.windowNumber, context: nil, eventNumber: 0, clickCount: 0,
                                            pressure: 0)!
                v.mouseMoved(with: mv)
            }
        }
    }

    var inside = false
    func perform(_ k: StepKind) {
        switch k {
        case let .click(p):
            mouse(.leftMouseDown, p)
            mouse(.leftMouseUp, p)
        case let .down(p): mouse(.leftMouseDown, p)
        case let .up(p): mouse(.leftMouseUp, p)
        case let .hover(p):
            pointer(inside ? .mouseMoved : .mouseEntered, p)
            inside = true
        case .exit:
            // Move outside every view first (SwiftUI re-hit-tests on moves), then exit.
            pointer(.mouseMoved, CGPoint(x: -100, y: -100))
            pointer(.mouseExited, CGPoint(x: -100, y: -100))
            inside = false
        case let .run(_, f): f()
        }
    }

    func snapshot() -> CGImage {
        let r = s.roi
        let w = Int((r.width * scale).rounded()), h = Int((r.height * scale).rounded())
        let cs = CGColorSpace(name: CGColorSpace.sRGB)!
        let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: cs,
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        ctx.scaleBy(x: scale, y: scale)
        ctx.translateBy(x: -r.minX, y: r.maxY)
        ctx.scaleBy(x: 1, y: -1)
        // Flipped hosting view: layer y grows downwards like the ROI.
        (host.layer!.presentation() ?? host.layer!).render(in: ctx)
        return ctx.makeImage()!
    }

    func write(_ img: CGImage, to url: URL) {
        let rep = NSBitmapImageRep(cgImage: img)
        try! rep.representation(using: .png, properties: [:])!.write(to: url)
    }

    func run(into dir: URL) -> [String: Any] {
        try? FileManager.default.removeItem(at: dir)
        try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        RunLoop.main.run(until: Date().addingTimeInterval(1.0))
        for k in s.prepare {
            perform(k)
            RunLoop.main.run(until: Date().addingTimeInterval(0.6))
        }
        write(snapshot(), to: dir.appendingPathComponent("pre.png"))
        var pending = s.steps.sorted { $0.at < $1.at }
        let t0 = CACurrentMediaTime()
        // Frames stay in memory until the run ends: encoding a PNG inside the loop (a full window is
        // tens of ms) skipped 60 Hz boundaries and left 35–200 ms gaps in the sampled curve.
        var frames: [(Double, CGImage)] = []
        while true {
            let now = CACurrentMediaTime() - t0
            while let st = pending.first, st.at <= now + 1e-4 {
                perform(st.kind)
                pending.removeFirst()
            }
            // Next 60 Hz boundary, at least 12 ms away: SwiftUI advances its own animations on its
            // display-link tick, so after a slow snapshot (a full window takes 60–100 ms) a short
            // run-loop slice would capture the state of the tick before the snapshot — stale by up
            // to the snapshot's duration — under a fresh timestamp.
            var next = (floor(now * 60) + 1) / 60
            if next - now < 0.012 { next += 1.0 / 60 }
            if next > s.duration { break }
            RunLoop.main.run(until: Date().addingTimeInterval(max(0, next - (CACurrentMediaTime() - t0))))
            let t = CACurrentMediaTime() - t0
            frames.append((t, snapshot()))
        }
        var meta_frames: [[String: Any]] = []
        for (n, (t, img)) in frames.enumerated() {
            let file = String(format: "f%03d.png", n)
            write(img, to: dir.appendingPathComponent(file))
            meta_frames.append(["t": t, "file": file])
        }
        let meta: [String: Any] = [
            "name": s.name, "roi": [s.roi.minX, s.roi.minY, s.roi.width, s.roi.height], "scale": Double(scale),
            "size": [Double(s.width), Double(s.height)],
            "steps": s.steps.map { ["at": $0.at, "what": $0.label] }, "frames": meta_frames,
        ]
        let data = try! JSONSerialization.data(withJSONObject: meta, options: [.prettyPrinted, .sortedKeys])
        try! data.write(to: dir.appendingPathComponent("frames.json"))
        return meta
    }
}

@main enum Main {
    @MainActor static func main() {
        let args = CommandLine.arguments
        guard args.count >= 3, args[1] == "capture" || args[1] == "list" else {
            FileHandle.standardError.write(Data("usage: swiftui-ref-anim capture <outdir> [filter] | list\n".utf8))
            exit(2)
        }
        guard ProcessInfo.processInfo.environment["CFFIXED_USER_HOME"] != nil else {
            FileHandle.standardError.write(Data("refusing to run without CFFIXED_USER_HOME (use run.sh)\n".utf8))
            exit(2)
        }
        _ = NSApplication.shared
        NSApp.setActivationPolicy(.prohibited)
        EmberFonts.register()
        let dir = URL(fileURLWithPath: args[2])
        let filter = args.count > 3 ? args[3] : nil
        var done = 0
        for s in allScenarios() where filter.map({ f in f.split(separator: ",").contains { s.name.contains($0) } }) ?? true {
            if args[1] == "list" { print(s.name); continue }
            let c = Capturer(s)
            let meta = c.run(into: dir.appendingPathComponent(s.name))
            c.close()
            print("\(s.name): \((meta["frames"] as! [Any]).count) frames")
            done += 1
        }
        print("captured \(done) scenarios into \(dir.path)")
    }
}

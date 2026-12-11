// swiftui-ref-shell render <outdir> [name-filter]
// Each case is `view.frame(w, h, .topLeading).background(bg).environment(\.colorScheme)` with a
// LocaleManager environment object, hosted in an NSHostingView inside a borderless window parked at
// (-20000, -20000), ordered back (never activated / never on a visible screen area), rendered with
// `CALayer.render(in:)` at scale 2 after 1.5 s of run loop (appear animations + typewriter settle), and
// closed. Output: `<name>.png` (8-bit sRGB) + manifest.json in the swiftui-ref format.
import AppKit
import Core
import EmberDS
import SwiftUI

@MainActor func render(_ c: ShellCase, into dir: URL) throws -> [String: Any] {
    let bg = c.scheme == .dark ? Color(red: 0x0E / 255, green: 0x0E / 255, blue: 0x10 / 255)
        : Color(red: 0xFA / 255, green: 0xF9 / 255, blue: 0xF7 / 255)
    let root = c.view()
        .frame(width: c.width, height: c.height, alignment: .topLeading)
        .background(bg)
        .environment(\.colorScheme, c.scheme)
        .environmentObject(LocaleManager(language: c.language))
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
    RunLoop.main.run(until: Date().addingTimeInterval(0.3))
    if let q = c.search, let tf = findTextField(host) {
        tf.stringValue = q
        tf.delegate?.controlTextDidChange?(Notification(name: NSControl.textDidChangeNotification, object: tf))
    }
    RunLoop.main.run(until: Date().addingTimeInterval(c.name.contains("recording") ? 4 : 1.5))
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

@MainActor func findTextField(_ v: NSView) -> NSTextField? {
    if let tf = v as? NSTextField, tf.isEditable { return tf }
    for s in v.subviews { if let f = findTextField(s) { return f } }
    return nil
}

struct Err: Error, CustomStringConvertible {
    let description: String
    init(_ d: String) { description = d }
}

@main enum Main {
    @MainActor static func main() {
        let args = CommandLine.arguments
        if args.count >= 3, args[1] == "timeline" {
            _ = NSApplication.shared
            NSApp.setActivationPolicy(.prohibited)
            EmberFonts.register()
            AccentPreset.current = AccentPreset.preset(id: "ember")
            let dir = URL(fileURLWithPath: args[2])
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let which = args.count > 3 ? args[3] : "all"
            for name in which == "all" ? ["silence", "reveal", "final", "overflow"] : [which] {
                runTimeline(dir: dir, name: name)
            }
            return
        }
        guard args.count >= 3, args[1] == "render" else {
            FileHandle.standardError.write(Data("usage: swiftui-ref-shell render <outdir> [filter]\n".utf8))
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
        for c in shellCases where filter.map({ c.name.contains($0) }) ?? true {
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

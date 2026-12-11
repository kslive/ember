// swiftui-ref-settings render <outdir> [name-filter]   (run via run.sh: scratch CFFIXED_USER_HOME)
// Renderer = rust/tools/swiftui-ref-shell/Sources/main.swift: NSHostingView in a borderless window parked at
// (-20000, -20000), ordered back (never activated), CALayer.render(in:) at scale 2 after the run loop settles,
// then closed. Output: `<name>.png` (8-bit sRGB) + manifest.json in the swiftui-ref format.
import AppKit
import Core
import EmberDS
import SwiftUI

@MainActor func render(_ c: SettingsCase, into dir: URL) throws -> [String: Any] {
    SettingsFixture.reset()
    UserDefaults.standard.set(c.language.rawValue, forKey: "ember.language")
    let env = Env()
    baseline(env)
    env.theme.setTheme(c.scheme == .dark ? .dark : .light)
    env.theme.setAccent(AccentPreset.preset(id: "ember"))
    c.setup(env)
    let bg = c.scheme == .dark ? Color(red: 0x0E / 255, green: 0x0E / 255, blue: 0x10 / 255)
        : Color(red: 0xFA / 255, green: 0xF9 / 255, blue: 0xF7 / 255)
    let root = c.view(env)
        .frame(width: c.width, height: c.height, alignment: .topLeading)
        .background(bg)
        .environment(\.colorScheme, c.scheme)
        .environmentObject(LocaleManager(language: c.language))
        .environmentObject(env.theme)
        .environmentObject(env.settings)
        .environmentObject(env.updater)
        .environmentObject(env.templates)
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
    RunLoop.main.run(until: Date().addingTimeInterval(1.2))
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
            FileHandle.standardError.write(Data("usage: swiftui-ref-settings render <outdir> [filter]\n".utf8))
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
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let filter = args.count > 3 ? args[3] : nil
        var manifest: [[String: Any]] = []
        for c in settingsCases where filter.map({ c.name.contains($0) }) ?? true {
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

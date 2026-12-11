import CoreGraphics
import Foundation
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

extension RefCase {
    /// The exact wrapper every case is rendered in.
    static func framed() -> some View {
        Self()
            .frame(width: width, height: height, alignment: .topLeading)
            .background(scheme == .dark ? Dk.bg : Lt.bg)
            .environment(\.colorScheme, scheme)
    }

    /// Renders offscreen at scale 2 and writes `<dir>/<name>.png`. Returns the manifest entry.
    @MainActor static func render(into dir: URL) throws -> [String: Any] {
        let renderer = ImageRenderer(content: framed())
        renderer.scale = 2
        renderer.isOpaque = true
        renderer.colorMode = .nonLinear
        guard let image = renderer.cgImage else { throw RefError("ImageRenderer produced no image for \(name)") }
        try writeSRGBPNG(image, to: dir.appendingPathComponent("\(name).png"))
        return [
            "name": name,
            "category": category,
            "scheme": scheme == .dark ? "dark" : "light",
            "width": Double(width),
            "height": Double(height),
            "description": description
        ]
    }
}

struct RefError: Error, CustomStringConvertible {
    let description: String
    init(_ d: String) { description = d }
}

/// Redraws `image` into an 8-bit sRGB RGBA bitmap and encodes it as PNG (no NSImage/TIFF round trip).
func writeSRGBPNG(_ image: CGImage, to url: URL) throws {
    let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let ctx = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8,
                              bytesPerRow: 0, space: srgb,
                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
        throw RefError("CGContext failed")
    }
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
    guard let out = ctx.makeImage(),
          let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else {
        throw RefError("PNG encode setup failed for \(url.path)")
    }
    CGImageDestinationAddImage(dest, out, nil)
    guard CGImageDestinationFinalize(dest) else { throw RefError("PNG write failed for \(url.path)") }
}

func writeJSON(_ value: Any, to url: URL) throws {
    let data = try JSONSerialization.data(withJSONObject: value, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
    try data.write(to: url)
}

@MainActor func runRender(outdir: String, filter: String?) throws {
    let dir = URL(fileURLWithPath: outdir)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    var manifest: [[String: Any]] = []
    for c in allCases where filter.map({ c.name.contains($0) }) ?? true {
        manifest.append(try c.render(into: dir))
        print("rendered \(c.name)")
    }
    try writeJSON(manifest, to: dir.appendingPathComponent("manifest.json"))
    print("wrote \(manifest.count) cases + manifest.json to \(dir.path)")
}

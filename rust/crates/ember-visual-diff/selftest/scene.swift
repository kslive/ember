// SwiftUI twin of the CALayer validation scene in ../src/selftest.rs (keep both in sync), rendered
// offscreen with ImageRenderer at scale 2 → sRGB RGBA8 PNG.
// usage: scene <out.png> <fonts dir>
import CoreText
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

func rgb(_ hex: UInt32, _ o: Double = 1) -> Color {
    Color(.sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255, blue: Double(hex & 0xFF) / 255, opacity: o)
}

struct Scene: View {
    var body: some View {
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 14, style: .continuous).fill(rgb(0x1C1C1F))
                .shadow(color: rgb(0xF97316, 0.6), radius: 22, x: 0, y: 8)
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Color(.sRGB, white: 1, opacity: 0.07), lineWidth: 1))
                .frame(width: 150, height: 90).offset(x: 20, y: 20)
            Circle().fill(rgb(0xF97316)).frame(width: 64, height: 64).blur(radius: 6).offset(x: 200, y: 24)
            Circle().strokeBorder(AngularGradient(colors: [rgb(0xF97316), rgb(0x34D399), rgb(0x60A5FA), rgb(0xF97316)], center: .center), lineWidth: 4)
                .frame(width: 50, height: 50).blur(radius: 2).offset(x: 20, y: 130)
            Circle().fill(RadialGradient(colors: [rgb(0xFB923C), rgb(0xF97316, 0)], center: .center, startRadius: 0, endRadius: 25))
                .frame(width: 50, height: 50).offset(x: 90, y: 130)
            Text("Планёрка · Sprint").font(.custom("Geist-SemiBold", fixedSize: 17)).foregroundStyle(rgb(0xF5F5F4))
                .fixedSize().offset(x: 160, y: 124)
            LinearGradient(colors: [rgb(0xF97316), rgb(0x60A5FA)], startPoint: .leading, endPoint: .trailing)
                .frame(width: 140, height: 24)
                .mask(LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing))
                .offset(x: 160, y: 160)
        }
        .frame(width: 320, height: 200, alignment: .topLeading)
        .background(rgb(0x0E0E10))
        .environment(\.colorScheme, .dark)
    }
}

@main
struct Main {
    @MainActor static func main() {
        let fonts = URL(fileURLWithPath: CommandLine.arguments[2])
        for n in ["Geist-SemiBold"] {
            let url = fonts.appendingPathComponent("\(n).ttf")
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }
        let r = ImageRenderer(content: Scene())
        r.scale = 2
        r.isOpaque = true
        r.colorMode = .nonLinear
        let img = r.cgImage!
        let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
        let ctx = CGContext(data: nil, width: img.width, height: img.height, bitsPerComponent: 8, bytesPerRow: 0, space: srgb,
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        ctx.draw(img, in: CGRect(x: 0, y: 0, width: img.width, height: img.height))
        let out = URL(fileURLWithPath: CommandLine.arguments[1])
        let dest = CGImageDestinationCreateWithURL(out as CFURL, UTType.png.identifier as CFString, 1, nil)!
        CGImageDestinationAddImage(dest, ctx.makeImage()!, nil)
        CGImageDestinationFinalize(dest)
    }
}

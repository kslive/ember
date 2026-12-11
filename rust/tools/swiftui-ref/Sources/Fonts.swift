import CoreText
import Foundation

/// Mirrors native/Modules/Core/DesignSystem/Sources/Tokens/EmberFonts.swift: registers the 7 bundled
/// Geist faces process-wide so `Font.custom(<PostScriptName>, fixedSize:)` resolves them.
enum EmberFonts {
    static let faces = [
        "Geist-Light", "Geist-Regular", "Geist-Medium", "Geist-SemiBold", "Geist-Bold",
        "GeistMono-Regular", "GeistMono-Medium"
    ]

    /// `$EMBER_FONTS` or `<rust>/resources/fonts`, resolved from this source file's location.
    static var directory: URL {
        if let env = ProcessInfo.processInfo.environment["EMBER_FONTS"] {
            return URL(fileURLWithPath: env)
        }
        return URL(fileURLWithPath: #filePath) // rust/tools/swiftui-ref/Sources/Fonts.swift
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("resources/fonts")
    }

    /// Registers every face and verifies each PostScript name resolves to that exact face
    /// (CoreText silently substitutes a system font otherwise). Exits on failure.
    static func register() {
        for name in faces {
            let url = directory.appendingPathComponent("\(name).ttf")
            var error: Unmanaged<CFError>?
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, &error)
            let font = CTFontCreateWithName(name as CFString, 12, nil)
            let resolved = CTFontCopyPostScriptName(font) as String
            guard resolved == name else {
                FileHandle.standardError.write(Data("font \(name) not registered from \(url.path) (resolved \(resolved))\n".utf8))
                exit(1)
            }
        }
    }
}

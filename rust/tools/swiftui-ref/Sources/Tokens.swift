import SwiftUI

// Public only because the verbatim `public` EmberIcon copy uses `Dk.text` as a default argument.

/// sRGB color from 0xRRGGBB (same math as `Color(hex:)` in EmberColor.swift).
public func rgb(_ hex: UInt32, _ opacity: Double = 1) -> Color {
    Color(.sRGB,
          red: Double((hex >> 16) & 0xFF) / 255,
          green: Double((hex >> 8) & 0xFF) / 255,
          blue: Double(hex & 0xFF) / 255,
          opacity: opacity)
}

/// Ember tokens, dark appearance (EmberColor.swift, accent preset "ember").
public enum Dk {
    public static let bg = rgb(0x0E0E10)
    public static let surface = rgb(0x161618)
    public static let surface2 = rgb(0x1C1C1F)
    public static let text = rgb(0xF5F5F4)
    public static let text2 = rgb(0xA1A1A0)
    public static let text3 = rgb(0x6B6B6A)
    public static let accent = rgb(0xF97316)
    public static let accentText = rgb(0xFB923C)
    public static let accentWeak = rgb(0xF97316, 0.13)
    public static let border = Color(.sRGB, white: 1, opacity: 0.07)
    public static let borderStrong = Color(.sRGB, white: 1, opacity: 0.13)
    public static let good = rgb(0x34D399)
    public static let rec = rgb(0xEF4444)
}

/// Ember tokens, light appearance.
public enum Lt {
    public static let bg = rgb(0xFAF9F7)
    public static let surface = rgb(0xF0EDE8)
    public static let surface2 = rgb(0xFFFFFF)
    public static let text = rgb(0x1C1B1A)
    public static let text2 = rgb(0x605D58)
    public static let text3 = rgb(0x908D88)
    public static let accent = rgb(0xF97316)
    public static let accentText = rgb(0xC2410C)
    public static let accentWeak = rgb(0xF97316, 0.10)
    public static let border = Color(.sRGB, white: 0, opacity: 0.07)
    public static let borderStrong = Color(.sRGB, white: 0, opacity: 0.14)
    public static let good = rgb(0x0F9D6B)
    public static let rec = rgb(0xDC2626)
}

import EmberDS
import SwiftUI

/// Reference-only copy of `SageGlowButton` (DesignSystem/Components/SageGlowButton.swift) with the
/// animation frozen at its model state (`rotation = 0`, not hovering), like `DSSageForced` in
/// rust/tools/swiftui-ref/Sources/CasesDesignSupport.swift. Declared in the `DesignSystem` shim
/// module, it shadows the re-exported EmberDS type, so the ORIGINAL MeetingDetailsView.swift
/// compiles unchanged while offscreen captures no longer catch the 3 s rotation mid-flight
/// (the Rust side renders the same model state). Body identical to the original otherwise.
public struct SageGlowButton: View {
    private let title: String
    private let action: () -> Void
    private let rotation = 0.0
    private let hovering = false

    @Environment(\.colorScheme) private var scheme

    public init(_ title: String, action: @escaping () -> Void) {
        self.title = title
        self.action = action
    }

    private static func hex(_ v: UInt32, _ opacity: Double = 1) -> Color {
        Color(.sRGB, red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255,
              blue: Double(v & 0xFF) / 255, opacity: opacity)
    }

    private var brand: Color {
        scheme == .dark ? Self.hex(0x4CC38A) : Self.hex(0x16895A)
    }

    private var glint: Color {
        scheme == .dark ? Color(white: 1, opacity: 0.95) : brand.opacity(0.45)
    }

    private var sweep: AngularGradient {
        AngularGradient(
            gradient: Gradient(stops: [
                .init(color: brand, location: 0.0),
                .init(color: brand.opacity(0.6), location: 0.22),
                .init(color: glint, location: 0.5),
                .init(color: brand.opacity(0.6), location: 0.78),
                .init(color: brand, location: 1.0)
            ]),
            center: .center, angle: .degrees(rotation)
        )
    }

    /// The capture path (`CALayer.render(in:)` of an NSHostingView) drops layer filters, so the
    /// blurred glow strokes would vanish; the frozen button is therefore pre-rasterized with
    /// `ImageRenderer` (which renders blur) at scale 2, with a 12-pt margin for the glow, and
    /// placed back at the original layout size.
    public var body: some View {
        let margin: CGFloat = 12
        let renderer = ImageRenderer(content: glowButton.padding(margin).environment(\.colorScheme, scheme))
        renderer.scale = 2
        return Group {
            if let img = renderer.nsImage {
                Image(nsImage: img).padding(-margin)
            } else {
                glowButton
            }
        }
    }

    private var glowButton: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Circle().fill(brand).frame(width: 6, height: 6)
                Text(title).font(EmberType.medium(12.5)).foregroundStyle(brand)
                    .lineLimit(1).fixedSize()
            }
            .padding(.horizontal, 13)
            .frame(height: 30)
            .background(Capsule().fill(EmberColor.surface.opacity(hovering ? 1 : 0.65)))
            .overlay {
                ZStack {
                    Capsule().stroke(sweep, lineWidth: 3).blur(radius: 6).opacity(hovering ? 0.8 : 0.55)
                    Capsule().stroke(sweep, lineWidth: 1.6).blur(radius: 2)
                    Capsule().strokeBorder(sweep, lineWidth: 1)
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
    }
}

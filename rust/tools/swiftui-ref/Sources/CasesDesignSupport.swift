// Forced-state replicas for the T11 design cases (owner: DesignSystem). ImageRenderer renders one
// frame without events, so hover / pressed / mid-animation states of the ORIGINAL components (module
// EmberDS) cannot be reached; each replica below is the original body with that private @State
// replaced by a constant. Everything else in CasesDesign.swift uses the original components directly.
import Core
import EmberDS
import SwiftUI

/// The 20 glyphs in `EmberIcon.Glyph` declaration order.
let dsGlyphs: [EmberDS.EmberIcon.Glyph] = [
    .search, .home, .settings, .globe, .mic, .pause, .play, .download, .check, .close,
    .chevronRight, .trash, .sparkle, .lock, .bolt, .file, .arrowRight, .waves, .copy, .minus
]

/// EmberButton.swift body with `hovering` constant and EmberPressStyle's `isPressed` constant (enabled).
struct DSButtonForced: View {
    let title: String
    let kind: EmberButtonStyleKind
    let hovering: Bool
    let pressed: Bool

    var body: some View {
        Text(title)
            .font(EmberType.medium(14))
            .foregroundStyle(kind == .primary ? Color.white : EmberColor.text2)
            .frame(height: 44)
            .padding(.horizontal, 18)
            .background(background)
            .overlay(Color.white.opacity(hovering ? (kind == .primary ? 0.10 : 0.05) : 0))
            .overlay(RoundedRectangle(cornerRadius: EmberRadius.md)
                .strokeBorder(kind == .primary ? Color.clear : EmberColor.border, lineWidth: 1))
            .clipShape(RoundedRectangle(cornerRadius: EmberRadius.md))
            .contentShape(Rectangle())
            .scaleEffect(pressed ? 0.975 : 1)
            .modifier(DSGlow(enabled: kind == .primary))
    }

    @ViewBuilder private var background: some View {
        switch kind {
        case .primary: EmberColor.accent
        case .secondary: EmberColor.surface2
        case .ghost: Color.clear
        }
    }
}

private struct DSGlow: ViewModifier {
    let enabled: Bool
    func body(content: Content) -> some View {
        if enabled { content.emberAccentGlow() } else { content }
    }
}

/// Interactions.swift `HoverHighlight` with `hovering` = true.
struct DSHoverForced: ViewModifier {
    let cornerRadius: CGFloat
    let intensity: Double
    func body(content: Content) -> some View {
        content
            .overlay(RoundedRectangle(cornerRadius: cornerRadius).fill(Color.primary.opacity(intensity)))
            .contentShape(RoundedRectangle(cornerRadius: cornerRadius))
    }
}

/// SageGlowButton.swift body with `rotation` / `hovering` constant.
struct DSSageForced: View {
    let title: String
    let rotation: Double
    let hovering: Bool
    @Environment(\.colorScheme) private var scheme

    private var brand: Color { scheme == .dark ? Color(hex: "4CC38A") : Color(hex: "16895A") }
    private var glint: Color { scheme == .dark ? Color(white: 1, opacity: 0.95) : brand.opacity(0.45) }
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

    var body: some View {
        HStack(spacing: 7) {
            Circle().fill(brand).frame(width: 6, height: 6)
            Text(title).font(EmberType.medium(12.5)).foregroundStyle(brand).lineLimit(1).fixedSize()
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
    }
}

/// EmberAnimations.swift `ShimmerSweep` frozen at `phase`.
struct DSShimmerFrozen: ViewModifier {
    let phase: CGFloat
    func body(content: Content) -> some View {
        content.overlay {
            GeometryReader { geo in
                LinearGradient(
                    stops: [
                        .init(color: .clear, location: 0),
                        .init(color: EmberColor.text.opacity(0.05), location: 0.4),
                        .init(color: EmberColor.text.opacity(0.09), location: 0.5),
                        .init(color: EmberColor.text.opacity(0.05), location: 0.6),
                        .init(color: .clear, location: 1)
                    ],
                    startPoint: .leading, endPoint: .trailing
                )
                .frame(width: geo.size.width * 0.55)
                .offset(x: -geo.size.width * 0.55 + phase * geo.size.width * 1.55)
            }
            .mask(content)
            .allowsHitTesting(false)
        }
    }
}

/// EmberDialog.swift `RenameDialog` body with the plain `TextField` replaced by `Color.clear` (ImageRenderer
/// draws AppKit-backed text fields as a yellow "unsupported" placeholder). The field's frame comes from the
/// surrounding `.padding(.horizontal, 14).frame(height: 42)`, so layout and chrome are unchanged; the Rust
/// side renders the real (empty) field.
struct DSRenameForced: View {
    let title: String
    let confirmLabel: String
    let cancelLabel: String

    var body: some View {
        ZStack {
            Color.black.opacity(0.5).ignoresSafeArea()
            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 14) {
                    Text(title).font(EmberType.semibold(16.5)).foregroundStyle(EmberColor.text)
                    Color.clear
                        .font(EmberType.regular(14)).foregroundStyle(EmberColor.text)
                        .padding(.horizontal, 14).frame(height: 42)
                        .background(EmberColor.surface)
                        .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(EmberColor.accent, lineWidth: 1.5))
                        .clipShape(RoundedRectangle(cornerRadius: 11))
                }
                .padding(.horizontal, 24).padding(.top, 24).padding(.bottom, 20)

                HStack(spacing: 9) {
                    Spacer()
                    Text(cancelLabel).font(EmberType.medium(13.5)).foregroundStyle(EmberColor.text)
                        .padding(.horizontal, 16).frame(height: 38)
                        .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(EmberColor.borderStrong, lineWidth: 1))
                        .contentShape(Rectangle())
                    Text(confirmLabel).font(EmberType.semibold(13.5)).foregroundStyle(.white)
                        .padding(.horizontal, 18).frame(height: 38)
                        .background(EmberColor.accent)
                        .clipShape(RoundedRectangle(cornerRadius: 11))
                        .contentShape(Rectangle())
                }
                .padding(.horizontal, 24).padding(.vertical, 14)
                .overlay(alignment: .top) { Rectangle().fill(EmberColor.border).frame(height: 1) }
            }
            .frame(width: 420)
            .background(EmberColor.surface2)
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(EmberColor.border, lineWidth: 1))
            .clipShape(RoundedRectangle(cornerRadius: 14))
            .shadow(color: .black.opacity(0.5), radius: 35, x: 0, y: 24)
        }
    }
}

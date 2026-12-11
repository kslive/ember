import SwiftUI

// Static copies of Ember DesignSystem components used by the gallery. Each one is the native body with
// tokens inlined (Dk / Lt) and every animation / hover / onAppear removed (state passed in as constants).

/// native/Modules/Core/DesignSystem/Sources/Components/EmberToggle.swift, static `isOn`, dark tokens,
/// `.animation(.spring(response: 0.32, dampingFraction: 0.7), value: isOn)` dropped.
struct EmberToggleStatic: View {
    let isOn: Bool

    var body: some View {
        Button {
        } label: {
            Capsule()
                .fill(isOn ? Dk.accent : Dk.borderStrong)
                .frame(width: 44, height: 24)
                .overlay(alignment: .leading) {
                    Circle()
                        .fill(.white)
                        .frame(width: 20, height: 20)
                        .shadow(color: .black.opacity(0.35), radius: 1, x: 0, y: 1)
                        .offset(x: isOn ? 22 : 2)
                }
        }
        .buttonStyle(.plain)
    }
}

/// native/Modules/Core/DesignSystem/Sources/Animations/EmberAnimations.swift `ShimmerSweep`, frozen at a
/// fixed `phase` (the app animates 0 -> 1 linearly over 1.3s), dark text token.
struct ShimmerSweepStatic: ViewModifier {
    let phase: CGFloat
    func body(content: Content) -> some View {
        content
            .overlay {
                GeometryReader { geo in
                    LinearGradient(
                        stops: [
                            .init(color: .clear, location: 0),
                            .init(color: Dk.text.opacity(0.05), location: 0.4),
                            .init(color: Dk.text.opacity(0.09), location: 0.5),
                            .init(color: Dk.text.opacity(0.05), location: 0.6),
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

/// native/Modules/Core/DesignSystem/Sources/Components/SageGlowButton.swift, dark scheme, static
/// `rotation` / `hovering`; hoverCursor/onHover/animation/onAppear dropped.
struct SageGlowButtonStatic: View {
    let title: String
    let rotation: Double
    let hovering: Bool

    private var brand: Color {
        rgb(0x4CC38A) // scheme == .dark ? Color(hex: "4CC38A") : Color(hex: "16895A")
    }

    private var glint: Color {
        Color(white: 1, opacity: 0.95) // dark; light: brand.opacity(0.45)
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

    var body: some View {
        Button(action: {}) {
            HStack(spacing: 7) {
                Circle().fill(brand).frame(width: 6, height: 6)
                Text(title).font(.custom("Geist-Medium", fixedSize: 12.5)).foregroundStyle(brand)
                    .lineLimit(1).fixedSize()
            }
            .padding(.horizontal, 13)
            .frame(height: 30)
            .background(Capsule().fill(Dk.surface.opacity(hovering ? 1 : 0.65)))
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

/// /Users/kslff/ember-rs-lab/EvalUIFramework/swiftui-ref/main.swift `Toggle44` (verbatim).
struct Toggle44: View {
    var isOn: Bool
    var body: some View {
        Capsule().fill(isOn ? Dk.accent : Color.white.opacity(0.13)).frame(width: 44, height: 24)
            .overlay(alignment: .leading) {
                Circle().fill(.white).frame(width: 20, height: 20)
                    .shadow(color: .black.opacity(0.35), radius: 1, x: 0, y: 1)
                    .offset(x: isOn ? 22 : 2)
            }
    }
}

/// /Users/kslff/ember-rs-lab/EvalUIFramework/swiftui-ref/main.swift `Card` (verbatim, 500x316 incl. padding).
struct PrototypeCard: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Планёрка · Sprint review").font(.custom("Geist-SemiBold", fixedSize: 23)).tracking(-0.46)
                .foregroundStyle(Color(white: 0.96))
            Text("12 ДЕК · 14:05 · 47 МИН").font(.custom("GeistMono-Regular", fixedSize: 12))
                .foregroundStyle(Color(.sRGB, red: 0x6B / 255, green: 0x6B / 255, blue: 0x6A / 255)).padding(.top, 6)
            Text("Съешь же ещё этих мягких французских булок, да выпей чаю. The quick brown fox jumps over the lazy dog — 0123456789")
                .font(.custom("Geist-Regular", fixedSize: 13.5)).lineSpacing(3)
                .foregroundStyle(Color(.sRGB, red: 0xA1 / 255, green: 0xA1 / 255, blue: 0xA0 / 255)).padding(.top, 12)
            HStack {
                Text("Живой контекст").font(.custom("Geist-Medium", fixedSize: 14)).foregroundStyle(Color(white: 0.96))
                Spacer()
                Toggle44(isOn: true)
            }.padding(.top, 18)
            RoundedRectangle(cornerRadius: 2)
                .fill(LinearGradient(colors: [Color(.sRGB, red: 0xFD / 255, green: 0xBA / 255, blue: 0x74 / 255),
                                              Color(.sRGB, red: 0xEA / 255, green: 0x58 / 255, blue: 0x0C / 255)],
                                     startPoint: .leading, endPoint: .trailing))
                .frame(height: 4).padding(.top, 26)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 24).padding(.top, 22)
        .frame(width: 420, height: 236, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color(.sRGB, red: 0x1C / 255, green: 0x1C / 255, blue: 0x1F / 255)))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color.white.opacity(0.07), lineWidth: 1))
        .shadow(color: Dk.accent.opacity(0.3), radius: 22, x: 0, y: 8) // emberAccentGlow()
        .padding(40)
        .background(Color(.sRGB, red: 0x0E / 255, green: 0x0E / 255, blue: 0x10 / 255))
    }
}

/// `PrototypeCard` with light tokens (text #1C1B1A, text3 #908D88, text2 #605D58, surface2 #FFFFFF,
/// border black .07, toggle off-track black .14, bg #FAF9F7).
struct PrototypeCardLight: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Планёрка · Sprint review").font(.custom("Geist-SemiBold", fixedSize: 23)).tracking(-0.46)
                .foregroundStyle(Lt.text)
            Text("12 ДЕК · 14:05 · 47 МИН").font(.custom("GeistMono-Regular", fixedSize: 12))
                .foregroundStyle(Lt.text3).padding(.top, 6)
            Text("Съешь же ещё этих мягких французских булок, да выпей чаю. The quick brown fox jumps over the lazy dog — 0123456789")
                .font(.custom("Geist-Regular", fixedSize: 13.5)).lineSpacing(3)
                .foregroundStyle(Lt.text2).padding(.top, 12)
            HStack {
                Text("Живой контекст").font(.custom("Geist-Medium", fixedSize: 14)).foregroundStyle(Lt.text)
                Spacer()
                Capsule().fill(Lt.accent).frame(width: 44, height: 24)
                    .overlay(alignment: .leading) {
                        Circle().fill(.white).frame(width: 20, height: 20)
                            .shadow(color: .black.opacity(0.35), radius: 1, x: 0, y: 1)
                            .offset(x: 22)
                    }
            }.padding(.top, 18)
            RoundedRectangle(cornerRadius: 2)
                .fill(LinearGradient(colors: [rgb(0xFDBA74), rgb(0xEA580C)], startPoint: .leading, endPoint: .trailing))
                .frame(height: 4).padding(.top, 26)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 24).padding(.top, 22)
        .frame(width: 420, height: 236, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Lt.surface2))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Lt.border, lineWidth: 1))
        .shadow(color: Lt.accent.opacity(0.3), radius: 22, x: 0, y: 8) // emberAccentGlow()
        .padding(40)
        .background(Lt.bg)
    }
}

/// native/Modules/Core/DesignSystem/Sources/Animations/Interactions.swift `EmberPressStyle`, never pressed
/// (scaleEffect 1), animation dropped.
struct EmberPressStyleStatic: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(Rectangle())
            .scaleEffect(1)
    }
}

/// native/Modules/Core/DesignSystem/Sources/Components/EmberModelCard.swift body for state `.ready`,
/// badge nil, English strings ("Ready", "Select"), dark tokens. `.emberHover(cornerRadius: 11)` is
/// invisible when not hovered (Color.primary.opacity(0) overlay) and is omitted.
struct ModelCardReadyView: View {
    let name: String
    let desc: String
    let meta: String

    var body: some View {
        HStack(alignment: .top, spacing: 18) {
            VStack(alignment: .leading, spacing: 7) {
                HStack(spacing: 9) {
                    Text(name)
                        .font(.custom("Geist-SemiBold", fixedSize: 15)).tracking(-0.15)
                        .foregroundStyle(Dk.text)
                    HStack(spacing: 5) {
                        Circle().fill(Dk.good).frame(width: 6, height: 6)
                        Text("Ready")
                            .font(.custom("Geist-Regular", fixedSize: 11))
                            .foregroundStyle(Dk.good)
                    }
                    Spacer(minLength: 0)
                }
                Text(desc)
                    .font(.custom("Geist-Regular", fixedSize: 13)).lineSpacing(2)
                    .foregroundStyle(Dk.text2)
                    .fixedSize(horizontal: false, vertical: true)
                Text(meta)
                    .font(.custom("GeistMono-Regular", fixedSize: 11.5))
                    .foregroundStyle(Dk.text3)
                    .padding(.top, 2)
            }
            Button(action: {}) {
                Text("Select").font(.custom("Geist-Medium", fixedSize: 13)).foregroundStyle(Dk.text)
                    .padding(.horizontal, 16).frame(height: 34)
                    .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(Dk.borderStrong, lineWidth: 1))
            }
            .buttonStyle(EmberPressStyleStatic())
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 18)
        .background(Dk.surface2)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .strokeBorder(Dk.border, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }
}

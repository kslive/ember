import SwiftUI

// MARK: - effects

struct ShadowCard: RefCase {
    static let name = "shadow_card"
    static let category = "effects"
    static let width: CGFloat = 500
    static let height: CGFloat = 316
    static let description = "Prototype card (EvalUIFramework/swiftui-ref/main.swift) verbatim: continuous r14 surface2, 1pt border, accent .3 glow r22 y8"
    var body: some View {
        PrototypeCard()
    }
}

struct ShadowSweep: RefCase {
    static let name = "shadow_sweep"
    static let category = "effects"
    static let width: CGFloat = 470
    static let height: CGFloat = 140
    static let description = "60x60 surface2 squares with black shadow (opacity 1, offset 0), radius 1 / 5 / 11 / 22"
    var body: some View {
        HStack(spacing: 50) {
            Rectangle().fill(Dk.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 1, x: 0, y: 0)
            Rectangle().fill(Dk.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 5, x: 0, y: 0)
            Rectangle().fill(Dk.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 11, x: 0, y: 0)
            Rectangle().fill(Dk.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 22, x: 0, y: 0)
        }
        .padding(40)
    }
}

struct ShadowSweepLight: RefCase {
    static let name = "shadow_sweep_light"
    static let category = "effects"
    static let scheme: ColorScheme = .light
    static let width: CGFloat = 470
    static let height: CGFloat = 140
    static let description = "shadow_sweep on the light bg: white (surface2) squares, black shadow radius 1 / 5 / 11 / 22"
    var body: some View {
        HStack(spacing: 50) {
            Rectangle().fill(Lt.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 1, x: 0, y: 0)
            Rectangle().fill(Lt.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 5, x: 0, y: 0)
            Rectangle().fill(Lt.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 11, x: 0, y: 0)
            Rectangle().fill(Lt.surface2).frame(width: 60, height: 60).shadow(color: .black, radius: 22, x: 0, y: 0)
        }
        .padding(40)
    }
}

struct ShadowDialog: RefCase {
    static let name = "shadow_dialog"
    static let category = "effects"
    static let width: CGFloat = 520
    static let height: CGFloat = 260
    static let description = "420x120 dialog card (surface2, r14) with .shadow(black .5, radius 35, y 24)"
    var body: some View {
        RoundedRectangle(cornerRadius: 14).fill(Dk.surface2)
            .frame(width: 420, height: 120)
            .shadow(color: .black.opacity(0.5), radius: 35, x: 0, y: 24)
            .padding(.leading, 50)
            .padding(.top, 40)
    }
}

struct ShadowContent: RefCase {
    static let name = "shadow_content"
    static let category = "effects"
    static let width: CGFloat = 320
    static let height: CGFloat = 120
    static let description = "Shadow of rendered content (text glyphs + toggle), not a box: .shadow(accent .3, radius 22, y 8)"
    var body: some View {
        HStack(spacing: 12) {
            Text("Живой контекст").font(.custom("Geist-Medium", fixedSize: 14)).foregroundStyle(Dk.text)
            EmberToggleStatic(isOn: true)
        }
        .shadow(color: Dk.accent.opacity(0.3), radius: 22, x: 0, y: 8)
        .padding(40)
    }
}

struct Blur: RefCase {
    static let name = "blur"
    static let category = "effects"
    static let width: CGFloat = 360
    static let height: CGFloat = 100
    static let description = "Capsule stroke 3 accent blurred 6 and 2 (SageGlow layers); Text blurred 1.5"
    var body: some View {
        HStack(spacing: 30) {
            Capsule().stroke(Dk.accent, lineWidth: 3)
                .frame(width: 80, height: 30)
                .blur(radius: 6)
            Capsule().stroke(Dk.accent, lineWidth: 3)
                .frame(width: 80, height: 30)
                .blur(radius: 2)
            Text("Blur").font(.custom("Geist-SemiBold", fixedSize: 23)).foregroundStyle(Dk.text)
                .blur(radius: 1.5)
        }
        .padding(30)
    }
}

struct OpacityClipMask: RefCase {
    static let name = "opacity_clip_mask"
    static let category = "effects"
    static let width: CGFloat = 420
    static let height: CGFloat = 90
    static let description = "Group opacity without/with compositingGroup, clipShape(RoundedRectangle 11), Text masked by a LinearGradient"
    var body: some View {
        HStack(spacing: 24) {
            ZStack {
                Circle().fill(Dk.accent).frame(width: 40, height: 40).offset(x: -10)
                Circle().fill(Dk.text).frame(width: 40, height: 40).offset(x: 10)
            }
            .opacity(0.5)
            ZStack {
                Circle().fill(Dk.accent).frame(width: 40, height: 40).offset(x: -10)
                Circle().fill(Dk.text).frame(width: 40, height: 40).offset(x: 10)
            }
            .compositingGroup()
            .opacity(0.5)
            HStack(spacing: 0) {
                Dk.accent.frame(width: 40, height: 40)
                Dk.text2.frame(width: 40, height: 40)
            }
            .clipShape(RoundedRectangle(cornerRadius: 11))
            Text("Mask").font(.custom("Geist-SemiBold", fixedSize: 23)).foregroundStyle(Dk.text)
                .mask(LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing))
        }
        .padding(25)
    }
}

struct Transforms: RefCase {
    static let name = "transforms"
    static let category = "effects"
    static let width: CGFloat = 360
    static let height: CGFloat = 110
    static let description = "scaleEffect(1.07); scaleEffect(0.6, anchor: .topTrailing) with border on the layout frame; chevronRight rotated 90; rect rotated 45"
    var body: some View {
        HStack(spacing: 30) {
            Rectangle().fill(Dk.accent).frame(width: 40, height: 40)
                .scaleEffect(1.07)
            Rectangle().fill(Dk.accent).frame(width: 40, height: 40)
                .scaleEffect(0.6, anchor: .topTrailing)
                .border(Dk.text3, width: 1)
            EmberIcon(.chevronRight, size: 16)
                .rotationEffect(.degrees(90))
            Rectangle().fill(Dk.accent).frame(width: 30, height: 30)
                .rotationEffect(.degrees(45))
        }
        .padding(30)
    }
}

// MARK: - symbols

struct SFSymbols: RefCase {
    static let name = "sf_symbols"
    static let category = "symbols"
    static let width: CGFloat = 240
    static let height: CGFloat = 60
    static let description = "SF Symbols: waveform, waveform.circle.fill, arrow.clockwise (.system 12 semibold); sun.max, moon, laptopcomputer (.system 12.5 medium); text2"
    var body: some View {
        HStack(spacing: 14) {
            Image(systemName: "waveform").font(.system(size: 12, weight: .semibold))
            Image(systemName: "waveform.circle.fill").font(.system(size: 12, weight: .semibold))
            Image(systemName: "arrow.clockwise").font(.system(size: 12, weight: .semibold))
            Image(systemName: "sun.max").font(.system(size: 12.5, weight: .medium))
            Image(systemName: "moon").font(.system(size: 12.5, weight: .medium))
            Image(systemName: "laptopcomputer").font(.system(size: 12.5, weight: .medium))
        }
        .foregroundStyle(Dk.text2)
        .padding(20)
    }
}

// MARK: - components

struct ToggleOn: RefCase {
    static let name = "toggle_on"
    static let category = "components"
    static let width: CGFloat = 84
    static let height: CGFloat = 64
    static let description = "EmberToggle body, isOn = true"
    var body: some View {
        EmberToggleStatic(isOn: true)
            .padding(20)
    }
}

struct ToggleOff: RefCase {
    static let name = "toggle_off"
    static let category = "components"
    static let width: CGFloat = 84
    static let height: CGFloat = 64
    static let description = "EmberToggle body, isOn = false (track = borderStrong)"
    var body: some View {
        EmberToggleStatic(isOn: false)
            .padding(20)
    }
}

struct CardLight: RefCase {
    static let name = "card_light"
    static let category = "components"
    static let scheme: ColorScheme = .light
    static let width: CGFloat = 500
    static let height: CGFloat = 316
    static let description = "Prototype card with light tokens"
    var body: some View {
        PrototypeCardLight()
    }
}

struct ModelCardReady: RefCase {
    static let name = "model_card_ready"
    static let category = "components"
    static let width: CGFloat = 480
    static let height: CGFloat = 170
    static let description = "EmberModelCard .ready (dark), width 440"
    var body: some View {
        ModelCardReadyView(
            name: "Whisper Large v3 Turbo",
            desc: "Best accuracy for long meetings in English and Russian. Runs fully on device, no internet needed.",
            meta: "1600 MB"
        )
        .frame(width: 440)
        .padding(20)
    }
}

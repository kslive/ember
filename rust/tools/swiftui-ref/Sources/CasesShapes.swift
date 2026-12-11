import SwiftUI

// MARK: - shapes

struct ShapesFill: RefCase {
    static let name = "shapes_fill"
    static let category = "shapes"
    static let width: CGFloat = 400
    static let height: CGFloat = 90
    static let description = "Filled Rectangle, RoundedRectangle r11, continuous r14, Capsule 60x24, Circle 26, Ellipse 40x20"
    var body: some View {
        HStack(spacing: 12) {
            Rectangle().fill(Dk.accent).frame(width: 48, height: 48)
            RoundedRectangle(cornerRadius: 11).fill(Dk.accent).frame(width: 48, height: 48)
            RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Dk.accent).frame(width: 48, height: 48)
            Capsule().fill(Dk.accent).frame(width: 60, height: 24)
            Circle().fill(Dk.accent).frame(width: 26, height: 26)
            Ellipse().fill(Dk.accent).frame(width: 40, height: 20)
        }
        .padding(20)
    }
}

struct ShapesStroke: RefCase {
    static let name = "shapes_stroke"
    static let category = "shapes"
    static let width: CGFloat = 340
    static let height: CGFloat = 90
    static let description = "strokeBorder 1 (borderStrong), strokeBorder 1.5 accent, Capsule stroke 3 (centered on edge), dashed strokeBorder [4]"
    var body: some View {
        HStack(spacing: 12) {
            RoundedRectangle(cornerRadius: 11).strokeBorder(Dk.borderStrong, lineWidth: 1)
                .frame(width: 60, height: 40)
            RoundedRectangle(cornerRadius: 11).strokeBorder(Dk.accent, lineWidth: 1.5)
                .frame(width: 60, height: 40)
            Capsule().stroke(Dk.accent, lineWidth: 3)
                .frame(width: 60, height: 24)
            RoundedRectangle(cornerRadius: 11).strokeBorder(Dk.text2, style: StrokeStyle(lineWidth: 1, dash: [4]))
                .frame(width: 60, height: 40)
        }
        .padding(20)
    }
}

struct PathIcons: RefCase {
    static let name = "path_icons"
    static let category = "shapes"
    static let width: CGFloat = 200
    static let height: CGFloat = 100
    static let description = "EmberIcon (Canvas) mic, waves, search, sparkle at size 24 and 16, lineWidth 1.8, text color"
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                EmberIcon(.mic, size: 24)
                EmberIcon(.waves, size: 24)
                EmberIcon(.search, size: 24)
                EmberIcon(.sparkle, size: 24)
            }
            HStack(spacing: 12) {
                EmberIcon(.mic, size: 16)
                EmberIcon(.waves, size: 16)
                EmberIcon(.search, size: 16)
                EmberIcon(.sparkle, size: 16)
            }
        }
        .padding(20)
    }
}

struct ShapeTrim: RefCase {
    static let name = "shape_trim"
    static let category = "shapes"
    static let width: CGFloat = 140
    static let height: CGFloat = 80
    static let description = "Spinner arc: Circle().trim(from: 0, to: 0.7).stroke(accent, lineWidth: 2) at 20x20, and 40x40 lineWidth 3"
    var body: some View {
        HStack(spacing: 20) {
            Circle().trim(from: 0, to: 0.7).stroke(Dk.accent, lineWidth: 2)
                .frame(width: 20, height: 20)
            Circle().trim(from: 0, to: 0.7).stroke(Dk.accent, lineWidth: 3)
                .frame(width: 40, height: 40)
        }
        .padding(20)
    }
}

// MARK: - paint

struct GradientLinear: RefCase {
    static let name = "gradient_linear"
    static let category = "paint"
    static let width: CGFloat = 340
    static let height: CGFloat = 130
    static let description = "Progress bar LinearGradient #FDBA74 -> #EA580C (h4, w300, r2); 3 SummarySkeleton bars with ShimmerSweep frozen at phase 0.5"
    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            RoundedRectangle(cornerRadius: 2)
                .fill(LinearGradient(colors: [rgb(0xFDBA74), rgb(0xEA580C)], startPoint: .leading, endPoint: .trailing))
                .frame(width: 300, height: 4)
            VStack(alignment: .leading, spacing: 13) {
                GeometryReader { geo in
                    RoundedRectangle(cornerRadius: 5).frame(width: geo.size.width * 1.0, height: 10)
                }
                .frame(height: 10)
                GeometryReader { geo in
                    RoundedRectangle(cornerRadius: 5).frame(width: geo.size.width * 0.93, height: 10)
                }
                .frame(height: 10)
                GeometryReader { geo in
                    RoundedRectangle(cornerRadius: 5).frame(width: geo.size.width * 0.58, height: 10)
                }
                .frame(height: 10)
            }
            .foregroundStyle(Dk.surface)
            .modifier(ShimmerSweepStatic(phase: 0.5))
            .frame(width: 300)
        }
        .padding(20)
    }
}

struct GradientRadial: RefCase {
    static let name = "gradient_radial"
    static let category = "paint"
    static let width: CGFloat = 160
    static let height: CGFloat = 170
    static let description = "Onboarding logo (OnboardingView.swift:149-154): RadialGradient center (0.36, 0.30) r1..64, accent .4 shadow r18 y12, white mic icon"
    var body: some View {
        RoundedRectangle(cornerRadius: 18)
            .fill(RadialGradient(colors: [rgb(0xFDBA74), rgb(0xF97316), rgb(0xEA580C)],
                                 center: .init(x: 0.36, y: 0.30), startRadius: 1, endRadius: 64))
            .frame(width: 60, height: 60)
            .shadow(color: Dk.accent.opacity(0.4), radius: 18, x: 0, y: 12)
            .overlay(EmberIcon(.mic, size: 30, lineWidth: 2, color: .white))
            .padding(50)
    }
}

struct GradientAngular: RefCase {
    static let name = "gradient_angular"
    static let category = "paint"
    static let width: CGFloat = 340
    static let height: CGFloat = 150
    static let description = "SageGlowButton (dark) frozen: rotation 0 / 45 deg x idle / hover"
    var body: some View {
        VStack(alignment: .leading, spacing: 30) {
            HStack(spacing: 30) {
                SageGlowButtonStatic(title: "Open in Sage", rotation: 0, hovering: false)
                SageGlowButtonStatic(title: "Open in Sage", rotation: 45, hovering: false)
            }
            HStack(spacing: 30) {
                SageGlowButtonStatic(title: "Open in Sage", rotation: 0, hovering: true)
                SageGlowButtonStatic(title: "Open in Sage", rotation: 45, hovering: true)
            }
        }
        .padding(30)
    }
}

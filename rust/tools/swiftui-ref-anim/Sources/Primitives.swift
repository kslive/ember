// Engine-level animation primitives (T27): plain SwiftUI, no Ember sources. Each isolates one behaviour the
// app screens rely on; mirrored by `prim_*` in rust/crates/ember-visual-diff/src/anim/scenarios.rs.
import SwiftUI

final class Sel: ObservableObject { @Published var i = 0 }

/// matchedGeometryEffect indicator in the background of differently sized buttons (Settings tab bar).
struct PrimMatched: View {
    @ObservedObject var m: Sel
    @Namespace private var ns
    var body: some View {
        HStack(spacing: 2) {
            ForEach(0 ..< 3, id: \.self) { i in
                Text(["A", "Bbbbbbbb", "Cccc"][i]).font(.system(size: 14)).foregroundStyle(Color.white)
                    .padding(.horizontal, 15).frame(height: 34)
                    .background {
                        if m.i == i {
                            RoundedRectangle(cornerRadius: 8).fill(Color(white: 0.3))
                                .matchedGeometryEffect(id: "ind", in: ns)
                        }
                    }
            }
        }
        .padding(4).background(Color(white: 0.12))
    }
}

/// Text colour and string changes under one explicit animation.
struct PrimText: View {
    @ObservedObject var m: Flag
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Общие").font(.system(size: 20, weight: .medium)).foregroundStyle(m.on ? Color(white: 0.45) : Color.white)
            Text(m.on ? "12:35" : "12:34").font(.system(size: 20, weight: .medium)).foregroundStyle(Color.white)
        }
        .padding(10)
    }
}

/// `.animation(_:value:)` attached OUTSIDE an if/else (AppShell dialogs) + a size change under `.animation`.
struct PrimConditional: View {
    @ObservedObject var m: Flag
    /// A @ViewBuilder conditional (like AppShell `dialogs`), not a `Group` (which would hand the
    /// modifiers to the inserted child).
    @ViewBuilder private var box: some View {
        if m.on {
            RoundedRectangle(cornerRadius: 6).fill(Color(red: 1, green: 0.5, blue: 0)).frame(width: 60, height: 40)
                .transition(.opacity.combined(with: .scale(scale: 0.5)))
        }
    }
    var body: some View {
        HStack(spacing: 20) {
            box
                .frame(width: 60, height: 40)
                .animation(.easeInOut(duration: 0.3), value: m.on)
            ForEach(0 ..< 3, id: \.self) { i in
                Capsule().fill(i == (m.on ? 1 : 0) ? Color(red: 1, green: 0.5, blue: 0) : Color(white: 0.5))
                    .frame(width: i == (m.on ? 1 : 0) ? 30 : 8, height: 8)
                    .animation(.easeInOut(duration: 0.3), value: m.on)
            }
            Circle().strokeBorder(Color.white, lineWidth: m.on ? 4 : 0).frame(width: 30, height: 30)
                .animation(.easeInOut(duration: 0.3), value: m.on)
        }
        .padding(10)
    }
}

@MainActor func primitiveScenarios() -> [Scenario] {
    let matched = Sel()
    let text = Flag(false)
    let cond = Flag(false)
    return [
        sc("prim_matched", 300, 60, duration: 0.8,
           [Step(at: 0, kind: .run("withAnimation(spring 0.35/0.85) i = 2") {
               withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) { matched.i = 2 }
           })]) {
            matched.i = 0
            return AnyView(PrimMatched(m: matched))
        },
        sc("prim_text", 160, 80, duration: 0.7,
           [Step(at: 0, kind: .run("withAnimation(linear 0.6) on") { withAnimation(.linear(duration: 0.6)) { text.on = true } })]) {
            text.on = false
            return AnyView(PrimText(m: text))
        },
        sc("prim_conditional", 300, 60, duration: 0.45,
           [Step(at: 0, kind: .run("on = true (implicit .animation)") { cond.on = true })]) {
            cond.on = false
            return AnyView(PrimConditional(m: cond))
        },
    ]
}

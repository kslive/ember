import CoreText
import Foundation
import SwiftUI

// MARK: - Probe layout

/// Holds the measuring closure; called once, from the first `sizeThatFits` of the probe container.
final class ProbeRecorder: @unchecked Sendable {
    let body: (LayoutSubviews) -> Void
    var done = false
    init(_ body: @escaping (LayoutSubviews) -> Void) { self.body = body }
}

/// Stack-orientation context the probe container advertises to its children (affects Spacer/Divider).
protocol ProbeOrientation { static var axis: Axis? { get } }
enum NoAxis: ProbeOrientation { static var axis: Axis? { nil } }
enum HAxis: ProbeOrientation { static var axis: Axis? { .horizontal } }
enum VAxis: ProbeOrientation { static var axis: Axis? { .vertical } }

struct Probe<O: ProbeOrientation>: Layout {
    let rec: ProbeRecorder

    static var layoutProperties: LayoutProperties {
        var p = LayoutProperties()
        p.stackOrientation = O.axis
        return p
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        record(subviews)
        return CGSize(width: 10, height: 10)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        record(subviews)
        for s in subviews { s.place(at: bounds.origin, proposal: .unspecified) }
    }

    private func record(_ subviews: Subviews) {
        guard !rec.done else { return }
        rec.done = true
        rec.body(subviews)
    }
}

/// Lays `content` out inside `Probe<O>` (rendered once offscreen) and hands its subviews to `measure`.
/// SwiftUI skips layout of containers with nothing drawable (e.g. stacks of only Spacers), so a 1x1 drawable
/// sentinel is appended as the LAST subview; measured indices of `content` are unaffected.
@MainActor func probe<O: ProbeOrientation, V: View>(_: O.Type, line: Int = #line, @ViewBuilder _ content: () -> V,
                                                    measure: @escaping (LayoutSubviews) -> Void) {
    let rec = ProbeRecorder(measure)
    let renderer = ImageRenderer(content: Probe<O>(rec: rec) {
        content()
        Color.black.frame(width: 1, height: 1)
    }
    .frame(width: 10, height: 10))
    // SwiftUI rounds Text/symbol sizes up to the pixel grid of the environment's displayScale; 2 = Retina,
    // which is what Ember runs at (scale 1 would report whole points only).
    renderer.scale = probeDisplayScale
    _ = renderer.cgImage
    if !rec.done { fatalError("probe layout was not run (Probe.swift:\(line))") }
}

// MARK: - JSON helpers

func num(_ v: CGFloat) -> Any {
    if v.isNaN { return "nan" }
    if v.isInfinite { return v > 0 ? "inf" : "-inf" }
    return Double(v)
}

func sizeJ(_ s: CGSize) -> [String: Any] { ["w": num(s.width), "h": num(s.height)] }

func propJ(_ p: ProposedViewSize) -> [String: Any] {
    ["w": p.width.map(num) ?? NSNull(), "h": p.height.map(num) ?? NSNull()]
}

/// size + alignment guides of `s` for proposal `p`.
func measure(_ s: LayoutSubview, _ p: ProposedViewSize) -> [String: Any] {
    let d = s.dimensions(in: p)
    return [
        "proposal": propJ(p),
        "size": sizeJ(s.sizeThatFits(p)),
        "firstTextBaseline": num(d[.firstTextBaseline]),
        "lastTextBaseline": num(d[.lastTextBaseline]),
        "centerY": num(d[VerticalAlignment.center])
    ]
}

func sizes(_ s: LayoutSubview, _ ps: [ProposedViewSize]) -> [[String: Any]] {
    ps.map { ["proposal": propJ($0), "size": sizeJ(s.sizeThatFits($0))] }
}

let inf = CGFloat.infinity
let probeDisplayScale: CGFloat = 2

// MARK: - sections

let geistFaces = EmberFonts.faces
let textSizes: [CGFloat] = [9.5, 10, 10.5, 11, 11.5, 12, 12.5, 13, 13.5, 14, 14.5, 15, 16.5, 17, 23, 26, 28, 32, 36]
let textStrings = ["Hg", "Ёжик съел", "The quick brown fox"]

@MainActor func probeText() -> [String: Any] {
    // single line: face x size x string
    struct Item { let face: String; let size: CGFloat; let string: String }
    var items: [Item] = []
    for f in geistFaces { for z in textSizes { for s in textStrings { items.append(Item(face: f, size: z, string: s)) } } }
    var single: [[String: Any]] = []
    probe(NoAxis.self, {
        ForEach(items.indices, id: \.self) { i in
            Text(items[i].string).font(.custom(items[i].face, fixedSize: items[i].size))
        }
    }) { subs in
        let ps = [ProposedViewSize(width: nil, height: nil), .init(width: 0, height: nil),
                  .init(width: 100, height: nil), .init(width: inf, height: nil)]
        for (i, it) in items.enumerated() {
            single.append(["face": it.face, "fontSize": Double(it.size), "string": it.string,
                           "measurements": ps.map { measure(subs[i], $0) }])
        }
    }

    // multi-line paragraphs, Geist-Regular 13.5
    struct Para { let lang: String; let width: CGFloat; let lineSpacing: CGFloat; let lineLimit: Int?; let height: CGFloat? }
    var paras: [Para] = []
    for lang in ["ru", "en"] { for w in [120, 200, 300] as [CGFloat] { for ls in [0, 2, 3, 8] as [CGFloat] {
        for ll in [nil, 1, 2] as [Int?] { for h in [nil, 30, 50] as [CGFloat?] {
            paras.append(Para(lang: lang, width: w, lineSpacing: ls, lineLimit: ll, height: h))
        } }
    } } }
    var multi: [[String: Any]] = []
    probe(NoAxis.self, {
        ForEach(paras.indices, id: \.self) { i in
            Text(paras[i].lang == "ru" ? Copy.ru : Copy.en)
                .font(.custom("Geist-Regular", fixedSize: 13.5))
                .lineSpacing(paras[i].lineSpacing)
                .lineLimit(paras[i].lineLimit)
        }
    }) { subs in
        for (i, p) in paras.enumerated() {
            var m = measure(subs[i], ProposedViewSize(width: p.width, height: p.height))
            m["lang"] = p.lang
            m["face"] = "Geist-Regular"
            m["fontSize"] = 13.5
            m["lineSpacing"] = Double(p.lineSpacing)
            m["lineLimit"] = p.lineLimit.map { $0 as Any } ?? NSNull()
            multi.append(m)
        }
    }

    // tracking
    struct Track { let face: String; let size: CGFloat; let tracking: CGFloat; let uppercase: Bool }
    var tracks: [Track] = []
    for t in [0, -0.46, 0.63, 1.2] as [CGFloat] {
        tracks.append(Track(face: "Geist-SemiBold", size: 23, tracking: t, uppercase: false))
        tracks.append(Track(face: "GeistMono-Regular", size: 10.5, tracking: t, uppercase: true))
    }
    var tracking: [[String: Any]] = []
    probe(NoAxis.self, {
        ForEach(tracks.indices, id: \.self) { i in
            Text("Sprint review").font(.custom(tracks[i].face, fixedSize: tracks[i].size))
                .tracking(tracks[i].tracking)
                .textCase(tracks[i].uppercase ? .uppercase : nil)
        }
    }) { subs in
        for (i, t) in tracks.enumerated() {
            var m = measure(subs[i], .unspecified)
            m["string"] = "Sprint review"
            m["face"] = t.face
            m["fontSize"] = Double(t.size)
            m["tracking"] = Double(t.tracking)
            m["uppercase"] = t.uppercase
            tracking.append(m)
        }
    }
    return ["single_line": single, "multi_line": multi, "tracking": tracking,
            "paragraphs": ["ru": Copy.ru, "en": Copy.en]]
}

/// CoreText metrics of each Geist face at 1pt (scale linearly), for deriving SwiftUI line heights.
func probeFontMetrics() -> [[String: Any]] {
    geistFaces.map { name in
        let f = CTFontCreateWithName(name as CFString, 1, nil)
        return [
            "face": name,
            "unitsPerEm": Int(CTFontGetUnitsPerEm(f)),
            "ascent": Double(CTFontGetAscent(f)),
            "descent": Double(CTFontGetDescent(f)),
            "leading": Double(CTFontGetLeading(f)),
            "capHeight": Double(CTFontGetCapHeight(f)),
            "xHeight": Double(CTFontGetXHeight(f))
        ]
    }
}

@MainActor func probeSpacing() -> [[String: Any]] {
    let names = ["Text(Geist 13)", "Text(Geist 23)", "Rectangle", "Circle", "Spacer", "Image(moon)", "Color",
                 "VStack{Text}", "HStack{Text}", "Text.padding(0)"]
    var out: [[String: Any]] = []
    probe(NoAxis.self, {
        Text("Ab").font(.custom("Geist-Regular", fixedSize: 13))
        Text("Ab").font(.custom("Geist-Regular", fixedSize: 23))
        Rectangle()
        Circle()
        Spacer()
        Image(systemName: "moon")
        Color.orange
        VStack { Text("Ab").font(.custom("Geist-Regular", fixedSize: 13)) }
        HStack { Text("Ab").font(.custom("Geist-Regular", fixedSize: 13)) }
        Text("Ab").font(.custom("Geist-Regular", fixedSize: 13)).padding(0)
    }) { subs in
        for i in names.indices {
            for j in names.indices {
                out.append([
                    "from": names[i], "to": names[j],
                    "horizontal": num(subs[i].spacing.distance(to: subs[j].spacing, along: .horizontal)),
                    "vertical": num(subs[i].spacing.distance(to: subs[j].spacing, along: .vertical))
                ])
            }
        }
    }
    return out
}

@MainActor func probePadding() -> [String: Any] {
    var out: [String: Any] = [:]
    probe(NoAxis.self, {
        Color.clear.frame(width: 10, height: 10)
        Color.clear.frame(width: 10, height: 10).padding()
        Color.clear.frame(width: 10, height: 10).padding(.top)
        Color.clear.frame(width: 10, height: 10).padding(.bottom)
        Color.clear.frame(width: 10, height: 10).padding(.leading)
        Color.clear.frame(width: 10, height: 10).padding(.trailing)
        Color.clear.frame(width: 10, height: 10).padding(.horizontal)
        Color.clear.frame(width: 10, height: 10).padding(.vertical)
        Text("Pad").font(.custom("Geist-Regular", fixedSize: 13))
        Text("Pad").font(.custom("Geist-Regular", fixedSize: 13)).padding()
    }) { subs in
        let s = subs.map { $0.sizeThatFits(.unspecified) }
        out["all"] = ["horizontal_each": num((s[1].width - 10) / 2), "vertical_each": num((s[1].height - 10) / 2),
                      "size": sizeJ(s[1])]
        out["top"] = num(s[2].height - 10)
        out["bottom"] = num(s[3].height - 10)
        out["leading"] = num(s[4].width - 10)
        out["trailing"] = num(s[5].width - 10)
        out["horizontal_each"] = num((s[6].width - 10) / 2)
        out["vertical_each"] = num((s[7].height - 10) / 2)
        out["text_plain"] = sizeJ(s[8])
        out["text_padded"] = sizeJ(s[9])
    }
    return out
}

@MainActor func probeSpacer() -> [String: Any] {
    let ps = [ProposedViewSize(width: 0, height: 0), .unspecified, .init(width: 100, height: 100)]
    func direct<O: ProbeOrientation>(_ o: O.Type) -> [String: Any] {
        var r: [String: Any] = [:]
        probe(o, {
            Spacer()
            Spacer(minLength: 0)
        }) { subs in
            r["Spacer()"] = sizes(subs[0], ps)
            r["Spacer(minLength: 0)"] = sizes(subs[1], ps)
        }
        return r
    }
    var stacks: [String: Any] = [:]
    probe(NoAxis.self, {
        HStack { Spacer() }
        HStack { Spacer(minLength: 0) }
        VStack { Spacer() }
        VStack { Spacer(minLength: 0) }
    }) { subs in
        stacks["HStack{Spacer()}"] = sizes(subs[0], ps)
        stacks["HStack{Spacer(minLength: 0)}"] = sizes(subs[1], ps)
        stacks["VStack{Spacer()}"] = sizes(subs[2], ps)
        stacks["VStack{Spacer(minLength: 0)}"] = sizes(subs[3], ps)
    }
    return ["direct_no_axis": direct(NoAxis.self), "direct_in_horizontal": direct(HAxis.self),
            "direct_in_vertical": direct(VAxis.self), "in_stacks": stacks]
}

@MainActor func probeDivider() -> [String: Any] {
    let ps = [ProposedViewSize.unspecified, .init(width: 100, height: 100)]
    var out: [String: Any] = [:]
    probe(HAxis.self, { Divider() }) { subs in out["direct_in_horizontal"] = sizes(subs[0], ps) }
    probe(VAxis.self, { Divider() }) { subs in out["direct_in_vertical"] = sizes(subs[0], ps) }
    probe(NoAxis.self, { Divider() }) { subs in out["direct_no_axis"] = sizes(subs[0], ps) }
    probe(NoAxis.self, {
        VStack { Divider() }
        HStack { Divider() }
    }) { subs in
        out["VStack{Divider()}"] = sizes(subs[0], ps)
        out["HStack{Divider()}"] = sizes(subs[1], ps)
    }
    return out
}

@MainActor func probeStacks() -> [String: Any] {
    let ps = [ProposedViewSize.unspecified, .init(width: 0, height: nil), .init(width: 300, height: nil),
              .init(width: inf, height: nil)]
    var out: [String: Any] = [:]
    probe(NoAxis.self, {
        HStack {
            Text("Left").font(.custom("Geist-Regular", fixedSize: 13))
            Spacer()
            Text("Right").font(.custom("Geist-Regular", fixedSize: 13))
        }
        VStack {
            Text("Top").font(.custom("Geist-Regular", fixedSize: 13))
            Text("Bottom").font(.custom("Geist-Regular", fixedSize: 13))
        }
        Text("Left").font(.custom("Geist-Regular", fixedSize: 13))
        Text("Right").font(.custom("Geist-Regular", fixedSize: 13))
        Text("Top").font(.custom("Geist-Regular", fixedSize: 13))
        Text("Bottom").font(.custom("Geist-Regular", fixedSize: 13))
    }) { subs in
        out["HStack{Text(Left); Spacer(); Text(Right)}"] = ps.map { measure(subs[0], $0) }
        out["VStack{Text(Top); Text(Bottom)}"] = ps.map { measure(subs[1], $0) }
        out["parts"] = ["Left": sizeJ(subs[2].sizeThatFits(.unspecified)),
                        "Right": sizeJ(subs[3].sizeThatFits(.unspecified)),
                        "Top": sizeJ(subs[4].sizeThatFits(.unspecified)),
                        "Bottom": sizeJ(subs[5].sizeThatFits(.unspecified))]
        out["font"] = "Geist-Regular 13"
    }
    return out
}

@MainActor func probeScrollView() -> [String: Any] {
    let ps = [ProposedViewSize.unspecified, .init(width: 200, height: 300), .init(width: 0, height: 0),
              .init(width: inf, height: inf)]
    var out: [String: Any] = [:]
    probe(NoAxis.self, {
        ScrollView {
            VStack { Rectangle().frame(width: 100, height: 400) }
        }
        LazyVStack {
            ForEach(0..<3, id: \.self) { _ in Rectangle().frame(width: 100, height: 40) }
        }
    }) { subs in
        out["ScrollView{VStack{Rectangle 100x400}}"] = sizes(subs[0], ps)
        out["LazyVStack{Rectangle 100x40 x3}"] = sizes(subs[1], ps)
    }
    return out
}

@MainActor func probeSymbols() -> [[String: Any]] {
    let specs: [(String, CGFloat, String)] = [
        ("waveform", 12, "semibold"), ("waveform.circle.fill", 12, "semibold"), ("arrow.clockwise", 12, "semibold"),
        ("sun.max", 12.5, "medium"), ("moon", 12.5, "medium"), ("laptopcomputer", 12.5, "medium")
    ]
    var out: [[String: Any]] = []
    probe(NoAxis.self, {
        ForEach(specs.indices, id: \.self) { i in
            Image(systemName: specs[i].0)
                .font(.system(size: specs[i].1, weight: specs[i].2 == "semibold" ? .semibold : .medium))
        }
    }) { subs in
        for (i, s) in specs.enumerated() {
            var m = measure(subs[i], .unspecified)
            m["symbol"] = s.0
            m["pointSize"] = Double(s.1)
            m["weight"] = s.2
            out.append(m)
        }
    }
    return out
}

func probeSprings() -> [[String: Any]] {
    let pairs: [(Double, Double)] = [(0.32, 0.7), (0.4, 0.85), (0.34, 0.82), (0.28, 0.7), (0.25, 0.72),
                                     (0.35, 0.85), (0.35, 0.8), (0.45, 0.85)]
    return pairs.map { response, damping in
        // Spring(response:dampingRatio:) is the Spring-struct spelling of Animation.spring(response:dampingFraction:).
        let spring = Spring(response: response, dampingRatio: damping)
        let values = (0...120).map { i -> Double in
            spring.value(target: 1.0, initialVelocity: 0.0, time: Double(i) / 60)
        }
        return [
            "response": response, "dampingFraction": damping,
            "settlingDuration": spring.settlingDuration, "duration": spring.duration,
            "stiffness": spring.stiffness, "damping": spring.damping, "mass": spring.mass,
            "bounce": spring.bounce,
            "time_step": 1.0 / 60, "values": values
        ]
    }
}

func probeCurves() -> [String: Any] {
    let xs = (0...20).map { Double($0) * 0.05 }
    let curves: [(String, UnitCurve)] = [("easeIn", .easeIn), ("easeOut", .easeOut), ("easeInOut", .easeInOut),
                                         ("linear", .linear)]
    var out: [String: Any] = ["x": xs]
    for (n, c) in curves { out[n] = xs.map { c.value(at: $0) } }
    return out
}

func probeAnimations() -> [String: Any] {
    [
        "default": String(describing: Animation.default),
        "spring()": String(describing: Animation.spring()),
        "smooth": String(describing: Animation.smooth),
        "easeInOut": String(describing: Animation.easeInOut),
        "easeInOut(duration: 0.3)": String(describing: Animation.easeInOut(duration: 0.3)),
        "spring(response: 0.32, dampingFraction: 0.7)": String(describing: Animation.spring(response: 0.32, dampingFraction: 0.7))
    ]
}

@MainActor func runProbe(out: String) throws {
    let url = URL(fileURLWithPath: out)
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    let json: [String: Any] = [
        "displayScale": Double(probeDisplayScale),
        "text": probeText(),
        "font_metrics": probeFontMetrics(),
        "spacing": probeSpacing(),
        "padding_default": probePadding(),
        "spacer": probeSpacer(),
        "divider": probeDivider(),
        "stacks": probeStacks(),
        "scrollview": probeScrollView(),
        "symbols": probeSymbols(),
        "springs": probeSprings(),
        "curves": probeCurves(),
        "animations": probeAnimations()
    ]
    try writeJSON(json, to: url)
    print("wrote \(url.path)")
}

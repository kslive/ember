import SwiftUI

// MARK: - layout

struct VStackDefaultSpacing: RefCase {
    static let name = "vstack_default_spacing"
    static let category = "layout"
    static let width: CGFloat = 200
    static let height: CGFloat = 140
    static let description = "VStack (default spacing, center alignment) of two rectangles and a Geist-Regular 13 text"
    var body: some View {
        VStack {
            Rectangle().fill(Dk.accent).frame(width: 40, height: 20)
            Rectangle().fill(Dk.text2).frame(width: 60, height: 20)
            Text("Text").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
        }
        .padding(20)
    }
}

struct HStackDefaultSpacing: RefCase {
    static let name = "hstack_default_spacing"
    static let category = "layout"
    static let width: CGFloat = 240
    static let height: CGFloat = 80
    static let description = "HStack (default spacing, center alignment): rectangle, two texts, circle"
    var body: some View {
        HStack {
            Rectangle().fill(Dk.accent).frame(width: 20, height: 20)
            Text("Ab").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
            Text("Cd").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
            Circle().fill(Dk.text2).frame(width: 16, height: 16)
        }
        .padding(20)
    }
}

struct VStackTextText: RefCase {
    static let name = "vstack_text_text"
    static let category = "layout"
    static let width: CGFloat = 240
    static let height: CGFloat = 100
    static let description = "VStack(alignment: .leading) default spacing between SemiBold 16.5 title and Regular 13.5 body"
    var body: some View {
        VStack(alignment: .leading) {
            Text("Заголовок").font(.custom("Geist-SemiBold", fixedSize: 16.5)).foregroundStyle(Dk.text)
            Text("Body text").font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text2)
        }
        .padding(20)
    }
}

struct HStackSpacer: RefCase {
    static let name = "hstack_spacer"
    static let category = "layout"
    static let width: CGFloat = 340
    static let height: CGFloat = 80
    static let description = "HStack { Text; Spacer(); Text } in a 300pt frame (surface background shows the frame)"
    var body: some View {
        HStack {
            Text("Left").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
            Spacer()
            Text("Right").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
        }
        .frame(width: 300)
        .background(Dk.surface)
        .padding(20)
    }
}

struct HStackFlex: RefCase {
    static let name = "hstack_flex"
    static let category = "layout"
    static let width: CGFloat = 300
    static let height: CGFloat = 80
    static let description = "HStack(spacing: 0) of flexible Color, Color capped at maxWidth 50, and a lineLimit(1) text in 260x24"
    var body: some View {
        HStack(spacing: 0) {
            Dk.accent
            Dk.text2.frame(maxWidth: 50)
            Text(Copy.sentence).font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text).lineLimit(1)
        }
        .frame(width: 260, height: 24)
        .padding(20)
    }
}

struct HStackPriority: RefCase {
    static let name = "hstack_priority"
    static let category = "layout"
    static let width: CGFloat = 280
    static let height: CGFloat = 80
    static let description = "HStack of two long lineLimit(1) texts in width 240; the second has layoutPriority(1)"
    var body: some View {
        HStack {
            Text(Copy.longA).font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text).lineLimit(1)
            Text(Copy.longB).font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text2).lineLimit(1)
                .layoutPriority(1)
        }
        .frame(width: 240)
        .background(Dk.surface)
        .padding(20)
    }
}

struct FrameAlignments: RefCase {
    static let name = "frame_alignments"
    static let category = "layout"
    static let width: CGFloat = 460
    static let height: CGFloat = 100
    static let description = "Three 120x60 bordered frames holding a 20x20 square at .topLeading / .center / .bottomTrailing"
    var body: some View {
        HStack(spacing: 16) {
            Rectangle().fill(Dk.accent).frame(width: 20, height: 20)
                .frame(width: 120, height: 60, alignment: .topLeading)
                .border(Dk.text3, width: 1)
            Rectangle().fill(Dk.accent).frame(width: 20, height: 20)
                .frame(width: 120, height: 60, alignment: .center)
                .border(Dk.text3, width: 1)
            Rectangle().fill(Dk.accent).frame(width: 20, height: 20)
                .frame(width: 120, height: 60, alignment: .bottomTrailing)
                .border(Dk.text3, width: 1)
        }
        .padding(20)
    }
}

struct FrameFlexible: RefCase {
    static let name = "frame_flexible"
    static let category = "layout"
    static let width: CGFloat = 340
    static let height: CGFloat = 140
    static let description = "Flexible frames in width 300: maxWidth .infinity leading, min 50/max 200, maxWidth .infinity trailing"
    var body: some View {
        VStack {
            Text("Leading").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Dk.surface)
            Text("Min 50 max 200").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
                .frame(minWidth: 50, maxWidth: 200)
                .background(Dk.surface2)
            Text("Trailing").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
                .frame(maxWidth: .infinity, alignment: .trailing)
        }
        .frame(width: 300)
        .padding(20)
    }
}

struct PaddingDefault: RefCase {
    static let name = "padding_default"
    static let category = "layout"
    static let width: CGFloat = 260
    static let height: CGFloat = 100
    static let description = "Default .padding() around a 40x20 rectangle (surface bg) and around a text (1pt border)"
    var body: some View {
        HStack(alignment: .top, spacing: 20) {
            Rectangle().fill(Dk.accent).frame(width: 40, height: 20)
                .padding()
                .background(Dk.surface)
            Text("Pad").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
                .padding()
                .border(Dk.text3, width: 1)
        }
        .padding(20)
    }
}

struct FixedSizeVertical: RefCase {
    static let name = "fixed_size_vertical"
    static let category = "layout"
    static let width: CGFloat = 480
    static let height: CGFloat = 200
    static let description = "3-sentence paragraph in 200x40: plain (truncated) vs .fixedSize(horizontal:false, vertical:true) in a VStack (overflows)"
    var body: some View {
        HStack(alignment: .top, spacing: 20) {
            Text(Copy.threeSentences).font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
                .frame(width: 200, height: 40)
                .background(Dk.surface)
            VStack {
                Text(Copy.threeSentences).font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(width: 200, height: 40)
            .background(Dk.surface)
        }
        .padding(20)
    }
}

struct ZStackOverlayAlignment: RefCase {
    static let name = "zstack_overlay_alignment"
    static let category = "layout"
    static let width: CGFloat = 420
    static let height: CGFloat = 120
    static let description = "ZStack(alignment: .bottom); .overlay(alignment: .top) 1pt line; .background(alignment: .leading) bar"
    var body: some View {
        HStack(alignment: .top, spacing: 24) {
            ZStack(alignment: .bottom) {
                Rectangle().fill(Dk.surface2).frame(width: 100, height: 80)
                Rectangle().fill(Dk.accent).frame(width: 40, height: 20)
            }
            Rectangle().fill(Dk.surface2).frame(width: 100, height: 80)
                .overlay(alignment: .top) {
                    Rectangle().fill(Dk.accent).frame(height: 1)
                }
            Text("Label").font(.custom("Geist-Regular", fixedSize: 13)).foregroundStyle(Dk.text)
                .frame(width: 100, height: 80)
                .background(alignment: .leading) {
                    Rectangle().fill(Dk.accent).frame(width: 4, height: 40)
                }
        }
        .padding(20)
    }
}

struct FirstTextBaseline: RefCase {
    static let name = "first_text_baseline"
    static let category = "layout"
    static let width: CGFloat = 280
    static let height: CGFloat = 100
    static let description = "HStack(alignment: .firstTextBaseline, spacing: 8): mono 10 time, two-line SemiBold 13 title (width 160), 2x16 bar"
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text("14:05").font(.custom("GeistMono-Regular", fixedSize: 10)).foregroundStyle(Dk.text3)
            Text("Планёрка по спринту и обзор задач").font(.custom("Geist-SemiBold", fixedSize: 13)).foregroundStyle(Dk.text)
                .frame(width: 160, alignment: .leading)
            Rectangle().fill(Dk.accent).frame(width: 2, height: 16)
        }
        .padding(20)
    }
}

struct HStackTopAlignment: RefCase {
    static let name = "hstack_top_alignment"
    static let category = "layout"
    static let width: CGFloat = 400
    static let height: CGFloat = 200
    static let description = "Transcript-row layout: HStack(alignment: .top, spacing: 6) mono 12 time (.padding(.top, 2)), Regular 14.5 lineSpacing 8 width 260, Spacer(minLength: 0)"
    var body: some View {
        HStack(alignment: .top, spacing: 6) {
            Text("00:12").font(.custom("GeistMono-Regular", fixedSize: 12)).foregroundStyle(Dk.text3)
                .padding(.top, 2)
            Text(Copy.en).font(.custom("Geist-Regular", fixedSize: 14.5)).foregroundStyle(Dk.text)
                .lineSpacing(8)
                .frame(width: 260, alignment: .leading)
            Spacer(minLength: 0)
        }
        .frame(width: 360)
        .padding(20)
    }
}

struct GeometryReaderBars: RefCase {
    static let name = "geometry_reader_bars"
    static let category = "layout"
    static let width: CGFloat = 340
    static let height: CGFloat = 160
    static let description = "SummarySkeleton head: GeometryReader bar at 52% width (h19, r9.5) + 86pt RoundedRectangle(11), spacing 13, surface fill"
    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            GeometryReader { geo in
                RoundedRectangle(cornerRadius: 9.5)
                    .frame(width: geo.size.width * 0.52, height: 19)
            }
            .frame(height: 19)
            RoundedRectangle(cornerRadius: 11)
                .frame(height: 86)
        }
        .foregroundStyle(Dk.surface)
        .frame(width: 300)
        .padding(20)
    }
}

struct OffsetPosition: RefCase {
    static let name = "offset_position"
    static let category = "layout"
    static let width: CGFloat = 260
    static let height: CGFloat = 100
    static let description = ".offset(x: 10, y: 5) inside a topLeading ZStack; .position(x: 50, y: 30) inside a 100x60 frame"
    var body: some View {
        HStack(alignment: .top, spacing: 30) {
            ZStack(alignment: .topLeading) {
                Rectangle().fill(Dk.surface2).frame(width: 60, height: 40)
                Rectangle().fill(Dk.accent).frame(width: 30, height: 20)
                    .offset(x: 10, y: 5)
            }
            Rectangle().fill(Dk.accent).frame(width: 20, height: 20)
                .position(x: 50, y: 30)
                .frame(width: 100, height: 60)
                .background(Dk.surface2)
        }
        .padding(20)
    }
}

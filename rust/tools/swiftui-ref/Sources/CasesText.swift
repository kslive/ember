import SwiftUI

// MARK: - text

struct TextFaces: RefCase {
    static let name = "text_faces"
    static let category = "text"
    static let width: CGFloat = 400
    static let height: CGFloat = 220
    static let description = "All 7 Geist faces, Latin + Cyrillic, VStack(alignment: .leading, spacing: 4)"
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Ember Ёж").font(.custom("Geist-Light", fixedSize: 36)).foregroundStyle(Dk.text)
            Text("Regular 13.5 — Обычный текст").font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text)
            Text("Medium 14 — Средний").font(.custom("Geist-Medium", fixedSize: 14)).foregroundStyle(Dk.text)
            Text("SemiBold 23 — Жирный").font(.custom("Geist-SemiBold", fixedSize: 23)).foregroundStyle(Dk.text)
            Text("Bold 15 — Полужирный").font(.custom("Geist-Bold", fixedSize: 15)).foregroundStyle(Dk.text)
            Text("12 ДЕК · 14:05 · Mono").font(.custom("GeistMono-Regular", fixedSize: 12)).foregroundStyle(Dk.text3)
            Text("LIVE · ЭФИР").font(.custom("GeistMono-Medium", fixedSize: 10)).foregroundStyle(Dk.accent)
        }
        .padding(20)
    }
}

struct TextWrapRu: RefCase {
    static let name = "text_wrap_ru"
    static let category = "text"
    static let width: CGFloat = 340
    static let height: CGFloat = 160
    static let description = "Russian paragraph, Geist-Regular 13.5, lineSpacing(3), width 300"
    var body: some View {
        Text(Copy.ru).font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text2)
            .lineSpacing(3)
            .frame(width: 300, alignment: .leading)
            .padding(20)
    }
}

struct TextWrapEn: RefCase {
    static let name = "text_wrap_en"
    static let category = "text"
    static let width: CGFloat = 300
    static let height: CGFloat = 260
    static let description = "English paragraph, Geist-Regular 15, lineSpacing(9), width 260"
    var body: some View {
        Text(Copy.en).font(.custom("Geist-Regular", fixedSize: 15)).foregroundStyle(Dk.text)
            .lineSpacing(9)
            .frame(width: 260, alignment: .leading)
            .padding(20)
    }
}

struct TextTruncateTail: RefCase {
    static let name = "text_truncate_tail"
    static let category = "text"
    static let width: CGFloat = 220
    static let height: CGFloat = 120
    static let description = "Tail truncation: lineLimit(1) and lineLimit(2) in width 160, Geist-Regular 13.5"
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(Copy.en).font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text)
                .lineLimit(1)
                .frame(width: 160, alignment: .leading)
                .background(Dk.surface)
            Text(Copy.en).font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text)
                .lineLimit(2)
                .frame(width: 160, alignment: .leading)
                .background(Dk.surface)
        }
        .padding(20)
    }
}

struct TextTruncateMiddle: RefCase {
    static let name = "text_truncate_middle"
    static let category = "text"
    static let width: CGFloat = 260
    static let height: CGFloat = 60
    static let description = "Path in GeistMono-Regular 12, lineLimit(1), truncationMode(.middle), width 220"
    var body: some View {
        Text("/Users/someone/Library/Application Support/Ember/recordings")
            .font(.custom("GeistMono-Regular", fixedSize: 12)).foregroundStyle(Dk.text2)
            .lineLimit(1)
            .truncationMode(.middle)
            .frame(width: 220, alignment: .leading)
            .padding(20)
    }
}

struct TextTracking: RefCase {
    static let name = "text_tracking"
    static let category = "text"
    static let width: CGFloat = 260
    static let height: CGFloat = 120
    static let description = "tracking: SemiBold 23 -0.46; GeistMono-Medium 10 +1.2; GeistMono-Regular 10.5 +1.05 uppercased"
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Sprint review").font(.custom("Geist-SemiBold", fixedSize: 23)).foregroundStyle(Dk.text)
                .tracking(-0.46)
            Text("LIVE").font(.custom("GeistMono-Medium", fixedSize: 10)).foregroundStyle(Dk.accent)
                .tracking(1.2)
            Text("сегодня").font(.custom("GeistMono-Regular", fixedSize: 10.5)).foregroundStyle(Dk.text3)
                .tracking(1.05)
                .textCase(.uppercase)
        }
        .padding(20)
    }
}

struct TextCenterMultiline: RefCase {
    static let name = "text_center_multiline"
    static let category = "text"
    static let width: CGFloat = 340
    static let height: CGFloat = 120
    static let description = "Onboarding subtitle style: Geist-Regular 15, lineSpacing 3, multilineTextAlignment(.center), frame(maxWidth: 300)"
    var body: some View {
        Text("Ember records and summarizes your meetings. Всё остаётся на вашем Mac.")
            .font(.custom("Geist-Regular", fixedSize: 15)).foregroundStyle(Dk.text2)
            .lineSpacing(3)
            .multilineTextAlignment(.center)
            .frame(maxWidth: 300)
            .padding(20)
    }
}

struct TextMarkdown: RefCase {
    static let name = "text_markdown"
    static let category = "text"
    static let width: CGFloat = 340
    static let height: CGFloat = 80
    static let description = "Inline markdown AttributedString (bold, italic, code, link, strike), Geist-Regular 13.5, width 300"
    var body: some View {
        Text(try! AttributedString(
            markdown: "Plain **bold** and *italic* and `code` and [link](https://x.y) ~~strike~~",
            options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
            .font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text)
            .frame(width: 300, alignment: .leading)
            .padding(20)
    }
}

struct TextItalicModifier: RefCase {
    static let name = "text_italic_modifier"
    static let category = "text"
    static let width: CGFloat = 340
    static let height: CGFloat = 80
    static let description = "Geist-Regular 13.5 upright vs .italic() (Geist has no italic face)"
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Upright — прямой текст").font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text)
            Text("Italic — курсивный текст").font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text)
                .italic()
        }
        .padding(20)
    }
}

struct TextHeightLimited: RefCase {
    static let name = "text_height_limited"
    static let category = "text"
    static let width: CGFloat = 240
    static let height: CGFloat = 90
    static let description = "Long paragraph (Geist-Regular 13.5) in .frame(width: 200, height: 50): truncated to the lines that fit"
    var body: some View {
        Text(Copy.en).font(.custom("Geist-Regular", fixedSize: 13.5)).foregroundStyle(Dk.text)
            .frame(width: 200, height: 50)
            .background(Dk.surface)
            .padding(20)
    }
}

struct TextConcat: RefCase {
    static let name = "text_concat"
    static let category = "text"
    static let width: CGFloat = 240
    static let height: CGFloat = 60
    static let description = "Text + Text: mono 12, SemiBold 14 accent, Regular 13 — mixed fonts on one baseline"
    var body: some View {
        (Text("A ").font(.custom("GeistMono-Regular", fixedSize: 12))
            + Text("bold").font(.custom("Geist-SemiBold", fixedSize: 14)).foregroundColor(Dk.accent)
            + Text(" end").font(.custom("Geist-Regular", fixedSize: 13)))
            .foregroundStyle(Dk.text)
            .padding(20)
    }
}

struct TextEmojiFlags: RefCase {
    static let name = "text_emoji_flags"
    static let category = "text"
    static let width: CGFloat = 240
    static let height: CGFloat = 140
    static let description = "Language rows: flag emoji in .system(size: 22) + Geist-Regular 14 names; CJK fallback"
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text("🇬🇧").font(.system(size: 22))
                Text("English").font(.custom("Geist-Regular", fixedSize: 14)).foregroundStyle(Dk.text)
            }
            HStack(spacing: 8) {
                Text("🇷🇺").font(.system(size: 22))
                Text("Русский").font(.custom("Geist-Regular", fixedSize: 14)).foregroundStyle(Dk.text)
            }
            HStack(spacing: 8) {
                Text("🇨🇳").font(.system(size: 22))
                Text("简体中文").font(.custom("Geist-Regular", fixedSize: 14)).foregroundStyle(Dk.text)
            }
        }
        .padding(20)
    }
}

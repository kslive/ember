import SwiftUI

/// One gallery case. The renderer wraps `Self()` exactly as
/// `Self().frame(width: width, height: height, alignment: .topLeading).background(<bg>)
///  .environment(\.colorScheme, scheme)` with bg = #0E0E10 (dark) / #FAF9F7 (light).
protocol RefCase: View {
    static var name: String { get }
    static var category: String { get }
    static var scheme: ColorScheme { get }
    static var width: CGFloat { get }
    static var height: CGFloat { get }
    static var description: String { get }
    init()
}

extension RefCase {
    static var scheme: ColorScheme { .dark }
}

/// Every case, in manifest order. Names are the contract with the Rust side.
let allCases: [any RefCase.Type] = [
    // layout
    VStackDefaultSpacing.self, HStackDefaultSpacing.self, VStackTextText.self, HStackSpacer.self,
    HStackFlex.self, HStackPriority.self, FrameAlignments.self, FrameFlexible.self, PaddingDefault.self,
    FixedSizeVertical.self, ZStackOverlayAlignment.self, FirstTextBaseline.self, HStackTopAlignment.self,
    GeometryReaderBars.self, OffsetPosition.self,
    // text
    TextFaces.self, TextWrapRu.self, TextWrapEn.self, TextTruncateTail.self, TextTruncateMiddle.self,
    TextTracking.self, TextCenterMultiline.self, TextMarkdown.self, TextItalicModifier.self,
    TextHeightLimited.self, TextConcat.self, TextEmojiFlags.self,
    // shapes
    ShapesFill.self, ShapesStroke.self, PathIcons.self, ShapeTrim.self,
    // paint
    GradientLinear.self, GradientRadial.self, GradientAngular.self,
    // effects
    ShadowCard.self, ShadowSweep.self, ShadowSweepLight.self, ShadowDialog.self, ShadowContent.self,
    Blur.self, OpacityClipMask.self, Transforms.self,
    // symbols
    SFSymbols.self,
    // components
    ToggleOn.self, ToggleOff.self, CardLight.self, ModelCardReady.self
] + designCases

/// Shared copy used by several cases (fixed strings, no dates).
enum Copy {
    /// 3 sentences, used by fixed_size_vertical.
    static let threeSentences = "Ember records meetings locally. It transcribes speech on device. Summaries stay private on your Mac."
    /// ~200 characters of Russian.
    static let ru = "Съешь же ещё этих мягких французских булок, да выпей чаю. Ember записывает встречи локально, расшифровывает речь прямо на устройстве и готовит краткое содержание без облака."
    /// ~200 characters of English.
    static let en = "The quick brown fox jumps over the lazy dog. Ember records meetings locally, transcribes speech on device and writes a private summary without sending audio to the cloud."
    static let longA = "Alpha bravo charlie delta echo"
    static let longB = "Foxtrot golf hotel india juliet"
    static let sentence = "The quick brown fox jumps over the lazy dog"
}

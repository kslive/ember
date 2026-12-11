# swiftui-ref

SwiftUI ground truth for `ember-ui`: real SwiftUI rendered **offscreen** with `ImageRenderer`
(no `NSApplication.run`, no windows). Builds with Command Line Tools only.

## Build

```sh
bash rust/tools/swiftui-ref/build.sh          # -> rust/target/UIEngine/swiftui-ref/swiftui-ref
OUT=/some/dir bash rust/tools/swiftui-ref/build.sh
```

Fonts: the 7 Geist TTFs from `rust/resources/fonts` (located via the source path baked in at build
time; override with `EMBER_FONTS=<dir>`) are registered with `CTFontManagerRegisterFontsForURL(.process)`;
the tool exits if any PostScript name does not resolve to its Geist face.

## Modes

`swiftui-ref render <outdir> [case-name-filter]`
- `<outdir>/<case>.png` per gallery case: scale 2, 8-bit sRGB RGBA PNG (opaque bg #0E0E10 dark / #FAF9F7 light).
  Each case `C` is rendered as `C().frame(width: W, height: H, alignment: .topLeading).background(bg)
  .environment(\.colorScheme, scheme)`.
- `<outdir>/manifest.json`: `[{name, category, scheme, width, height (points), description}]`.
- Cases live in `Sources/Cases*.swift` (one `struct` per case; the registry is `allCases` in `Cases.swift`);
  static copies of Ember components are in `Sources/Components.swift` and `Sources/EmberIcon.swift`.

`swiftui-ref probe <out.json>`
- Measures views through a custom `Layout` (`Sources/Probe.swift`) at displayScale 2 and writes pretty JSON with
  sections `text` (single_line, multi_line, tracking), `font_metrics`, `spacing`, `padding_default`, `spacer`,
  `divider`, `stacks`, `scrollview`, `symbols`, `springs`, `curves`, `animations`.
  Proposal/size components are numbers, `null` (unspecified) or `"inf"`.

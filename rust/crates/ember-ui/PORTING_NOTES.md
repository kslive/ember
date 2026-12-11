# ember-ui — porting notes (T10)

ember-ui is not a port of one Swift file; it re-implements the parts of SwiftUI that Ember 1.7.1
uses, on AppKit + Core Animation + Core Text. Ground truth = real SwiftUI on this Mac, measured by
`rust/tools/swiftui-ref` (offscreen `ImageRenderer` renders + a `Layout`-protocol probe), fixture
copy in `tests/fixtures/probe.json`.

## Inventory (what Ember 1.7.1 uses, `native/App` + `native/Modules`)

Views: VStack 74, HStack 74, ZStack 11, LazyVStack 3, Spacer 44, Text 152, RoundedRectangle 70,
Rectangle 39, Circle 25, Capsule 15, Path 8 (+ Canvas 1 = EmberIcon), Image(systemName:) 3, Button 36,
ForEach 27, Group 6, EmptyView 4, ScrollView 10, ScrollViewReader 2, GeometryReader 4,
ViewThatFits 1, Divider 3 (menus), TextField 4, SecureField 1, Picker(.menu) 1, Menu 2,
ProgressView 1, NSViewRepresentable 3 (window configurator, resize grip, web editor).
Modifiers (count): frame 166, padding 165, font 155, foregroundStyle 151, fill 50, background 50,
opacity 45, overlay 43, buttonStyle 40, clipShape 36, tracking 31, contentShape 31, strokeBorder 30,
animation 24, lineSpacing 22, textCase 16, fixedSize 16, lineLimit 15, transition 14, shadow 11,
onChange 9, spring 9, scaleEffect 5, rotationEffect 5, multilineTextAlignment 5, offset 4,
allowsHitTesting 4, disabled 4, popover 4, focused 2, matchedGeometryEffect 2, help 2, blur 2,
onKeyPress 1, onSubmit 1, onTapGesture(count: 2) 1, gesture(DragGesture) 2, contextMenu 1,
mask 1, textSelection 1, contentTransition(.opacity) 1, ignoresSafeArea 5, keyboardShortcut 7,
coordinateSpace 1, onPreferenceChange 1, layoutPriority 1, truncationMode 1, italic 1, task 3,
onReceive(Timer) 1. Animations: easeInOut / easeOut / easeIn / linear / spring(response,
dampingFraction) / repeatForever; never `.default`.

## Calibration (measured, see probe.json)

| Quantity | SwiftUI (macOS 26.5, scale 2) | ember-ui |
|---|---|---|
| HStack default spacing | 8 between any two views, 0 next to Spacer | `metrics::default_spacing` |
| VStack default spacing | Text→Text 0; Text(s)→Other 0.69·s+0.7; Other→Text(s) 0.395·s+0.7; Other→Other 8; Image(symbol)→Other 3; Other→Image 2; Text↔Image 0 | `metrics::vertical_pair_spacing` (edge sets propagate through stacks/padding(0)/frames) |
| `.padding()` | 16 every edge | `DEFAULT_PADDING` |
| `Spacer()` min | 8 along axis, 0 across, 8×8 outside stacks | `SPACER_DEFAULT_MIN` |
| Divider | 1 pt, 10 pt long when unspecified | `DIVIDER_THICKNESS` |
| Text line height | round(ascent) + round(descent) (+round(leading)) per line, whole points | `metrics::line_height` |
| First baseline | round(ascent) | `metrics::baseline_in_line` |
| Text width | rounded up to 0.5 pt, clamped to a finite width proposal (proposal 0 → 0) | `text::reported_size` |
| Wrapped line width | includes trailing whitespace of the wrapped line | `text::full_width` |
| Line breaking | TextKit standard strategy incl. `.pushOut` (no single orphan word on a paragraph's last line) | `text::push_out_orphans` |
| Height proposal | keeps only the lines that fit, last visible line truncated with "…" | `metrics::lines_fitting_height` |
| Tracking | applied after every glyph incl. the last | Core Text `kCTTrackingAttributeName` |
| `.italic()` on Geist | stays upright (no synthetic oblique) | `SYNTHETIC_ITALIC_SKEW = 0` |
| `Animation.default` | `DefaultAnimation()`; `.spring()` = response 0.5, damping 1.0 | `Animation::default()` = spring(0.55, 1.0) (unused by Ember) |
| ScrollView size | main axis = proposal (content when nil), cross = content | layout `Node::Scroll` |
| LazyVStack size | width = proposal, height = min(content, finite proposal) | layout lazy stacks |
| Shadow | `.shadow(radius: r)` ≈ `CALayer.shadowRadius = r` | `SHADOW_RADIUS_FACTOR` |

`cargo test -p ember-ui --test text_metrics` compares every probe text measurement (1820 cases).

## Rendering model

* Layout produces an `RNode` tree; pure layout containers are flattened (their children get absolute
  frames), effect modifiers (opacity, transforms, shadow, blur, clip, mask, transition, gestures,
  ids, matched geometry) become container layers. Identity = structural position (child index /
  ForEach id / `.id`) hashed down the tree.
* Content layers: solid rect/rounded-rect/capsule/circle fills and `strokeBorder` → plain `CALayer`
  (background/border/cornerRadius/cornerCurve, animatable); other shapes → `CAShapeLayer`; gradients →
  `CAGradientLayer` (axial/radial/conic) masked by the shape; Text and Canvas → a `drawInContext:`
  layer drawing Core Text lines / recorded Canvas ops; SF Symbols → rasterised `NSImage` tinted with
  the foreground.
* SwiftUI `.opacity` applies per element (`allowsGroupOpacity = false`) unless `.compositingGroup()`.
* Native AppKit views (text fields, web view, scroll views, pickers) are subviews of the host view.
  Content painted after a native view goes to the next "plane" (a layer-hosting sibling view above
  it); ancestor containers are mirrored (geometry, opacity, transform, clip — not shadow/blur) so
  dialogs and toasts draw above web views/scroll views like in SwiftUI.
* Shadows/blur live on standalone layers (AppKit backing layers ignore them, research §5.4).

## Deviations / open items

* `.matchedGeometryEffect` is implemented as a shared layer identity (frame animated between the two
  positions); SwiftUI also interpolates the size of non-matched siblings — identical for Ember's two
  uses (tab/segment indicator).
* Native views inside a scale transition do not scale (AppKit views cannot be transformed); they fade
  with their container. Affects only the rename dialog text field during its 0.18 s appear.

## Gallery status (2026-12-11, `ember-visual-diff run --area primitives`, refs from `rust/tools/swiftui-ref`)

42 / 47 primitive cases pass (fail threshold: >0.1 % of pixels beyond pixelmatch YIQ 0.1, AA-aware;
the ticket target ≤ 0.5 % holds for every layout/text case except the two below).
Report: `rust/target/UIEngine/gallery-report/index.html`. Layout probes: `cargo test -p ember-ui`
(text metrics 1818/1820, stack/spacer/divider/padding/scroll sizes).

Residuals (open):
* `text_markdown` 0.57 % — inline `code` font (SwiftUI's `.monospaced()` on a custom font) and link
  tint differ; spans otherwise identical.
* `text_emoji_flags` 0.82 % — colour emoji at `.system(size: 22)` rasterise slightly differently.
* `sf_symbols` 0.95 % — 1–3 px horizontal drift: SF Symbol size/baseline come from
  `NSImage.alignmentRect`, SwiftUI uses its own symbol metrics (probe `symbols` section has the
  ground truth to calibrate `native::symbol_metrics`).
* `opacity_clip_mask` 1.23 % — `.compositingGroup().opacity(.5)` still blends overlapping circles.
* `gradient_angular` 4.5 % — blurred conic stroke (SageGlowButton): CAGradientLayer conic + mask +
  CIGaussianBlur halo is weaker than SwiftUI's.
* Text monospaced wrap widths: 2/1820 probe cases differ by 0.5 pt (float accumulation).
* `.shadow` on non-composited containers: SwiftUI shadows each child separately (visible inner haze
  on dialogs/toasts); ember-ui shadows the composite (reported by DesignSystem).
* Measured rules worth knowing: Spacers are excluded from the stack's equal-share division (their
  minimum is reserved, they get the leftovers); stacks place children with the proposal they got
  during sizing (`placeSubviews(proposal:)`), not their bounds; TextKit push-out only rebalances
  two-line paragraphs whose orphan is < 25 % of the width; middle truncation keeps
  floor(kept/2) characters at the head.

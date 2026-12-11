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
| Line breaking | TextKit standard strategy incl. `.pushOut`: a two-line paragraph whose last line is one word of ≤ 10 UTF-16 units takes the previous line's last word if it fits and the new last line is < 5/3 × the new first line (incl. trailing space); longer paragraphs keep their orphan | `text::push_out_orphans` |
| Fallback fonts | CJK (PingFang) / emoji runs never grow the line box: height comes from the declared fonts | `text::compute` |
| Markdown `code` | `.monospaced()`: system → SF Mono same weight; custom family without mono face (Geist) → `userFixedPitchFont` (Menlo), Menlo-Bold when the face is heavier than Regular | `metrics::code_font` |
| Markdown link colour | no `.tint`: window host → `NSColor.linkColor`; `ImageRenderer` → default accent `systemBlue` (user accent ignored) | `Env::new` / `Env::new_snapshot` |
| Colour emoji placement | `sbix` image bottom on a half pixel: SwiftUI rounds down on screen, CG up | `text::bitmap_run_shifts` |
| Height proposal | keeps only the lines that fit, last visible line truncated with "…" | `metrics::lines_fitting_height` |
| Tracking | applied after every glyph incl. the last | Core Text `kCTTrackingAttributeName` |
| `.italic()` on Geist | stays upright (no synthetic oblique) | `SYNTHETIC_ITALIC_SKEW = 0` |
| `Animation.default` | `DefaultAnimation()`; `.spring()` = response 0.5, damping 1.0 | `Animation::default()` = spring(0.55, 1.0) (unused by Ember) |
| ScrollView size | main axis = proposal (content when nil), cross = content | layout `Node::Scroll` |
| LazyVStack size | width = proposal, height = min(content, finite proposal) | layout lazy stacks |
| Shadow | `.shadow(radius: r)` ≈ `CALayer.shadowRadius = r` | `SHADOW_RADIUS_FACTOR` |
| Corner style default | `RoundedRectangle(cornerRadius:)`, `Capsule()`, `.cornerRadius()`, `Path.addRoundedRect` → `.continuous` | `RoundedRectangle::new` / `Capsule::new` continuous, `.circular()` opt-out |
| Continuous corner curve | iOS 7 Bézier set, extent 1.528665·r; a short side compresses only its axis: extent e = L/r, edge controls 0.96+0.243046(e−1), 0.82+0.091571(e−1) (SwiftUI `path(in:)` dump) | `shape::add_continuous_rrect` |
| Path element order | rounded rects start at the trailing edge's middle, clockwise on screen (dash/trim phase) | `add_continuous_rrect`, `add_circular_rrect` |
| `strokeBorder` / `.inset(by:)` | rounded rect radius shrinks by the inset | `Shape::inset_path_in` |
| Gradient interpolation | premultiplied, gamma-encoded Display P3 (white@.95→green@.6 within 3/255) | `Gradient::color_at` / `sampled` (dense CA stops) |
| `AngularGradient` | true angles in points (CA conic sweeps unit space → stretched on non-square layers) | `render::conic_stops` |

`cargo test -p ember-ui --test text_metrics` compares every probe text measurement (1820 cases).

## Rendering model

* Layout produces an `RNode` tree; pure layout containers are flattened (their children get absolute
  frames), effect modifiers (opacity, transforms, shadow, blur, clip, mask, transition, gestures,
  ids, matched geometry) become container layers. Identity = structural position (child index /
  ForEach id / `.id`) hashed down the tree.
* Content layers: solid rect/rounded-rect/capsule/circle fills and `strokeBorder` → plain `CALayer`
  (background/border/cornerRadius/cornerCurve, animatable); other shapes → `CAShapeLayer`; gradients →
  `CAGradientLayer` (axial/radial/conic) masked by the shape; Text and Canvas → a `drawInContext:`
  layer drawing Core Text lines / recorded Canvas ops; SF Symbols → the `NSImage`'s CoreUI vector glyph
  (`CUINamedVectorGlyph`, private, guarded by `respondsToSelector`) drawn like SwiftUI: frame = glyph
  `contentBounds` (pixel-rounded), baseline `NSImage.alignmentRect.y` above the bottom, ink box at the
  rounded `alignmentRect` inset from the frame's top-left at sub-pixel precision (the `NSImage` itself
  snaps to whole pixels), hierarchical-preferred symbols (laptopcomputer, display) with SwiftUI's
  level opacities 1 / 0.5 / 0.25; tinted with the foreground. Fallback without the glyph: `NSImage`.
* SwiftUI `.opacity` applies per element (`allowsGroupOpacity = false`) unless `.compositingGroup()`.
* Native AppKit views (text fields, web view, scroll views, pickers) are subviews of the host view.
  Content painted after a native view goes to the next "plane" (a layer-hosting sibling view above
  it); ancestor containers are mirrored (geometry, opacity, transform, clip — not shadow/blur) so
  dialogs and toasts draw above web views/scroll views like in SwiftUI.
* Shadows/blur live on standalone layers (AppKit backing layers ignore them, research §5.4).
* `.shadow` on a non-composited container is drawn per display-list item like SwiftUI
  (`render::distribute_shadows`, after layout): the shadow moves onto every leaf / group-forming
  item, clips between the scope and the items become content-only clips (`RNode::content_clip`,
  the item's shadow stays unclipped), container opacity moves onto the items, which then fade
  shadow + content as a group (SwiftUI never shows a shadow through translucent content), and the
  offset/radius are corrected for transforms in between. Scopes containing a nested shadow, a
  masked or blurred item (CA masks/filters a layer's own shadow) keep the composite shadow.
* `.stroke` with a gradient grows the gradient layer by half the line width (CA clipped the outer
  half of the stroke to the frame).

## Deviations / open items

* `.matchedGeometryEffect` is implemented as a shared layer identity (frame animated between the two
  positions); SwiftUI also interpolates the size of non-matched siblings — identical for Ember's two
  uses (tab/segment indicator).
* Native views inside a scale transition do not scale (AppKit views cannot be transformed); they fade
  with their container. Affects only the rename dialog text field during its 0.18 s appear.

## Gallery status (2026-12-11, T22 — `ember-visual-diff run`, all areas)

primitives 47/47, design 45/45, screens 101/103 pass at the strict threshold (>0.1 % of pixels
beyond pixelmatch YIQ 0.1). Layout probes: `cargo test -p ember-ui` (text metrics 1818/1820).

Residuals (open):
* `meeting_summary_skeleton_*` (0.29 % / 0.14 %): the reference captures SageGlowButton's
  `repeatForever` rotation mid-flight (glint on the right, no blurred halo); the Rust case renders
  the model state. Not an engine difference — the case needs a frozen animation on both sides.
* `shell_full_recording_toast_*_light` (0.39 %, passes the screen tolerance): the toast shadow in the
  reference falls upward inside the full shell render while `ds_toast_light` (component alone) matches.
* `text_markdown` 0.04 %, `text_emoji_flags` 0.06 % pass; the emoji residual is the bitmap resampling
  filter (SwiftUI's scaled `sbix` images are ≤ 4/255 softer), below the pixelmatch threshold.
* SF Symbols: `sf_symbols` passes (0.000 %); symbol frames, baselines and ink match SwiftUI's
  `Image(systemName:)` across 17 names × 7 font sizes/weights (scratch probe). Residual in
  `settings_general_*` segment rows (≤ 2 px) comes from the neighbouring Text frame height, not the symbol.
* Text monospaced wrap widths: 2/1820 probe cases differ by 0.5 pt (float accumulation).
* Nested shadows inside a shadow scope (`.shadow` inside `.shadow`) keep the composite outer shadow.
* Measured rules worth knowing: Spacers are excluded from the stack's equal-share division (their
  minimum is reserved, they get the leftovers); stacks place children with the proposal they got
  during sizing (`placeSubviews(proposal:)`), not their bounds; TextKit push-out: see the table
  (`Line breaking`); middle truncation keeps
  floor(kept/2) characters at the head.

## Behaviour (T22)

* Key equivalents (`.keyboard_shortcut`) match like `NSMenuItem`: exact modifiers, Shift only when
  implied by the character; on non-Latin layouts the key's US-QWERTY character (⌘R on "К").
* Natives created in a frame get `update` again after they join the window, so `.focused` set in the
  same update as the mount takes effect. `.opacity(0)` never hides a native view (alpha only).
* `.compositingGroup().opacity()` fades the group as one image (`allowsGroupOpacity` was never set:
  the mounted state started as "group").

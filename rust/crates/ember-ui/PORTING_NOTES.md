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
* Only explicit animations run (SwiftUI): every layer the reconciler creates (containers, content,
  mirrors, mask roots, clip/gradient `CAShapeLayer` masks, `drawInContext:` text/canvas layers)
  has a delegate answering `NSNull` for every action key, and `Reconciler::update` disables
  actions on whatever transaction it runs in — so live resize, plain `State::set` and the
  display pass (text redrawn after re-wrapping) never slide/fade. A pure re-layout keeps every
  layer (identity is structural, never size-dependent; masks are updated in place) and text
  cross-fades only when its content changed under an animation. Tests: `tests/render_identity.rs`,
  `ember-app/tests/resize_identity.rs` (real Home/Settings, 30 live-resize steps).
* Transactions: passes coalesce per run-loop turn, so when `State` changes made with and without
  `with_animation` meet in one turn, the pending pass renders first on its own (a timer tick never
  rides an unrelated animation); engine invalidations (press/hover) join either. `scrollTo` inside
  `with_animation` animates the scroll only, not the pass that lays out its target.
* The reconciler touches a layer only when its input changed: unchanged shape content (same
  description, appearance, hoisted clip), frames, sublayer lists and clip masks are skipped — each
  CALayer set dirties the layer for the commit. Path identity is a bit-exact hash, not `Debug` text.
* `.animation(a, value)` keeps its previous value per modifier level (node key + the modifier's rank
  counted from the OUTSIDE of the chain), like SwiftUI's per-modifier storage: chained
  `.animation(_, x).animation(_, y)` on one view (the shell: language + toast) must not share a slot,
  and the slot must not depend on the wrapped content (AppShell dialogs swap EmptyView ↔ a dialog:
  counting the content's depth moved the slot and the first change never animated). The top-level
  nodes a slot produced are remembered; when a value change drops one, the root `RNode`'s
  `removal_anims` gives its removal the modifier's animation (its parent sits outside the modifier).
  Test: `layout::tests::chained_animation_modifiers_track_values_separately`.
* macOS `PlainButtonStyle`: the label draws at opacity 0.75 while pressed, switched instantly.
* Conditional content identity: SwiftUI gives each `if`/`else` / `switch` branch its own identity
  (`_ConditionalContent`), so changing branch removes the old views and inserts the new ones (default
  `.opacity` transitions under an animation) — nothing morphs across branches. Positional identity
  alone made a Settings tab switch reuse the card layers at each index (titles cross-faded in place,
  heights morphed). Mark branches with `.branch(tag)` (identity only, no wrapper node, unlike `.id`):
  Settings tab content, shell routes, model card right control. An `if` without `else` is an
  `Option<View>`: `None` keeps its identity slot (EmptyView), so following siblings keep their identity.
  Test: `layout::tests::branches_have_distinct_identities`.
* Empty view lists: SwiftUI applies modifiers per list element, so modifiers on an `if` without `else`
  that is false (`.frame`, `.padding`, `.animation`, `.onAppear`) produce nothing. `View::is_empty` is
  true for `EmptyView`, any modified one and all-empty `Group`/`ForEach`; stacks skip such children (no
  slot, no spacing) and their `.animation(_:value:)` never animates the branch's insertion/removal in a
  stack (the list changes in the parent's transaction) — as `.overlay {}` content it does (AppShell
  dialogs). Probed in SwiftUI (T27 `prim_conditional`); test:
  `render_identity::conditional_in_stack_reserves_nothing_and_never_animates`.
* `LazyVStack` inside a `ScrollView` is lazy at layout time (SwiftUI): only rows within the visible
  rect ± one viewport are built (`RNode`s, lifecycle, layers) and measured for the render; the
  others keep their last measured extent in a per-host row-size cache (by row identity; across
  width changes too — live resize re-measures only visible rows), rows never measured past the
  window get the mean of the measured ones (SwiftUI's estimate). The host passes each mounted
  scroll view's visible rect into layout (`LayoutCx::scroll_windows`); scrolling within half a
  viewport of the built window's edge triggers a re-layout; `ScrollProxy.scroll_to` finds unbuilt
  rows by their `.id` slot. Snapshots (no cache) measure every row.

## Deviations / open items

* `.matchedGeometryEffect` is implemented as a shared layer identity — the effect's content is keyed
  off the shared id too, so the element (origin and size) animates between the two positions, from
  explicit old geometry when it changes parent. A move to another view is SwiftUI's fade pair: a
  copy of the source (mounted from its last render tree) stays at the source's z-order fading out,
  the element fades in at the destination, both on the same frame animation, so labels it passes
  stay visible, dimmed. SwiftUI also interpolates the size of non-matched siblings — identical for
  Ember's two uses (tab/segment indicator).
* Content layers animate towards the new content rect (capsule/rounded-rect fills grow with their
  frame), stroke widths animate, and text cross-fades under a spring follow a bezier fitted to the
  spring up to 99.9 % (`Animation::fade_timing`); CATransition can't take a spring.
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
* Hit testing follows SwiftUI's shape semantics: a filled shape takes clicks in its fill, a stroked
  one (`stroke`, `strokeBorder`) only on its stroke ring — a card border drawn as
  `.overlay(RoundedRectangle.strokeBorder)` never swallows clicks meant for the card's buttons
  (Settings cards, dialogs). Test: `tests/liveness.rs` `stroked_overlay_passes_clicks`.

## Accessibility (AXBridge)

Ground truth: SwiftUI's `NSHostingView` dumped in-process (scratch tools in
`ember-rs-lab/AXBridge/{sw,shell,settings,design}`: `AXDump.swift` + `ax-dump` drivers compiled against
the same modules as `rust/tools/swiftui-ref*`). SwiftUI builds its `AccessibilityNode` tree only once
an assistive client is connected: the dump sets `AXEnhancedUserInterface` on NSApp (what VoiceOver
does), queries `accessibilityChildren` once, lets the run loop settle, then walks the nodes with KVC
(they implement the NSAccessibility getters without a Swift-visible conformance).

Measured rules (macOS 26, implemented in `accessibility.rs`):
* `Text` → `AXStaticText`, value = displayed string (`.textCase`, markdown stripped), frame = the
  Text's own frame (not padding/backgrounds). `.accessibilityLabel` on a Text replaces the *value*.
* `Button` → one `AXButton`, content not exposed (a nested button neither). Label = texts joined
  with ", " (images ignored when there is text: `HStack { Image; Text("Start") }` → "Start"); no text →
  images' labels; shapes only → no label (EmberToggle, dialog close icon, record button). Frame = union
  of the drawn content and `.contentShape` areas, effects applied (`.scaleEffect`/`.offset`), opacity-0
  and accessibility-hidden parts included, empty `.frame`/`.padding` space excluded. Disabled →
  `AXEnabled` NO. `.help` → `AXHelp`.
* `Image(systemName:)` → `AXImage` labelled with the symbol's accessibility description (SwiftUI
  localises it to the *system* language, AppKit's `NSImage(systemSymbolName:)` to the process
  language; symbols without one use their name); `Image(nsImage:)` → the NSImage's description.
* Not elements: shapes, `Color`, `Canvas`, `Divider`, stacks/backgrounds/overlays (flattened),
  `.onTapGesture` containers (their texts stay separate static texts). `.opacity(0)`, `.hidden()` and
  `.accessibilityHidden(true)` drop the subtree (`accessibilityHidden(false)` inside does not undo).
* `.contentShape` around a single element extends that element's frame.
* `.accessibilityLabel`: outermost wins; on a container every element gets it; on a platform view
  (Picker, TextField) it labels the view.
* Order: not tree order. SwiftUI sorts siblings with a stable insertion sort over tree order using
  `ax_less(a, b)` = identical frames → true; same row (either frame's vertical centre strictly
  inside the other's vertical span) → strict horizontal precedence (`a.minX < b.minX && a.maxX <
  b.maxX`, or the reverse → false); otherwise `a.minY < b.minY || a.maxY < b.maxY`. The relation is
  intentionally non-transitive for nested frames (a dialog over a scroll area comes before it).
  Fitted on 1160 randomized layouts (2–37 elements, pairs both orders, containers) — 1160/1160 exact.
* Scroll views are `AXScrollArea`s whose content is sorted separately. SwiftUI wraps lazy stacks in an
  `AXOpaqueProviderGroup/AXOpaqueProviderList` level; ember-ui's document host exposes the rows
  directly (same elements, one level less).

Implementation: `RNode` carries `ax_hidden`/`ax_label` (marked on the nodes a modifier produced —
no container, no layer). The host view overrides `accessibilityChildren` / `accessibilityHitTest:`;
elements (`NSAccessibilityElement` subclass) are built on the first query and then refreshed after
every render, reusing the object per node key (VoiceOver focus survives) and posting `LayoutChanged`
(children set/order changed), `ValueChanged` (text), `TitleChanged` (label), `UIElementDestroyed`.
Frames are kept in host coordinates and converted to the screen on each `accessibilityFrame` query
(`accessibilityFrameInParentSpace` is treated as unflipped by AppKit). `AXPress` runs the button's
click action; only buttons allow it. `.accessibilityElement(children:)` is not ported: Ember's Swift
never uses it.

Comparison (scratch `ember-rs-lab/AXBridge/axcmp` hosts the visual-diff catalog cases in real
`Host`s; `axdiff.py` diffs role + label/value sequences): shell (14 `_en_dark` cases) 197/197,
settings (18) 632/639, design (45 cases; `ds_rename_dark` against the real `RenameDialog`) 286/300
elements match. Residuals, all justified:
* `ds_button_*` Hover/Pressed and `ds_rename_light`: the SwiftUI references are forced-state
  *replicas* (static `Text`, no TextField); ember-ui renders real Buttons. The real `RenameDialog`
  dumped in SwiftUI matches 4/4.
* `ds_sage_*` text frames: the replica lacks `SageGlowButton`'s `.contentShape(Capsule())`.
* settings data-location text: fixture HOME path differs between the two dumps.
* `settings_transcription_tinyasr`: SwiftUI's `Picker(label, …)` labels the popup ("Speech
  language"); the Rust `Picker::menu` call site passes no label (`.accessibility_label(&label)` on it
  fixes it — ember-app).
* `settings_updates_downloading`: `NSProgressIndicator` spinner reports `AXValue` 1 / disabled vs
  SwiftUI's 0 (AppKit control, appkit/progress.rs).
* Record button frame 110 vs 94 pt: `haloPulse` repeats forever; SwiftUI reports the in-flight
  presentation scale, ember-ui the model value (1.45).
* Native control frames (NSTextField ±1 pt) and one CJK wrapped Text width (581 vs 633 pt, text
  measurement, not AX).

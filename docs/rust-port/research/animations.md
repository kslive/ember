# Animations: SwiftUI inventory, defaults and the fidelity harness (T27)

Ground truth for every animation Ember 1.7.1 runs, the SwiftUI semantics the port must reproduce, and how the
Rust port is measured against the original frame by frame.

## 1. SwiftUI defaults (probed on this machine, macOS 26.5)

Probe: `/Users/kslff/ember-rs-lab/AnimFidelity/probe.swift` (`Spring(response:dampingRatio:)`, `UnitCurve`,
`String(describing: Animation…)`).

| Value | SwiftUI |
|---|---|
| `Animation.default` | `DefaultAnimation()` (not used by Ember: every `withAnimation` names its curve) |
| `.spring()` / `.smooth` | `FluidSpringAnimation(response: 0.5, dampingFraction: 1.0)` |
| `.easeInOut` | `BezierAnimation(duration: 0.35)`, curve (0.42, 0, 0.58, 1) |
| `.easeIn` / `.easeOut` / `.linear` | beziers (0.42, 0, 1, 1) / (0, 0, 0.58, 1) / (0, 0, 1, 1) = `kCAMediaTimingFunction*` |
| `.spring(response: r, dampingFraction: ζ)` | mass 1, stiffness (2π/r)², damping 4πζ/r — identical to `CASpringAnimation(mass:stiffness:damping:)`, zero initial velocity |

Springs used by Ember (stiffness / damping / SwiftUI `settlingDuration` / `CASpringAnimation.settlingDuration` /
time to stay within 1 % / overshoot):

| Spring (r, ζ) | k | c | SwiftUI settle | CA settle | t(99 %) | overshoot | use |
|---|---|---|---|---|---|---|---|
| 0.32, 0.70 | 385.5 | 27.49 | 0.698 s | 0.552 s | 0.338 s | 4.6 % | EmberToggle |
| 0.35, 0.85 | 322.3 | 30.52 | 0.635 s | 0.516 s | 0.250 s | 0.6 % | Settings tab switch |
| 0.35, 0.80 | 322.3 | 28.72 | 0.671 s | 0.540 s | 0.354 s | 1.5 % | Settings segmented controls |
| 0.40, 0.85 | 246.7 | 26.70 | 0.717 s | 0.589 s | 0.287 s | 0.6 % | toast, onboarding dots |
| 0.25, 0.72 | 631.7 | 36.19 | 0.545 s | 0.421 s | 0.267 s | 3.8 % | EmberPressStyle |
| 0.28, 0.70 | 503.6 | 31.42 | 0.619 s | 0.483 s | 0.296 s | 4.6 % | LIVE pill hover |
| 0.34, 0.82 | 341.5 | 30.31 | 0.639 s | 0.515 s | 0.325 s | 1.1 % | overlay bloom |
| 0.45, 0.85 | 195.0 | 23.74 | 0.797 s | 0.663 s | 0.321 s | 0.6 % | meeting processing steps |

The CA settling duration is shorter than SwiftUI's (CA's tolerance is coarser); the residual at the CA end is
below 0.1 % of the travel (< 0.1 pt for every Ember spring), invisible.

Measured SwiftUI behaviours the engine must reproduce (`textfade.swift`, harness `prim_*`):

- **Text colour change under an animation is a colour interpolation** with the transaction's curve (a 1 s linear
  white→0.4 change gives 255, 239, 222 … 102 in sRGB at 0.1 s steps — same as a `Rectangle` fill), not a
  cross-fade of two renderings.
- **Text string change under an animation is an opacity cross-fade** (old copy fades out with 1−p, new copy fades
  in with p, p = the transaction's curve, springs included).
- A `Text` whose string changes **without** an animation in the transaction swaps instantly (timer digits,
  typewriter reveal): no cross-fade.
- `.animation(_:value:)` attached outside an `if/else` (AppShell dialogs, `.overlay { dialogs.animation(…) }`)
  animates the branch's insertion/removal transitions: the modifier's identity does not depend on the branch content.
- An `if` without `else` is an empty **view list** while false, and modifiers on it (`.frame`, `.padding`,
  `.animation`, `.onAppear`) apply per element, so they produce nothing: as an HStack/VStack/ZStack child it
  takes no slot and no spacing, and its own `.animation(_:value:)` never animates the branch's insertion or
  removal (the list changes in the parent, whose transaction has no animation) — the box pops in/out while
  siblings with their own `.animation` move. As `.overlay {}`/`.background {}` content the same modifier
  animates both (`/Users/kslff/ember-rs-lab/AnimFidelity2/condprobe.swift`: HStack/ZStack child 0 → 255 at the first sample, overlay content a linear
  ramp). ember-ui: `View::is_empty` (stacks skip a modified `EmptyView` and all-empty groups).
- `matchedGeometryEffect`: one element whose frame (origin **and** size) interpolates from the source to the
  destination with the transaction's animation; it is drawn in the destination's z-order (over the labels of the
  siblings before the destination, under the destination's own label).
- `ForEach` over items with fresh `UUID()` ids (Settings `segmented`): every body evaluation inserts new
  identities, so under an animation all items cross-fade (removal + insertion `.opacity` transitions) while the
  matched pill moves.
- `withTransaction(tx)` with `tx.disablesAnimations = true` (LiveContextEngine upsert, overlay resize grip) also
  stops `.animation(_:value:)` modifiers from adding animations.
- `.buttonStyle(.plain)` on macOS draws the label at **opacity 0.75 while pressed**, switched instantly (no
  animation): white 255 → 191, a red leaf over it → (239, 48, 48), i.e. per-leaf opacity (`plainpress.swift`).
  Ember uses `.plain` for the record button, toggles, tab/segment items, sidebar rows, language cards.
- `matchedGeometryEffect` under an animation keeps two copies: the source copy stays in the source z-order fading
  out, the destination copy fades in; both follow the interpolated frame (labels the indicator passes stay
  visible, dimmed).
- SwiftUI starts an animation one display frame after the event (first visible change ≈ 17–50 ms after the click
  depending on the curve's start slope); Rust starts on the next commit (~1 frame earlier). The report fits this
  start shift (≤ 2 frames) separately from the curve shape.
- Offscreen windows never advance `CATransition`s (render-server only): text cross-fades under an animation are
  verified structurally (CATransition present, spring-fitted timing, duration ≤ time to 99.9 %), on screen by LiveQA.

## 2. Inventory (native sources)

`file:line` → trigger → animation → animated properties. "Implicit" = `.animation(_:value:)`.

| # | Site | Trigger | Animation | What moves |
|---|---|---|---|---|
| 1 | `DesignSystem/Components/EmberToggle.swift:25` | tap | implicit spring(0.32, 0.7) on `isOn` | knob offset 2→22, track colour borderStrong→accent |
| 2 | `DesignSystem/Animations/Interactions.swift:10-11` `EmberPressStyle` | press/release | implicit spring(0.25, 0.72) on `isPressed` | scale 1 ↔ 0.975 |
| 3 | `Interactions.swift:43-57` `emberHover` | hover | implicit easeOut(0.12) on `hovering` | overlay `Color.primary` opacity 0 ↔ intensity (0.06) |
| 4 | `EmberButton.swift:52` | hover | implicit easeOut(0.12) | white overlay opacity |
| 5 | `SageGlowButton.swift:63,66` | hover / appear | easeInOut(0.2); linear(3) repeatForever | hover glow; angular sweep rotation 0→360 |
| 6 | `OnboardingIndicators.swift:21` | `active` | implicit spring(0.4, 0.85) | dot width 6↔18, colour, positions |
| 7 | `EmberModelCard.swift:104,176` | `state` | implicit easeInOut(0.28); transition opacity+scale(0.94) | progress width, bg/border colour, right-control swap |
| 8 | `EmberAnimations.swift:3-12` `recPulse` | appear | easeInOut(0.7) repeatForever autoreverse | opacity 1 ↔ 0.35 |
| 9 | `EmberAnimations.swift:15-25` `caretBlink` | appear | easeInOut(0.5) repeatForever autoreverse | opacity 0 ↔ 1 |
| 10 | `EmberAnimations.swift:28-38` `softPulse` | appear | easeInOut(1.5) repeatForever autoreverse | scale 0.94↔1.14, opacity 0.55↔1 |
| 11 | `EmberAnimations.swift:42-60` `haloPulse` | appear | easeInOut(1.8) repeatForever autoreverse | halo scale 1↔maxScale, opacity 0.35↔0 |
| 12 | `EmberAnimations.swift:62-92` `shimmerSweep` | appear | `withAnimation(linear(1.3).repeatForever(false))` | band offset −0.55w → +w |
| 13 | `Localization.swift:67` `setLanguage` | language pick | `withAnimation(easeInOut(0.3))` (inner; overrides callers' curves) | every localized string (cross-fade), layout |
| 14 | `AppShell.swift:35-36` | language | `.contentTransition(.opacity)` + implicit easeInOut(0.3) | whole window |
| 15 | `AppShell.swift:41-44,136-147` dialogs | rename/delete | implicit easeInOut(0.18); transition opacity+scale(0.97) | dialog in/out |
| 16 | `AppShell.swift:46-52` What's New | `updater.whatsNew` set/cleared (no animation in the transaction) | none — appears/disappears instantly | — |
| 17 | `AppShell.swift:54-61` toast | `model.toast` | implicit spring(0.4, 0.85) on the whole shell; transition move(.bottom)+opacity | toast in/out |
| 18 | `AppShell.swift:150-170` routes | route / recording start | none (no animation in the transaction) | instant screen swap |
| 19 | `SettingsView.swift:98` | model delete dialog | transition opacity+scale(0.97) (animated only by an enclosing transaction) | — |
| 20 | `SettingsView.swift:122,135` tab bar | tab tap | `withAnimation(spring(0.35, 0.85))`; `matchedGeometryEffect("tabIndicator")` | indicator frame, label/icon colours, tab content (default opacity transition) |
| 21 | `SettingsView.swift:265` accents | swatch tap | implicit easeInOut(0.15) on `accentId` | ring `strokeBorder` lineWidth 2↔0 (accent recolour itself not animated) |
| 22 | `SettingsView.swift:547,560` segmented | segment tap | `withAnimation(spring(0.35, 0.8))` (language: inner easeInOut(0.3) wins); `matchedGeometryEffect(group)`; items keyed by fresh UUIDs | pill frame, item cross-fade, colours |
| 23 | `HomeIdleView.swift:46` update pill | banner appears | transition opacity+move(.top) (only if the change is animated) | — |
| 24 | `HomeIdleView.swift:105-106` record button | hover | implicit easeOut(0.15) | scale 1 ↔ 1.03 (`.buttonStyle(.plain)`: no press effect) |
| 25 | `RecordingView.swift:91,94` | new segment / live text | `withAnimation(easeOut(0.25)) { scrollTo(bottom) }` | scroll offset (only when content overflows) |
| 26 | `RecordingView.swift:102` equalizer | levels (5 Hz) | implicit linear(0.12) | bar heights |
| 27 | `RecordingView.swift:174-197` typewriter | 33 Hz timer | none (state change without animation) | revealed prefix grows by max(1, remaining/8) chars per tick; caret = `caretBlink` |
| 28 | `RecordingView.swift:40,112`, `Sidebar` badge | elapsed (5 Hz ticker) | none | timecode swaps instantly |
| 29 | `MeetingDetailsView.swift:147,307-318` | processing step | implicit spring(0.45, 0.85); asymmetric move(.bottom)/move(.top)+opacity | step label, dots |
| 30 | `MeetingDetailsView.swift:550` spinner | appear | linear(0.8) repeatForever | rotation |
| 31 | `OnboardingView.swift:53-63` steps | Continue/Back | implicit easeInOut(0.32) on `step`; asymmetric opacity+offset(±30) | page swap, dots fade in |
| 32 | `OnboardingView.swift:122,144` language cards | tap | `withAnimation(easeInOut(0.25))` + inner easeInOut(0.3); implicit easeInOut(0.2) on `sel` per card | card bg/border/check, strings |
| 33 | `LiveOverlay.swift:240-250` | pill ↔ card | tap pill: `withAnimation(spring(0.34, 0.82))`; minus: `withAnimation(easeIn(0.16))`; transitions: pill in opacity / out scale(0.6, bloomAnchor)+opacity, card scale(0.55, bloomAnchor)+opacity | bloom / fold |
| 34 | `LiveOverlay.swift:266-267` | pill hover | implicit spring(0.28, 0.7) | scale 1 ↔ 1.07, bg/border |
| 35 | `LiveOverlay.swift:297` | feed entries count | implicit easeInOut(0.3) — but entries arrive in `withTransaction(disablesAnimations)` (`LiveContextEngine.swift:425`), so the modifier never fires for upserts | — |
| 36 | `LiveOverlay.swift:373,377` | new entry | `withAnimation(easeOut(0.25)) { scrollTo }` | feed scroll |
| 37 | `LiveOverlay.swift:404` | resize grip drag | `disablesAnimations` | none |

## 3. Harness

Swift: `rust/tools/swiftui-ref-anim` (`build.sh`, `run.sh <out> [filter]`) compiles the original sources with the
shims of the other `swiftui-ref-*` tools and hosts each scenario in an `NSHostingView` inside a borderless window
at (−20000, −20000), ordered back, activation policy prohibited. Steps: clicks through `NSWindow.sendEvent`,
hover/exit delivered to every tracking-area owner, model mutations. Frames: `CALayer.render(in:)` of the
presentation tree at every 60 Hz boundary in real time, kept in memory and encoded after the run (on both sides:
encoding inside the loop skipped boundaries). A full-window SwiftUI frame still takes 60–100 ms to render offscreen,
so full-window scenarios get 4–6 SwiftUI samples; the report therefore compares curves at the sparser capture's
frame times, interpolating the denser one.

Rust: `ember-visual-diff anim capture --out <dir>` (feature `screens`) hosts the same scenario
(`crates/ember-visual-diff/src/anim/scenarios.rs`) in `ember_ui::testing::TestWindow`, delivers the same steps,
and renders the live layer tree with `CARenderer` (so `CATransition`s and filters show) at the same instants. It
also records every Core Animation animation on the tree at each frame, after launch and during a live resize.

`ember-visual-diff anim report --swift <dir> --rust <dir> --out <dir>` writes a self-contained `index.html`
(frame strips SwiftUI vs Rust embedded as data URIs, curves; full-size PNGs beside it) and `summary.json`. Per
scenario: α(t) (projection of each frame onto end − start), d(t) (mean |frame − pre|, for round trips), tracked
element extents, matched-time pixel diff, and the structural check (every Rust animation matches a SwiftUI-implied
one; nothing at launch/resize), plus the best-fit start shift and the residual after it. Verdicts: MATCH, MISMATCH,
or DELIBERATE 2.0 CHANGE — a mismatch on a screen 2.0 changes on purpose (`Scenario::redesign`: Settings, What's
New, the onboarding language step without Chinese). `prim_*` scenarios isolate engine behaviours (matched
geometry, text, conditional `.animation`, sizes, stroke width) with plain SwiftUI on the Swift side.

Run:
```sh
bash rust/tools/swiftui-ref-anim/build.sh && bash rust/tools/swiftui-ref-anim/run.sh <swift-out>
EMBER_DEFAULTS_SUITE=com.kslff.ember.rs.<you>-tests cargo run --release -p ember-visual-diff --features screens -- anim capture --out <rust-out>
… -- anim report --swift <swift-out> --rust <rust-out> --out <report>
```

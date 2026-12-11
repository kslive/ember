# UI framework evaluation for the Ember Rust port (T04)

Scope: choose the Rust UI stack that can reproduce Ember 1.7.1's SwiftUI UI **1:1 (pixels + behavior)** on macOS, built on this Mac without Xcode. Candidates: (a) Expo **Exact**, (b) **GPUI** (+ `gpui-component`), (c) **native AppKit via objc2** with custom-drawn Core Animation layers, (d) Slint (paper only).

Everything below marked *measured* was run on this machine (M5 Pro, macOS 26.5, CLT only, Rust 1.100.1) on 2026-12-11. Prototypes live in `/Users/kslff/ember-rs-lab/EvalUIFramework/`.

---

## 0. TL;DR — recommendation

**Use native AppKit + Core Animation + Core Text through objc2 (candidate c) as the rendering stack, with a thin in-house Rust view layer (`ember-ui`) on top.** GPUI is the runner-up and the right choice only if development speed is valued above exact parity.

Why: SwiftUI on macOS itself draws through Core Animation layers and Core Text, and every *native* piece Ember uses **is** an AppKit object under SwiftUI (TextField → `NSTextField`, SecureField → `NSSecureTextField`, `Picker(.menu)` → `NSPopUpButton`, `.popover` → `NSPopover`, `.contextMenu` → `NSMenu`, `MenuBarExtra` → `NSStatusItem` + `NSMenu`, `ScrollView` → `NSScrollView` with system elastic scrolling, `Window` → `NSWindow`). Going through the same primitives gives the same glyphs, the same shadow blur (measured: SwiftUI `.shadow(radius: r)` ≡ `CALayer.shadowRadius = r`, §6.2), the same spring physics (`CASpringAnimation` from the SwiftUI response/damping formula), the same scrolling physics, the same IME/secure-input, and accessibility for free. Perpetual animations (rec pulse, halo, shimmer, equalizer) run in the window server's render loop at **0 % app CPU** (measured), and idle footprint is **20 MB** (measured) vs 43 MB for GPUI static and 132 MB for GPUI with one perpetual animation.

The price is that we must write the declarative layer ourselves: SwiftUI-subset stack layout (HStack/VStack/ZStack/Spacer/padding/frame), state → view update plumbing, and list virtualization. That is a bounded, well-specified job (Ember uses ~25 custom components, §1), and it is the *only* way the spec-driven port can claim "1:1" without per-primitive emulation.

| | (a) Expo Exact | (b) GPUI 0.3 + objc2 hybrid | (c) AppKit/CA via objc2 | (d) Slint 1.19 |
|---|---|---|---|---|
| Verdict | **Not viable** (pre-alpha, Contract DSL, no Xcode-free path, see §3) | **Viable, runner-up** | **Recommended** | Not viable for 1:1 |
| Prototype | not runnable here (§3.4) | `gpui-proto/` ✅ | `appkit-proto/` ✅ | — |
| Idle footprint (no webview) | — | 43 MB static / 132 MB with 1 perpetual anim | **20 MB** (anims included) | — |
| Idle CPU with rec-pulse anim | — | 1.5–2.5 % | **0.0 %** | — |
| Binary (release, stripped) | — | 7.1 MB | **0.45 MB** | — |
| Text engine | Core Text (AppKit views) | Core Text shaping + CG raster into atlas; own line wrapping; **no letter-spacing** | Core Text / TextKit (identical to SwiftUI) | own (zeno/femtovg/skia); not Core Text |
| Native controls (NSTextField/NSPopover/NSMenu) | yes (own presenters) | only as composited `NativeView` (always on top, opaque issue) | **native** | no |
| Build without Xcode | **no** — even with Swift 6.4.2 the Swift host needs the macOS 27 SDK (Xcode 27), §3.4 | **yes** (`runtime_shaders`, verified) | **yes** (verified) | yes |

---

## 1. What Ember's UI actually needs (inventory, grounded)

Scenes / windows
- One `Window("Ember", id: "main")` scene, `.windowStyle(.hiddenTitleBar)`, `.windowResizability(.contentMinSize)`, content `.frame(minWidth: 920, minHeight: 600)` — `native/App/Sources/EmberApp.swift:63-84`. `WindowConfigurator` forces `.fullSizeContentView`, `titlebarAppearsTransparent = true`, `titleVisibility = .hidden` — `AppShell.swift:214-233`.
- `MenuBarExtra` in default **menu** style (no `.menuBarExtraStyle(.window)`), label `Image(systemName: isRecordingActive ? "waveform.circle.fill" : "waveform")`, items Start/Pause/Resume/Stop, Settings, Show, Quit — `EmberApp.swift:86-139`. ⇒ `NSStatusItem` + `NSMenu`, *not* an attached window. Closing the main window deallocates it; "Show" re-creates via `openWindow(id: "main")` + `NSApplication.shared.activate(ignoringOtherApps: true)` (`EmberApp.swift:132-138`).
- LIVE overlay: `OverlayPanel: NSPanel` — `[.borderless, .nonactivatingPanel]`, `isFloatingPanel`, `becomesKeyOnlyIfNeeded`, `hidesOnDeactivate = false`, `isMovableByWindowBackground`, `level = .statusBar`, `collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]`, clear bg, `hasShadow`, `sharingType = .none`, `animationBehavior = .utilityWindow`, `canBecomeKey/Main = false`, `setFrame` override that re-pins size changes to a top-right anchor and clamps to `visibleFrame` inset 8 — `LiveOverlay.swift:12-67`. Hosted by `NSHostingView` with `sizingOptions = [.preferredContentSize]` so the **window frame follows the SwiftUI content size every animation frame** (`LiveOverlay.swift:110-111`), initial anchor = visibleFrame top-right − 16 (`:121-124`). Pill ↔ card transitions: `.scale(0.55/0.6, anchor: bloomAnchor)+.opacity`, springs `(0.34, 0.82)`, `(0.28, 0.7)` hover scale 1.07, `.easeIn(0.16)` collapse (`:242-273, :316`). Resize grip is a real AppKit view (`ResizeGrip: NSViewRepresentable`, `mouseDragged` deltaY) because SwiftUI DragGesture lost to `isMovableByWindowBackground` (`:510-531`).
- Toast, dialogs, What's New are **overlays inside the main window**, not windows (`AppShell.swift:41-61`). `NSOpenPanel` for export folder / template import (`SettingsView.swift:685, 1060`).

Design system (`native/Modules/Core/DesignSystem`)
- Fonts: 7 bundled TTFs (Geist Light/Regular/Medium/SemiBold/Bold, GeistMono Regular/Medium) registered with `CTFontManagerRegisterFontsForURL(url, .process, &err)` (`Tokens/EmberFonts.swift:15-24`); used via `.custom(name, fixedSize:)` — no Dynamic Type (`Tokens/EmberTokens.swift:10-39`). **Cyrillic is required** (UI is RU/EN). `.tracking()` is used **31×** (e.g. title `-0.46`, LIVE `1.2`), `.lineSpacing()` **22×**.
- Colors: dynamic NSColor light/dark pairs (`Tokens/EmberColor.swift:56-80`), accent presets; theme switch via `.preferredColorScheme` and `.id(theme.accentId)` full re-render (`EmberApp.swift:77-78`).
- Radii 8/11/14/999 (`EmberTokens.swift:3-8`); shadows **11×** incl. accent glow `(accent .3, radius 22, y 8)` (`EmberTokens.swift:40-43`).
- Gradients: Linear (shimmer, `Animations/EmberAnimations.swift:73-83`), **Radial** (onboarding logo, `OnboardingView.swift:150`), **Angular** sweep + `.blur(6)` / `.blur(2)` strokes (`Components/SageGlowButton.swift:28-56`). `.mask(content)` shimmer (`EmberAnimations.swift:86`).
- Custom drawing: `EmberIcon` = SwiftUI `Canvas` stroking lucide-style paths (34 call sites, `Components/EmberIcon.swift:26`); `Equalizer` bars with `.animation(.linear(0.12))` (`RecordingView.swift:101-102`); only 3 SF Symbols (`waveform`, `waveform.circle.fill`, `arrow.clockwise`, plus Settings segment symbols `SettingsView.swift:551`).
- Animations: `RecPulse` (opacity 1↔.35, easeInOut 0.7 s, repeatForever autoreverse), `CaretBlink`, `SoftPulse`, `HaloPulse`, `ShimmerSweep` (`EmberAnimations.swift:3-115`); `EmberToggle` spring `(response 0.32, dampingFraction 0.7)` (`Components/EmberToggle.swift:26`); 9 `.spring`, 13 `.transition`, 12 `withAnimation`, 2 `matchedGeometryEffect` (settings tab indicator + segmented control, `SettingsView.swift:135, 560`), typewriter reveal timer 33 Hz (`RecordingView.swift:175-191`).
- Controls: `EmberToggle` ×8 (custom, not `Toggle`), `Picker(.menu)` ×1 (`SettingsView.swift:335-341`), `TextField` ×3 (sidebar search with `.focused` + `onKeyPress(.escape)` `Sidebar.swift:65-70`, rename dialog `EmberDialog.swift:133`, title edit `MeetingDetailsView.swift:176`), `SecureField` ×1 (DeepSeek key, `SettingsView.swift:391`), `.popover(arrowEdge: .bottom)` ×4 (templates, devices, models, templates), `.contextMenu` ×1 (sidebar row rename/delete, `Sidebar.swift:202-205`), `.help` tooltips ×2, `.textSelection(.enabled)` ×1, cursors via `NSCursor.push/pop` (`Animations/Interactions.swift:23`).
- Layout: `ScrollView` ×12, `LazyVStack` ×4 (sidebar list `Sidebar.swift:156`, transcript `RecordingView.swift:63`, meeting transcript `MeetingDetailsView.swift:254`), `ScrollViewReader.scrollTo(anchor: .bottom)` animated, `GeometryReader` ×4, `ViewThatFits` (`WhatsNewView.swift:43`), draggable sidebar divider (min 220, max 460, default 266, persisted `@AppStorage("ember.sidebarWidth")`, `AppShell.swift:15-20, 66-82`) and a split-pane divider (`MeetingDetailsView.swift:237-250`).
- Keyboard: hidden buttons with `.keyboardShortcut("r", .command)` and `(",", .command)` (`AppShell.swift:84-95`), `⌘F` (`Sidebar.swift:42-44`), `NSEvent.addLocalMonitorForEvents(.keyDown)` for ⌘⌫, ↑/↓ when first responder is not `NSText` (`AppShell.swift:97-115`), dialogs use `.cancelAction/.defaultAction` (`EmberDialog.swift:62-71`).
- Markdown rendering in native views (`AttributedString(markdown:)`-style, ~30 refs) and the **summary editor = CodeMirror 6 in `WKWebView`**: `WKWebViewConfiguration.userContentController.add(coordinator, name: "sage")`, `setValue(false, forKey: "drawsBackground")`, `loadFileURL(index, allowingReadAccessTo: dir)`, `evaluateJavaScript` for `window.sage*` functions (`sageSetDoc`, `sageGetDoc`, `sageFlushDoc`, `sageSetTheme`, `sageSetMode`, `sageSetStrings`, `sageInsert*`, `sageScrollTo*` …), messages `ready` / `doc` / `openLink` (`Features/Meetings/Sources/SummaryWebEditor.swift:105-240`), 0.4 s post-`didFinish` readiness delay (`:231-235`).

---

## 2. Measurements (this Mac)

### 2.1 Reference: installed Ember 1.7.1 (read-only)
| What | Value |
|---|---|
| Bundle size | 149 MB (`/Applications/Ember.app`); main binary 64.3 MB; `Contents/Frameworks` 86 MB (MLX, WhisperKit, GRDB, Tokenizers …) |
| Running process (pid 89026, up 4 d 13 h) | RSS 262 MB, **footprint 255 MB**, CPU 0.5 % |
| Footprint breakdown | MALLOC_LARGE 167 MB + MALLOC_SMALL 66 MB (ML/ASR state, caches — not UI), WebKit malloc 1.5 MB, CoreAnimation 1 MB, IOAccelerator 1.5 MB |

The installed app's numbers are dominated by ML state; they are a ceiling, not a UI baseline. The UI-only comparison is between the prototypes.

### 2.2 Prototypes (*measured*, `measure.sh`: launch without activation, wait 10 s idle, `ps -o rss=,%cpu=`, `footprint <pid>`, then quit)
| Run | App footprint | App RSS | Idle CPU | WebKit helpers spawned |
|---|---|---|---|---|
| appkit-proto, with WKWebView | **26 MB** | 99 MB | 0.0 % | GPU 18 MB, WebContent 13 MB, Networking 6 MB |
| appkit-proto, no webview | **20 MB** | 88 MB | 0.0 % | — |
| gpui-proto, with WKWebView (overlay rec-pulse running) | 150 MB | 88 MB | 2.5 % | GPU 18 MB, WebContent 13 MB, Networking 6 MB |
| gpui-proto, no webview (rec-pulse running) | 132 MB | 66 MB | 1.5 % | — |
| gpui-proto, no webview, **no perpetual animation** | **43 MB** | 67 MB | 0.0 % | — |

Notes
- RSS counts shared system-framework pages; **footprint** (dirty, process-owned) is the meaningful number and is what Activity Monitor shows as "Memory".
- GPUI's jump from 43 → 132 MB is "Owned physical footprint (unmapped) (graphics)" (91 MB) + IOSurface drawables (26 MB): as soon as any element animates forever, GPUI re-renders the whole window every display frame (triple-buffered `CAMetalLayer`, `setMaximumDrawableCount(3)`, `gpui_platform_apple/src/metal_renderer.rs:199`) and the Metal driver keeps the working set resident. Core Animation animations instead run in the render server: the app does no per-frame work at all. Mitigation in GPUI: `Animation::with_max_fps(..)` (`gpui/src/elements/animation.rs:73`) and avoiding perpetual animations in windows that are on screen; it cannot reach 0.
- The WKWebView helper processes cost the same in both stacks (they are WebKit's), ≈ 37 MB total.

### 2.3 Binary size and build
| Artifact | Size | Notes |
|---|---|---|
| `appkit-proto` (release, thin-LTO, strip) | 450 KB | links AppKit, QuartzCore, CoreText, WebKit only |
| `gpui-proto` (release, thin-LTO, strip) | 7.1 MB | + Metal, CoreVideo, Carbon, UserNotifications, CloudKit… |
| `gpui-proto` with `test-support` (snapshot build) | 8.5 MB | only for `render_to_image` |
| GPUI cold release build | ≈ 1 min wall / 6 min CPU on M5 Pro; incremental 12–33 s | `runtime_shaders` → no `metal` compiler needed |
| AppKit cold release build | < 30 s; incremental ≈ 2 s | |

### 2.4 Screenshots
The agent shell has **no Screen Recording permission** (`screencapture -x` → "could not create image from display"), so captures are rendered in-process:
- `shots/swiftui-ref-card.png` — the same card rendered by **real SwiftUI** (`swiftui-ref/main.swift`, `ImageRenderer`, offscreen, built with `swiftc` from CLT). Ground truth for fidelity.
- `shots/gpui-main-on.png`, `shots/crop-gpui-card.png`, `shots/gpui-overlay.png` — GPUI `Window::render_to_image()` (Metal offscreen; requires feature `test-support`; native views such as WKWebView are rendered as a **white placeholder rectangle**, not their content).
- `shots/appkit-main.png` (NSView `cacheDisplayInRect:` — includes WKWebView content, **omits layer shadows**), `shots/appkit-main-calayer.png` + `shots/crop-appkit-card-calayer.png` (`CALayer.renderInContext` — includes shadows, omits WKWebView), `shots/appkit-overlay.png`.
- `shots/gpui-main.png` / `gpui-main-midspring.png` — first snapshot attempt; window was ordered back and occluded, so GPUI stopped presenting frames and the toggle change never rendered (see §5.5, occlusion throttling).

All paths are relative to `/Users/kslff/ember-rs-lab/EvalUIFramework/`.

### 2.5 Rebuilding / re-running the prototypes
```sh
export PATH="$HOME/.cargo/bin:$PATH"; cd /Users/kslff/ember-rs-lab/EvalUIFramework
(cd appkit-proto && cargo build --release)            # target/release/appkit-proto
(cd gpui-proto && cargo build --release)              # target/release/gpui-proto
(cd gpui-proto && cargo build --release --features snap --target-dir target-snap)   # render_to_image build
./measure.sh appkit-noweb appkit-proto/target/release/appkit-proto PROTO_NOWEB=1     # footprint/CPU, auto-quits
PROTO_SNAPSHOT=$PWD/shots appkit-proto/target/release/appkit-proto                  # PNGs, then quits
PROTO_ON=1 PROTO_SNAPSHOT=/tmp/x gpui-proto/target-snap/release/gpui-proto
(cd swiftui-ref && swiftc -O -parse-as-library main.swift -o swiftui-ref && ./swiftui-ref ..)  # SwiftUI reference PNG, no window
```
Without `PROTO_ACTIVATE=1` the prototypes never activate or take focus (main window ordered to the back); they still show a status-bar icon and the LIVE pill while running. Assets: `assets/fonts/*.ttf` (copied from `DesignSystem/Resources/Fonts`), `assets/web/index.html` (bridge test page).

---

## 3. (a) Expo Exact

### 3.1 Facts
- Official repo **github.com/expo/exact** (the older `ccheever/exact2` is archived and points to it). Docs: exact.expo.dev. License **MIT** © 650 Industries (Expo) (`exact-src/LICENSE`). Cloned HEAD `8a73578f` (2026-12-10).
- Status, verbatim README: "Exact is pre-1.0 and changes daily. There is no packaged release, API stability guarantee, or backwards-compatibility layer yet — you build from a checkout of this repository." (`exact-src/README.md:15-16`). Rust toolchain pinned to 1.100.1 and moves to each new stable within two weeks (`rust-toolchain.toml`).
- Architecture (`README.md:398-419`): UI written in **Contract** (`app.contract`, a typed, indentation-based declarative language with CSS-named properties), compiled to a *plan* (tables + bytecode); logic in TypeScript (Hermes bytecode) or Rust crates via a typed "data seam". On native hosts a Rust VM runs the plan and a patched **Taffy** computes CSS layout with host text measurement (**Core Text on Apple**). The macOS host is a **Swift package (`host/apple`, ExactKit) presenting real AppKit views and native controls** over a Rust static library with a C ABI ("AppKit views and native controls (no SwiftUI)", `README.md:44, 417`). No custom GPU renderer on macOS (optional `wgpu` canvases only).
- macOS capabilities found in source: `NSStatusItem` (`host/apple/Sources/ExactKit/Mac/StatusItemsMac.swift`), `NSPopover`, `NSMenu` context menus, `NSSecureTextField`, marked-text IME handling, `backdrop-filter`, blur filters, gradients/shadows, springs and layout transitions (`README.md:530-534`), `host.macos.activationPolicy`, "float" windows = `.utilityWindow | .hudWindow | .nonactivatingPanel` at `.floating` level with `.canJoinAllSpaces` (`Mac/SessionWindowMac.swift:83-93`), access hatches (`hatch="name"`) to receive the real `NSView`, Swift/Rust native modules.
- Explicitly **not** supported: "a general webview beyond `iframe`" (`README.md:558`) — Ember's CodeMirror editor needs a full `WKWebView` with a script-message bridge; this would have to be a Swift native module. No `radial/conic-gradient` on the Mac host found; no Ember-style borderless `.statusBar`-level never-key overlay panel (would need a hatch + Swift). No equivalent of `matchedGeometryEffect` beyond "layout transitions".

### 3.2 Requirements fit
UI would be rewritten in **Contract, not Rust**; Ember's SwiftUI layout semantics would be re-expressed in CSS terms (Taffy flex/grid) and drawn by Exact's own AppKit presenters, i.e. a third layout model between SwiftUI and the target. The overlay panel, `WKWebView` bridge, status-item dynamic menu and window-frame persistence would each need Swift native modules or hatches — exactly the parts that are hardest. Daily-breaking API + agent-oriented driver make it attractive for new cross-platform apps, not for a pixel-exact port of an existing macOS app.

### 3.3 Build requirements
`bun scripts/exact.mjs setup --check` (log `exact-setup-check.log`): needs **Xcode with Swift ≥ 6.4** for macOS ("needed Xcode: /Library/Developer/CommandLineTools (SDK macos SDK 26.0+, Swift 6.4+)"), Bun 1.4.2 (1.4.4 installed), Playwright Chromium, wasm tooling, Hermes bundles. First native macOS build documented as 10–15 min (`README.md:175`).

### 3.4 Build attempt on this Mac
Attempted end-to-end (logs: `exact-setup-check.log`, `exact-mac-build.log` in the lab dir):
1. `bun host/apple/build.mjs` (Caltrain) with CLT → refused: "Swift 6.3.3 is too old; the Swift host needs Swift 6.4 or later" (`host/apple/devices.mjs:142`).
2. Downloaded the swift.org **Swift 6.4.2** toolchain (1.59 GB pkg), expanded it into the lab dir (no system install; deleted after the attempt, the `swift-toolchain/shim/xcrun` routing shim is kept) because CLT's `xcrun` ignores `TOOLCHAINS`. Next refusal: "Mac extensions … need a signing team … EXACT_IDENTITY=- to build without the extensions" → retried with `EXACT_IDENTITY=-`; then `cargo fetch --locked` was required (setup step).
3. The **Rust half compiled** (2 min 45 s wall, 21 min CPU) and "no Metal toolchain, so no Canvas 2D GPU module" was only a warning. The **Swift host then failed to compile against the macOS 26.5 SDK**: 26 errors in `host/apple/Sources/ExactDragOut/DragRich.swift`, e.g. `type 'NSTextBlock.ValueType' has no member 'absolute'`, `extra argument 'rectEdge' in call` inside `if #available(iOS 27.0, macOS 27.0, *)` — the host is written against the **macOS 27 / iOS 27.1 SDK (Xcode 27.x)**, which the Command Line Tools do not ship.

Blocker: Exact's macOS host cannot be built on this machine without installing Xcode 27 (not allowed/available here). No Exact prototype or measurements were possible; nothing was launched.

### 3.5 Verdict
Not viable for this port: pre-alpha with no API stability, UI not in Rust, no general WKWebView, overlay/status-item specifics need Swift modules anyway, and it cannot be built with the Command Line Tools alone. Its macOS rendering (AppKit views + Core Text) is fidelity-friendly, which is the same reason candidate (c) wins — (c) gets that without the Contract layer.

---

## 4. (b) GPUI 0.3.0 (+ objc2 hybrid)

### 4.1 Facts
- crates.io `gpui 0.3.0` (Apache-2.0, repo github.com/zed-industries/gpui, "pre-1.0 … releases can include breaking API changes", tracks latest stable Rust). Platform backends are split crates: `gpui_platform` → `gpui_platform_macos` → `gpui_platform_apple` (Metal renderer + Core Text text system).
- **`runtime_shaders`** is a feature of `gpui_platform` (`runtime_shaders = [gpui_platform_macos/runtime_shaders, …]`): `build.rs` then stitches `shaders.metal` into the binary and `MTLDevice.newLibraryWithSource:options:error:` compiles it at startup (`gpui_platform_apple/src/metal_renderer.rs:260-272`) instead of `xcrun metal` at build time. *Measured:* builds and runs with CLT only. Cargo: `gpui_platform = { version = "0.3.0", default-features = false, features = ["runtime_shaders", "font-kit"] }`.
- `gpui-component 0.13.0` (longbridge, Apache-2.0, 60+ components incl. `input` with masked/password mode, `popover`, `menu`, `select`, `list`, `scroll`, `sidebar`, `shimmer`, `skeleton`) depends on **`gpui-pre =0.3.16`** (a separate crate, a zed snapshot), **not** on crates.io `gpui 0.3.0` — the two cannot be mixed in one app. Using gpui-component means pinning to `gpui-pre`.
- Text: shaping/layout via Core Text `CTLine`, glyph rasterization via Core Graphics into a GPU atlas, fonts loaded from bytes with `cx.text_system().add_fonts(Vec<Cow<[u8]>>)` (`gpui_platform_apple/src/text_system.rs`). Line wrapping is GPUI's own (`LineWrapper`). **No letter-spacing / tracking API** (only `font_features`), so Ember's 31 `.tracking()` uses need a fork patch (add `kCTKernAttributeName` when building the `CTLine`).
- Paint: rounded quads, borders (CSS **border-box**: the border consumes layout space), box shadows (`BoxShadow { blur_radius, spread_radius, offset, inset }`; shader treats `blur_radius` as Gaussian σ, `shaders.metal:503-569`), **linear gradients only** (`linear_gradient`, `color.rs:865`), paths, SVG, images, opacity. No element blur, no radial/angular gradient, no mask element.
- Motion: `Animation` with easing / `repeat()` / `with_max_fps`, and **velocity-preserving retargetable springs** `with_spring(id, SpringAnimation::new(SpringConfig::new(k, c, m)).to(target), …)` (`gpui/src/spring.rs`, `elements/animation.rs:135-160`). SwiftUI mapping used in the prototype: `k = (2π/response)²`, `c = 4π·ζ/response`, `m = 1`.
- Windows: `WindowKind::{Normal, PopUp, Floating, Dialog, AnchoredPopup}`; PopUp = `GPUIPanel` (NSPanel subclass) with `.nonactivatingPanel`, level 101 (`NSPopUpWindowLevel`), `.canJoinAllSpaces | .fullScreenAuxiliary`, `.utilityWindow` animation (`gpui_platform_macos/src/window.rs:1077-1330`). `GPUIPanel.canBecomeKeyWindow` is hard-coded `YES` (`window.rs:428`). `AnchoredPopup` is rejected on macOS. `WindowBackgroundAppearance::{Opaque, Transparent, Blurred}`; `TitlebarOptions { appears_transparent, traffic_light_position }`; `window_min_size`.
- **`NativeView`** (`gpui/src/window/native_view.rs:91-128`): composites any `NSView` (e.g. `WKWebView`, `NSTextView`) into the GPUI layout, with focus integration and `reserve_action`; examples `native_view.rs`, `native_view_appkit_field.rs`.
- App: `set_activation_policy(Regular|Accessory)`, `set_menus` (app menu, key equivalents), actions + key bindings, `NSTextInputClient` IME (`window.rs:214-241`), AccessKit accessibility, `uniform_list` / `list` virtualization, `anchored` + `deferred` overlays. **No** status item API, **no** native context menu / NSPopover API, **no** rubber-band overscroll (scroll physics = OS momentum deltas only).

### 4.2 Prototype `gpui-proto/` (works)
`src/main.rs`: GPUI main window 920×600 with transparent titlebar and frame autosave (via objc2 on the GPUI `NSWindow`), Geist card (radius 14, 1 px border white .07, accent glow shadow σ22 y8, Cyrillic + Latin text, mono meta line), linear gradient bar, `EmberToggle` clone animated with the SwiftUI-equivalent spring (track color + knob x), **WKWebView composited through `NativeView`** with a `sage` script-message bridge (`[bridge] JS -> Rust: { type = ready; }` observed), **NSStatusItem + NSMenu** via objc2, and the **LIVE overlay as a GPUI `PopUp` window** reconfigured via objc2 to Ember's settings (`.statusBar` level, `.stationary | .ignoresCycle`, `sharingType = .none`, `becomesKeyOnlyIfNeeded`) and **isa-swizzled** at runtime to a `GPUIPanel_EmberNeverKey` subclass returning NO from `canBecomeKeyWindow/MainWindow` (class confirmed in log). Env flags: `PROTO_ACTIVATE`, `PROTO_NOWEB`, `PROTO_NOPULSE`, `PROTO_ON`, `PROTO_WEBBG=0`, `PROTO_EXIT_AFTER`, `PROTO_SNAPSHOT` (feature `snap`).

### 4.3 Issues seen in the GPUI prototype (as observed on the user's screen)
1. **Black rectangle under the WKWebView card.** The web page's card is 38 px shorter than the 390×356 native view and the page background is transparent (`drawsBackground = false`). GPUI composites native views **above** its Metal layer, so a transparent native view does **not** show GPUI content beneath it: the uncovered area shows the native view's own background, which `NativeView` initialises to transparent black → visible black block. Fixes: size the native view exactly to the page content, or call `NativeView::set_background(color)` (done in the prototype unless `PROTO_WEBBG=0`), or let the page paint an opaque background matching the GPUI surface. Consequence for 1:1: any Ember design where native content sits on a translucent/gradient/shadowed GPUI surface (summary editor inside a card with a glow, text field over a tinted pill) **cannot** be composited correctly; GPUI can only draw *over* native views (palette example), not *under* them.
2. **No TextField.** GPUI core has no text input element; the prototype shows a placeholder row. Options: `gpui-component`'s `Input` (forces `gpui-pre`), Zed's `editor` crate (huge), or a composited `NSTextField`/`NSSecureTextField` via `NativeView` (inherits issue 1 — it must be opaque, and its focus ring/caret/selection colours must be styled through AppKit anyway).
3. No letter-spacing → title `tracking(-0.46)` renders wider than SwiftUI (compare `crop-gpui-card.png` vs `swiftui-ref-card.png`).
4. Wrapping differs from SwiftUI on the same 372 pt text width: GPUI breaks "да / выпей", SwiftUI keeps "да выпей" on line 1 — partly the 1 px border-box shrink, partly GPUI's own line wrapper.
5. SwiftUI applies `.shadow` to the *rendered content of the whole view* (the toggle and glyphs inside the card also cast the orange glow in `swiftui-ref-card.png`); GPUI's `BoxShadow` shadows only the box.
6. Occluded GPUI windows stop presenting frames, and `render_to_image()` returns the last presented scene (first snapshot attempt captured a stale state).
7. Perpetual animation cost (§2.2).

---

## 5. (c) Native AppKit + Core Animation via objc2 (recommended)

### 5.1 Crates
`objc2 0.6`, `block2 0.6`, `objc2-foundation 0.3`, `objc2-app-kit 0.3`, `objc2-quartz-core 0.3`, `objc2-core-graphics 0.3`, `objc2-core-foundation 0.3`, `objc2-core-text 0.3`, `objc2-web-kit 0.3` (all MIT/Apache; generated from the macOS 26 SDK headers). Subclassing with `define_class!` (ivars, protocol conformance, overrides), `msg_send!`, `MainThreadMarker`/`MainThreadOnly` for main-thread safety, `RcBlock` for blocks.

### 5.2 Prototype `appkit-proto/` (works)
`src/main.rs` (≈ 590 lines) shows every hard piece with the exact Ember settings:
- `NSApplication.setActivationPolicy(.regular|.accessory)` (`PROTO_ACCESSORY`), delegate via `define_class!` implementing `NSApplicationDelegate` (`applicationDidFinishLaunching:`, `applicationShouldTerminateAfterLastWindowClosed:` → NO).
- Fonts: `CTFontManagerRegisterFontsForURL(url as CFURL, .process, null)` for the 7 Geist faces, `NSFont(name:size:)` by PostScript name — identical to `EmberFonts.register()`.
- Main `NSWindow` `[.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]`, `titlebarAppearsTransparent`, `titleVisibility = .hidden`, `contentMinSize 920×600`, `setFrameAutosaveName("…")` (frame persistence), `releasedWhenClosed = false`.
- Flipped layer-backed container (`isFlipped → true`); card = layer with bg `#1C1C1F`, `cornerRadius 14`, `cornerCurve = .continuous` (SwiftUI `RoundedRectangle(style: .continuous)`), border 1 px white .07; **accent glow on a standalone `CALayer`** (see 5.4).
- Labels = `NSTextField(labelWithAttributedString:)` with `NSFont`, `NSForegroundColor`, **`NSKern` = SwiftUI `.tracking`** (title −0.46).
- `EmberToggle` = `define_class!` NSView with track/knob `CALayer`s; tap → `CASpringAnimation` on `position.x` and on `backgroundColor`, `mass 1`, `stiffness (2π/0.32)² = 385.5`, `damping 4π·0.7/0.32 = 27.49`, `duration = settlingDuration`, from = `presentationLayer` value (interruptible), model value set inside `CATransaction.setDisableActions(true)`. Knob shadow black .35, radius 1, y 1.
- Gradient bar via `NSGradient(starting:ending:)` in `drawRect:` (CAGradientLayer works too and also supports `.radial` and `.conic` types for Ember's Radial/Angular gradients).
- `NSTextField` (search, Geist 14, placeholder RU) and `NSSecureTextField` (GeistMono 13) — native IME (Russian layouts, marked text), secure input mode, undo, services.
- `WKWebView(frame:configuration:)` + `WKUserContentController.addScriptMessageHandler(_:name: "sage")` (`define_class!` implementing `WKScriptMessageHandler`), `setValue(false, forKey: "drawsBackground")`, `loadFileURL(_:allowingReadAccessTo:)`; Rust→JS via `evaluateJavaScript(_:completionHandler:)` from the status menu ("Push JS → WebView"). Bridge message observed: `[bridge] JS -> Rust: { type = ready; }`. Transparent page composites correctly over the window background (no black area; `shots/appkit-main.png`).
- `NSStatusBar.system.statusItem(withLength: NSVariableStatusItemLength)`, `button.image = NSImage(systemSymbolName: "waveform", accessibilityDescription:)`, `NSMenu` with targets/actions/key equivalents, `terminate:`.
- Overlay: `define_class!` `NSPanel` subclass overriding `canBecomeKeyWindow/canBecomeMainWindow → NO`, all `LiveOverlay.swift:12-28` properties, pill layer + `CABasicAnimation` rec pulse (opacity 1→0.35, 0.7 s, `autoreverses`, `repeatCount = ∞`, `kCAMediaTimingFunctionEaseInEaseOut`) — runs in the render server, 0 % CPU.
- App menu with ⌘Q; `NSTimer.scheduledTimer(withTimeInterval:repeats:block:)` for auto-toggle/snapshot/exit.
- Env flags: `PROTO_ACTIVATE`, `PROTO_ACCESSORY`, `PROTO_NOWEB`, `PROTO_AUTOTOGGLE`, `PROTO_SNAPSHOT`, `PROTO_EXIT_AFTER`.

### 5.3 What still has to be built (the `ember-ui` layer)
- **Layout**: a SwiftUI-subset layout engine in Rust (HStack/VStack/ZStack with spacing + alignment, Spacer, padding, `frame(width/height/min/max/alignment)`, `fixedSize`, flexible-vs-fixed child negotiation, text measured with `NSAttributedString.boundingRect(with:options:)` / `CTFramesetterSuggestFrameSizeWithConstraints`). Results are applied as `NSView.frame` / `CALayer.frame`. Implementing SwiftUI's actual stack algorithm (propose → measure flexibility order → distribute) is required for 1:1; Taffy/flexbox is *not* equivalent.
- **State/update**: Rust-side observable state with explicit re-render of affected components (Ember's screens are small; coarse per-component rebuilds are fine), plus implicit-animation helpers `animate(spring(0.32, 0.7)) { … }` that wrap `CATransaction` + `CASpringAnimation`/`CABasicAnimation`.
- **Lists**: `NSScrollView` + document view with manual row recycling for `LazyVStack` (or view-based `NSTableView`), `scrollTo(id, anchor: .bottom)` via `NSClipView.scroll(to:)` animated through `NSAnimationContext`.
- **Transitions**: SwiftUI `.transition(.scale(s, anchor:).combined(with: .opacity))`, `.move(edge:)`, `matchedGeometryEffect` (tab indicator: animate the indicator layer's frame between tabs) — all expressible as CA animations; must be hand-coded per use (13 + 2 sites).
- **Canvas**: `EmberIcon` → `CAShapeLayer` with `CGPath` (round caps/joins) or `NSBezierPath` in `drawRect:`; `Equalizer` → bar layers with 0.12 s linear `CABasicAnimation` on `bounds.size.height`.
- **Effects**: `.blur(r)` → `CALayer.filters = [CIFilter(name: "CIGaussianBlur")]` (macOS supports layer filters; `layerUsesCoreImageFilters = true` on the view) — needs a calibration test like §6.2; `.mask` → `CALayer.mask`; Angular → `CAGradientLayer.type = .conic`; Radial → `.radial`.

### 5.4 AppKit gotchas found by the prototype
1. **Shadows on a view's backing layer do not render** (AppKit owns backing-layer properties) — put shadows on standalone `CALayer`s (layer-hosting pattern) or use `NSView.shadow`. Fixed in the prototype (`glow` layer).
2. `shadowOffset` in a flipped view hierarchy: the CA-rendered capture shows the glow offset upward with `(0, +8)`; CA does not flip shadow offsets with `geometryFlipped`. [INFERENCE — confirm on screen] Use `(0, -8)` for SwiftUI `y: 8` when the host layer tree is flipped.
3. `NSTextField` does not vertically center its text in a taller frame (placeholder sits at the top in `shots/appkit-main.png`); Ember's 42 pt/36 pt fields need a custom `NSTextFieldCell` (`drawingRect(forBounds:)`) or a field sized to its intrinsic height inside a styled container.
4. A label created with `labelWithAttributedString:` is single-line by default (second body line clipped) — use `wrappingLabelWithString:` / `maximumNumberOfLines = 0` + `preferredMaxLayoutWidth`.
5. In-process snapshots: `cacheDisplayInRect:` omits CA shadows, `renderInContext:` omits WKWebView; real screenshots require Screen Recording permission for the test runner.

---

## 6. Fidelity calibration (measured)

### 6.1 Springs
SwiftUI `.spring(response: r, dampingFraction: ζ)` is a damped harmonic oscillator with ω₀ = 2π/r. Equivalent physical parameters (mass 1): **stiffness = (2π/r)², damping = 4πζ/r**. Used verbatim for both `CASpringAnimation` (`appkit-proto`) and `gpui::SpringConfig` (`gpui-proto`). Table for Ember's springs:

| SwiftUI spring | stiffness | damping |
|---|---|---|
| (0.32, 0.7) toggle | 385.5 | 27.49 |
| (0.4, 0.85) toast | 246.7 | 26.70 |
| (0.34, 0.82) overlay bloom | 341.5 | 30.31 |
| (0.28, 0.7) pill hover | 503.5 | 31.42 |

`CASpringAnimation.duration` must be set to `settlingDuration`; retarget from `presentationLayer` to stay interruptible like SwiftUI.

### 6.2 Shadow radius
`swiftui-ref/shadowcal.swift` renders a 100×100 box with a black shadow (opacity 1, offset 0) with SwiftUI `ImageRenderer` and with `CALayer.render(in:)` and prints the alpha profile (×255) right of the box edge, every 2 px:
```
SwiftUI radius 22:  125 117 108 99 91 82 74 67 60 53 46 40 34 29 25 20 17 13 11 8 6 4 3 2 1 1
CALayer radius 22:  125 115 106 96 87 78 70 62 54 47 41 35 29 25 20 16 13 10 7 5 3 1 0 0 0 0
SwiftUI radius 11:  123 106 88 72 58 44 33 23 16 10 6 3 1 0 …
CALayer radius 11:  122 103 85 68 53 40 28 19 12 7 3 0 …
```
⇒ **SwiftUI `.shadow(radius: r)` ≈ `CALayer.shadowRadius = r`** (CA tail ~5 % shorter); both behave like a Gaussian with σ ≈ r. GPUI's shader also uses `blur_radius` as σ, so `BoxShadow.blur_radius = r` is the closest GPUI mapping [INFERENCE from `shaders.metal:503-569`; GPUI's curve is Raph Levien's approximation, not a true Gaussian].

### 6.3 Text
Same font files, same sizes: SwiftUI, AppKit labels and GPUI all render Geist/GeistMono with Cyrillic correctly (`ё`, `Ж`, mono `ДЕК/МИН`). Differences to SwiftUI: GPUI lacks tracking and wraps differently (§4.3); AppKit with `NSKern` matches SwiftUI's tracked title width. `lineSpacing(n)` in SwiftUI = extra n pt between lines on top of the font's natural line height (AppKit: `NSParagraphStyle.lineSpacing = n`; GPUI: `line_height = natural + n` in absolute px).

---

## 7. Capability matrix

Legend: ✅ native/first-class · 🟡 possible with custom work · ❌ missing/blocked. "objc2" = done by direct AppKit calls inside that stack.

| Ember need | (a) Exact (macOS host) | (b) GPUI 0.3 (+objc2) | (c) AppKit/CA via objc2 | (d) Slint 1.19 |
|---|---|---|---|---|
| Bundled Geist fonts, exact Core Text typography, Cyrillic | ✅ Core Text, `font` decl | 🟡 Core Text shaping + own wrap; **no tracking** (fork patch) | ✅ identical to SwiftUI (`CTFontManager`, `NSKern`, paragraph style) | 🟡 own text stack; `letter-spacing` ✅; not Core Text rasterization |
| Shadows / rounded (continuous) corners | ✅ CSS | ✅ box shadow (box only), ❌ continuous corner curve | ✅ `shadowRadius`, `cornerCurve = .continuous` | ✅ drop-shadow, ❌ continuous |
| Linear / radial / angular gradients | ✅/🟡/❌ | ✅ / ❌ / ❌ (custom shader or image) | ✅ `CAGradientLayer` axial/radial/conic | ✅ / ✅ / ❌ |
| Blur (`.blur`) / mask | ✅ filter | ❌ / ❌ | ✅ CIGaussianBlur layer filter / `CALayer.mask` | ❌ / 🟡 clip |
| Custom toggle (spring) | ✅ springs | ✅ `with_spring` (velocity-preserving) | ✅ `CASpringAnimation` (same physics) | 🟡 easing curves, no spring physics |
| `Picker(.menu)` | ✅ native | 🟡 custom or objc2 `NSPopUpButton` composited | ✅ `NSPopUpButton` (what SwiftUI uses) | 🟡 ComboBox (styled, not native) |
| TextField + Russian IME | ✅ native field | 🟡 gpui-component `Input` (needs `gpui-pre`) or composited `NSTextField` | ✅ `NSTextField` | ✅ winit IME |
| SecureField | ✅ `NSSecureTextField` | 🟡 masked Input (not system secure input) or composited `NSSecureTextField` | ✅ `NSSecureTextField` (secure event input) | 🟡 `input-type: password` (no secure input mode) |
| `.popover(arrowEdge:)` | ✅ `NSPopover` | 🟡 custom drawn anchored overlay (no system chrome/arrow) or objc2 `NSPopover` with AppKit content | ✅ `NSPopover` | 🟡 PopupWindow, no arrow chrome |
| `.contextMenu` | ✅ | ✅ objc2 `NSMenu.popUpContextMenu(_:with:for:)` | ✅ | 🟡 ContextMenuArea (drawn) |
| ScrollView elastic physics, lazy lists | ✅ native scroll, virtualized lists | 🟡 `uniform_list`/`list`, **no rubber-band** | ✅ `NSScrollView` (identical physics), manual recycling | 🟡 ListView, own physics |
| Custom drawing (icons, equalizer, waveform) | ✅ Canvas 2D (Core Graphics) | ✅ paths/canvas | ✅ `CAShapeLayer`/`drawRect:` | ✅ Path |
| Springs, transitions, `matchedGeometryEffect` | ✅ springs, layout transitions | ✅ springs, 🟡 manual shared-element | 🟡 manual CA animations (render-server, 0 CPU) | 🟡 |
| Perpetual animations cost | ✅ CA | ❌ full-window re-render per frame (1.5–2.5 % CPU, +90 MB) | ✅ render server, 0 % | ❌ redraw per frame |
| Main window, hidden titlebar, custom resizable sidebar | ✅/🟡 | ✅ `appears_transparent`, drag handling | ✅ | 🟡 winit `with_titlebar_transparent` |
| MenuBarExtra (NSStatusItem + menu) | ✅ status items | ✅ via objc2 | ✅ | ❌ (tray crates only) |
| Overlay NSPanel (non-activating, never key, `.statusBar`, all Spaces incl. fullscreen, `sharingType none`) | 🟡 float panel exists; Ember variant needs hatch/Swift | ✅ via `PopUp` + objc2 reconfig + isa-swizzle (prototype) | ✅ `NSPanel` subclass (prototype) | ❌ |
| Window frame follows content size per animation frame (overlay bloom) | 🟡 | 🟡 `window.resize` each frame (1-frame lag risk) | ✅ set frame in same CA transaction / `NSAnimationContext` | ❌ |
| WKWebView child + JS bridge | ❌ iframe only (Swift module needed) | ✅ `NativeView` (always above GPUI content; transparent areas show its bg) | ✅ native subview | ❌ |
| Multiple windows | ✅ | ✅ | ✅ | ✅ |
| Window frame persistence | 🟡 | ✅ via objc2 `setFrameAutosaveName` | ✅ | 🟡 manual |
| Dock / activation policy | ✅ `activationPolicy` | ✅ `set_activation_policy` | ✅ | ❌ (objc2 hack) |
| App menu + shortcuts | ✅ | ✅ `set_menus`, key bindings | ✅ `NSMenu` key equivalents, local event monitor | 🟡 |
| Accessibility basics | ✅ AppKit | ✅ AccessKit | ✅ NSAccessibility (free for native controls; custom views need `accessibilityLabel/Role`) | ✅ AccessKit |
| Build without Xcode | ❌ (Swift ≥ 6.4 **and** macOS 27 SDK; verified failure) | ✅ `runtime_shaders` | ✅ | ✅ |
| API stability | ❌ changes daily | 🟡 pre-1.0, breaking releases | ✅ Apple SDK + objc2 (semver, generated) | ✅ 1.x |
| License | MIT | Apache-2.0 (gpui-component Apache-2.0) | MIT/Apache (objc2) | GPLv3 / royalty-free w/ attribution / commercial |

(d) Slint was evaluated on documentation only (optional per ticket): it renders everything itself via winit + femtovg/Skia/software, has no way to embed a `WKWebView` or other `NSView`, no `NSPanel`/status-item/sharing-type controls, and its text is not Core Text rasterized, so it fails the 1:1 and WKWebView requirements outright.

---

## 8. Recommended architecture (for the implementation phases)

- **Crate `ember-appkit`** (thin safe wrappers over objc2): app/delegate, windows (`MainWindow` with autosave + fullSizeContentView; `OverlayPanel` subclass), status item + dynamic `NSMenu` rebuild on `menuNeedsUpdate:`, `NSOpenPanel`, cursors (`NSCursor.pointingHand/resizeLeftRight push/pop`), local key monitor (`NSEvent.addLocalMonitorForEvents(matching: .keyDown)`), `NSAppearance` dark/aqua switching, `NSWorkspace`/`NSPasteboard` helpers, WKWebView editor host (`WKWebView`, `WKUserContentController`, `WKScriptMessageHandler`, `WKNavigationDelegate.webView(_:didFinish:)`).
- **Crate `ember-ui`**: component tree of Rust structs owning `NSView`/`CALayer`s; SwiftUI-subset layout engine; text measurement via Core Text; animation helpers mapping SwiftUI curves (`.easeInOut(d)` = `kCAMediaTimingFunctionEaseInEaseOut`, `.linear`, `.spring(r, ζ)` → §6.1); transitions; lazy list; hover/press tracking (`NSTrackingArea` with `.mouseEnteredAndExited | .activeInKeyWindow/.activeAlways`); design tokens as dynamic `NSColor(name:dynamicProvider:)` exactly like `EmberColor.swift:31-37`.
- Main thread only for all UI (`MainThreadMarker`), engine work on background threads posting to main via `dispatch2::Queue::main().exec_async` (or `NSRunLoop` timers).
- A visual regression harness: offscreen SwiftUI reference renders (`ImageRenderer`, compiled with `swiftc` from the original Swift sources' styles — proven to work without Xcode) vs `CALayer.render(in:)` of the Rust views, pixel-diffed per component.

If the team overrules in favour of GPUI: pin `gpui`/`gpui_platform` (or `gpui-pre` if gpui-component is wanted) by exact version, vendor a fork with (1) letter-spacing, (2) radial/conic gradients, (3) Gaussian blur element, (4) optional mask; keep status item, overlay panel config, NSPopover/NSMenu, NSOpenPanel, WKWebView in objc2; design every native-view placement to be opaque-backed; throttle perpetual animations with `with_max_fps`.

---

## 9. Port risks / hard parts

1. **Layout parity** (c): SwiftUI's stack layout algorithm, text truncation/wrapping, `fixedSize`, `ViewThatFits`, `GeometryReader` must be re-implemented; mistakes show up as 1–2 pt drifts everywhere. Mitigation: per-component pixel-diff harness against SwiftUI reference renders.
2. **Amount of imperative code** (c): ~25 components × states; objc2 calls are `unsafe`-heavy. Mitigation: wrapper crate, codegen-free helpers, strict component specs from the other T-docs.
3. **Overlay bloom** (c, b): window frame must track content size every animation frame while pinned to a corner (`LiveOverlay.swift:39-53`); do it in the same transaction as the content animation (AppKit) — GPUI would lag a frame.
4. **Shared-element / transitions** (c): 13 transitions + 2 `matchedGeometryEffect` must be hand-animated; interruptibility via `presentationLayer`.
5. **WKWebView editor**: unchanged HTML/JS bundle; the Rust host must reproduce the readiness delay (0.4 s after `didFinish`), epoch logic and `drawsBackground` trick (`SummaryWebEditor.swift:139-240`). In GPUI it must be opaque-backed (black-strip issue).
6. **Screen-capture exclusion**: `sharingType = .none` is best-effort on macOS ≥ 15.4 (`LiveOverlay.swift:6-11`) — same in every stack.
7. **GPUI-specific**: pre-1.0 churn, `gpui` vs `gpui-pre` split, missing tracking/blur/radial/conic/mask, no rubber-band scrolling, native views always on top, perpetual-animation CPU/RAM, `GPUIPanel` never-key requires isa-swizzling.
8. **Exact-specific**: unbuildable without Xcode + Swift 6.4, Contract DSL, daily breaking changes.
9. **Testing visuals without Screen Recording permission**: CI/agents must use in-process renders (§2.4); real `screencapture` needs the permission granted to the runner.

## 10. Open questions

1. Is the user willing to grant Screen Recording permission to the test runner (for true on-screen pixel comparisons, incl. WKWebView + shadows together)?
2. Accept GPUI-level deviations (scroll bounce, popover chrome, tracking) for faster development, or hold the "1:1" bar (→ AppKit)?
3. Should the Rust port keep the exact `ember.*` UserDefaults key for the sidebar width (`ember.sidebarWidth`) and add `NSWindow` autosave for the main frame (SwiftUI `Window` already persists frame under its own key `NSWindow Frame main-AppWindow-1`-style) — needs confirmation from the data/flows specs.
4. Minimum macOS version for the port (CASpringAnimation `settlingDuration`, `CAGradientLayer.conic` need 10.14+, fine; `NSApplication.activate()` without args is macOS 14+).

## 11. Behavioral test checklist (UI-framework level, verify 1:1 against Ember 1.7.1)

- [ ] Fonts: every text style renders Geist/GeistMono at the exact PostScript face and size; Cyrillic glyphs (`ё й щ Ж`) match; tracking values (e.g. title −0.46, LIVE 1.2) match SwiftUI pixel widths.
- [ ] Light/dark: every token resolves to the documented hex in both appearances; switching theme re-renders without restart; accent preset change re-renders all accent uses.
- [ ] Main window: min 920×600; hidden titlebar with traffic lights over content; frame restored after relaunch; closing window keeps app alive in menu bar; "Show Ember" recreates/brings it front and activates.
- [ ] Sidebar divider: hover shows resize cursor; drag clamps 220…460; width persisted under `ember.sidebarWidth`.
- [ ] EmberToggle: 44×24, knob 20, offset 2↔22, spring (0.32, 0.7) incl. overshoot; rapid double-click retargets smoothly.
- [ ] Shadows: card/button glows match SwiftUI (radius = CA radius, offset direction correct).
- [ ] Gradients: linear shimmer sweep 1.3 s linear loop masked to shape; radial onboarding logo; angular Sage glow with blur 6/2.
- [ ] Text fields: Russian input with marked text (e.g. Pinyin-style composition with any IME), ⌘F focuses search, Esc clears and unfocuses, rename/title fields submit on Return and on focus loss; SecureField hides text and blocks screen readers/keyloggers (secure input).
- [ ] Picker(.menu) for TinyASR language opens a native pop-up menu at the control.
- [ ] Popovers (templates ×2, devices, models): native arrow at bottom edge, dismiss on outside click/Esc, scrollable content.
- [ ] Context menu on sidebar meeting row: Rename / Delete (destructive), right-click and ctrl-click.
- [ ] Lists: sidebar meetings and transcripts virtualize (smooth with 10k rows), elastic bounce at ends, live transcript auto-scrolls to bottom with 0.25 s ease-out, typewriter reveal at 33 Hz only on the last row.
- [ ] Keyboard: ⌘R toggles recording, ⌘, opens settings, ⌘⌫ deletes selected meeting (not while editing text), ↑/↓ move selection when not editing.
- [ ] Menu bar item: icon `waveform` / `waveform.circle.fill` while recording; menu contents change with state (Start / Pause|Resume + Stop / Settings / Show / Quit; only Quit before onboarding).
- [ ] Overlay: appears collapsed as LIVE pill 16 pt from visible top-right on every session; never takes key focus (typing in the call app continues while clicking the pill); visible on all Spaces and over fullscreen apps; drag moves it; expand/collapse blooms from the quadrant corner with springs (0.34, 0.82) and easeIn 0.16; hover scale 1.07; grows/shrinks pinned to its corner and stays 8 pt inside the screen; ✕ hides for the session; excluded from screen sharing where macOS honours `sharingType`.
- [ ] Summary editor: transparent WKWebView background over the app surface (no black/white strips), Geist fonts inside, `ready`/`doc`/`openLink` messages handled, theme JSON pushed on appearance change, flush on navigation away.
- [ ] Animations at rest cost no CPU (rec pulse / halo / shimmer visible while idle: app CPU ≈ 0 %).
- [ ] Accessibility: VoiceOver reads buttons/toggles/fields with localized labels; hidden shortcut buttons are not exposed.
- [ ] Activation policy: Dock icon behaviour matches 1.7.1 (regular app; no accessory mode switching observed in sources).

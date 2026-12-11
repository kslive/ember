# 01 — Design System (tokens, components, animations, theme, toast, localization)

Source: `native/Modules/Core/DesignSystem/**`, `native/Modules/Core/Core/Sources/{Theme,Toast,Localization}`, `native/App/Resources/Assets.xcassets`. Paths below are relative to `native/`. Abbreviations: DS = `Modules/Core/DesignSystem/Sources`, CORE = `Modules/Core/Core/Sources`.

All units are SwiftUI points (1pt = 1 logical px; ×2 on Retina). Colors are **sRGB** (`Color(.sRGB, …)` / `NSColor(srgbRed:…)`), not Display P3.

---

## 1. Appearance model (light / dark / accent)

### 1.1 Theme
- `AppTheme` = `light | dark | auto` (CORE/Theme/AppTheme.swift:4-21). `auto` → `colorScheme = nil` = follow macOS system appearance.
- Persisted in UserDefaults `ember.theme` (string rawValue). **Default when missing: `auto`** (AppTheme.swift:59-65).
- Applied at the window root: `.preferredColorScheme(theme.theme.colorScheme)` (App/Sources/EmberApp.swift:77). So Ember has its own 3-way theme setting; default follows system. Changes apply live (no restart).
- Settings UI: segmented control with SF Symbols `sun.max` (light), `moon` (dark), `laptopcomputer` (auto), keys `settings.theme.light|dark|auto` (Modules/Features/Settings/Sources/SettingsView.swift:520-522).
- Rust: set `NSApp.appearance` / `NSWindow.appearance` to `NSAppearance(named: .darkAqua | .aqua)` or `nil` for auto; resolve tokens via `NSAppearance.bestMatch(from: [.darkAqua, .aqua])` (EmberColor.swift:31-36) — dynamic colors track the *window's effective appearance*.

### 1.2 Accent presets (CORE/Theme/AppTheme.swift:32-39)
Tailwind 500 / 400 / 700 triads. Order in picker = order below.

| id | base (fills, dots, rings) | textDark (accentText in dark) | textLight (accentText in light) |
|---|---|---|---|
| `ember` (default) | `#F97316` | `#FB923C` | `#C2410C` |
| `emerald` | `#10B981` | `#34D399` | `#047857` |
| `blue` | `#3B82F6` | `#60A5FA` | `#1D4ED8` |
| `violet` | `#8B5CF6` | `#A78BFA` | `#6D28D9` |
| `pink` | `#EC4899` | `#F472B6` | `#BE185D` |
| `teal` | `#14B8A6` | `#2DD4BF` | `#0F766E` |

- Persisted in UserDefaults `ember.accent` (preset id). Unknown/missing id → `ember` (AppTheme.swift:41-48).
- `AccentPreset.current` is a global read at every render; `ThemeManager.setAccent` writes global → publishes `accentId` → writes defaults (AppTheme.swift:74-78).
- Re-render mechanism: root view has `.id(theme.accentId)` (EmberApp.swift:78) → **the entire window view tree is torn down and rebuilt** on accent change (all `@State` reset — e.g. scroll positions, hover, local animations restart). Port should recolor live; resetting transient state is acceptable but not required. [INFERENCE] users won't notice state reset since accent is changed from Settings, which is re-created on the same page (the page selection lives in the model, not view state — verify in shell spec).
- Accent picker (SettingsView.swift:249-266): HStack spacing 11; each swatch = Circle 26×26 filled `base`, padding 4 (cell 34×34), selection ring = `Circle().strokeBorder(EmberColor.text, 2)` with padding −4 → ring outer diameter 34, inner 30 (2pt gap between swatch edge r13 and ring inner r15); lineWidth 0 when not selected; `.animation(.easeInOut(0.15), value: accentId)`; tap gesture (no hover cursor).
- The accent is **not** applied to the system `NSColor.controlAccentColor`; only Ember tokens use it. SageGlowButton ignores it (uses Sage green).

## 2. Color tokens (DS/Tokens/EmberColor.swift:57-81)

| token | dark | light | usage |
|---|---|---|---|
| `bg` | `#0E0E10` | `#FAF9F7` | window background |
| `surface` | `#161618` | `#F0EDE8` | sidebar/secondary surfaces, inputs, disabled button bg, progress track |
| `surface2` | `#1C1C1F` | `#FFFFFF` | cards, dialogs, toasts, secondary button |
| `text` | `#F5F5F4` | `#1C1B1A` | primary text |
| `text2` | `#A1A1A0` | `#605D58` | secondary text |
| `text3` | `#6B6B6A` | `#908D88` | tertiary/meta, disabled text |
| `accent` | preset.base | preset.base (same in both) | — not dynamic |
| `accentText` | preset.textDark | preset.textLight | tinted text |
| `accentWeak` | base @ α 0.13 | base @ α 0.10 | tinted backgrounds |
| `border` | white α 0.07 | black α 0.07 | hairlines |
| `borderStrong` | white α 0.13 | black α 0.14 | stronger outlines, toggle off track |
| `rec` | `#EF4444` | `#DC2626` | recording / danger / error |
| `good` | `#34D399` | `#0F9D6B` | success |
| `warn` | `#FBBF24` | `#B45309` | warning, paused |

Other literal colors in DS:
- Dialog tone backgrounds: danger `#EF4444` α .13, warning `#F59E0B` α .14 (both appearances), info = accentWeak (EmberDialog.swift:99-105).
- Backdrop: black α 0.5. Primary text on accent fills: pure white.
- Sage brand: dark `#4CC38A`, light `#16895A` (SageGlowButton.swift:20-22).
- `Color.primary` used by hover highlight → resolves to white-ish in dark / black in light (system label color: dark ≈ white α 0.85, light ≈ black α 0.85 — [INFERENCE] SwiftUI `Color.primary`; use `NSColor.labelColor`).
- Hex parser: `#RRGGBB` or `#RRGGBBAA`, optional `#`, multiplied by extra opacity (EmberColor.swift:7-26).

## 3. Typography

### 3.1 Fonts
Bundled TTFs in `Modules/Core/DesignSystem/Resources/Fonts/` (sizes in bytes): `Geist-Light` 125444, `Geist-Regular` 126048, `Geist-Medium` 127660, `Geist-SemiBold` 127872, `Geist-Bold` 128824, `GeistMono-Regular` 149284, `GeistMono-Medium` 150096.
Registered once at launch (EmberApp.swift:59) via `CTFontManagerRegisterFontsForURL(url, .process, &err)` (EmberFonts.swift:14-24); errors ignored. Rust: same CoreText call via `core-text`/objc2, or load into the UI framework's font DB directly.

### 3.2 Scale API (DS/Tokens/EmberTokens.swift:13-37)
All `Font.custom(PostScriptName, fixedSize:)` — **no Dynamic Type**, default line height (font's natural ascent+descent+lineGap), tracking 0 unless a call site sets `.tracking(x)` (pt) or `.lineSpacing(x)` (extra pt between lines).

| function | PostScript face | default size |
|---|---|---|
| `display(size=36)` | Geist-Light | 36 |
| `regular(size)` | Geist-Regular | — |
| `medium(size)` | Geist-Medium | — |
| `semibold(size)` | Geist-SemiBold | — |
| `bold(size)` | Geist-Bold | — |
| `mono(size, weight=.regular)` | GeistMono-Medium if weight == .medium else GeistMono-Regular | — |

There is no named style table; sizes are chosen per call site (fractional sizes common: 9.5, 11.5, 12.5, 13.5, 16.5). Sizes used inside DS: see each component. Mono is used for timecodes, metadata, badges, progress text, onboarding step labels. Only 4 `.font(.system…)` call sites exist in App/Features (SF Pro): e.g. retry icon, settings segment symbols.

## 4. Spacing, radius, shadow, border

- Radius (`EmberRadius`, EmberTokens.swift:3-8): `sm 8`, `md 11`, `lg 14`, `pill 999`. Literal radii used in DS: 6 (badge), 9 (language chip, hover default), 11, 12 (toast), 14 (cards/dialogs). All SwiftUI `RoundedRectangle` default style = **circular corners** (not continuous) unless `style: .continuous` (none in DS).
- No spacing token enum; spacings are literals per component (listed below).
- Borders: always 1pt `strokeBorder` (inset, fully inside shape) unless noted; `stroke` (centered) only in SageGlowButton.
- Shadows (SwiftUI `shadow(radius:)` ≈ Gaussian with σ ≈ radius/2 [INFERENCE — common approximation; tune visually]; CSS equivalent blur ≈ 2×radius):
  - `emberAccentGlow(opacity=.3, radius=22, y=8)`: accent @ opacity, x0 y8 (EmberTokens.swift:39-44). CSS origin `0 8 24 rgba(249,115,22,.3)`.
  - Dialog: black α .5, radius 35, y 24.
  - Toast: black α .35, radius 22, y 10.
  - Toggle knob: black α .35, radius 1, y 1.

## 5. Interactions (DS/Animations/Interactions.swift)

- **EmberPressStyle** (ButtonStyle): label gets `contentShape(Rectangle())` (whole frame hittable), scale 0.975 while pressed (anchor center), `spring(response 0.25, dampingFraction 0.72)`. Used by nearly every DS button.
- **hoverCursor()**: pushes `NSCursor.pointingHand` on enter, pops on exit; guards duplicate events; pops on disappear if inside. Rust: `NSCursor.pointingHandCursor().push()/pop()` or framework cursor icon.
- **onHoverState(binding)**: writes hover bool.
- **emberHover(cornerRadius=9, intensity=0.06)**: overlay RoundedRectangle(cornerRadius) filled `Color.primary` α (hover ? intensity : 0), non-hit-testing, contentShape = that rounded rect, + hoverCursor, `easeOut(0.12)`. Lightens in dark, darkens in light.
- Disabled: SwiftUI `.disabled` blocks hit testing; DS components read `isEnabled` (EmberButton) or apply opacity 0.45 (OnboardingFooter next).
- Focus rings: none drawn by DS; plain styles suppress system focus ring. Keyboard: dialogs bind Esc (`.cancelAction`) and Return (`.defaultAction`).

## 6. Animations (DS/Animations/EmberAnimations.swift)

All start on appear and loop forever; SwiftUI `easeInOut` = cubic-bezier(0.42,0,0.58,1), `easeOut` = (0,0,0.58,1), `linear`.

| modifier | effect | timing |
|---|---|---|
| `recPulse()` | opacity 1 → 0.35 → 1 | easeInOut 0.7s, autoreverse (1.4s cycle) |
| `caretBlink()` | opacity 0 ↔ 1 (starts 0→1) | easeInOut 0.5s autoreverse (1s cycle) |
| `softPulse()` | scale 0.94↔1.14 and opacity 0.55↔1 | easeInOut 1.5s autoreverse (3s cycle) — summary sparkle |
| `haloPulse(color, maxScale=1.6)` | **behind** content: Circle fill color, scale 1→maxScale, opacity 0.35→0 | easeInOut 1.8s **autoreverse** (it shrinks back while fading in: 3.6s cycle) — sidebar dot, mic button |
| `shimmerSweep()` | overlay linear gradient band width = 55% of view, stops: clear@0, text α.05@.4, text α.09@.5, text α.05@.6, clear@1 (leading→trailing); x offset = −0.55w + phase·1.55w, phase 0→1, masked to the content's alpha; non-hit-testing | linear 1.3s, repeat, no autoreverse |

Spring table (response / dampingFraction): press 0.25/0.72; toggle 0.32/0.7; onboarding dots 0.4/0.85; toast in/out 0.4/0.85. SwiftUI spring(response r, damping ζ): stiffness k = (2π/r)², damping c = 4πζ/r, mass 1.
Other durations: hover 0.12 easeOut; model card state 0.28 easeInOut; Sage hover 0.2 easeInOut; Sage rotation 3s linear loop; language switch 0.3 easeInOut (crossfade of text changes); dialogs appear 0.18 easeInOut (AppShell.swift:42-43); WhatsNew transition opacity+scale 0.97; accent swatch 0.15.

## 7. Components

Notation: H = height, px = horizontal padding, r = corner radius.

### 7.1 EmberButton (DS/Components/EmberButton.swift)
Params: title, kind `primary|secondary|ghost` (default primary), fullWidth=false, height=44.
- Label: `medium(14)`; frame H=`height`; px 18 (0 if fullWidth, which expands to max width); r 11 (`md`), clipped.
- Layers (bottom→top): background, white overlay α hoverOverlay, 1pt border.
- Enabled:
  | kind | bg | fg | border |
  |---|---|---|---|
  | primary | accent | white | none; + accentGlow(.3, 22, y8) |
  | secondary | surface2 | text2 | border |
  | ghost | clear | text2 | border |
- Hover (enabled only): white overlay α 0.10 (primary) / 0.05 (others), easeOut 0.12. Note: white overlay even in light mode.
- Pressed: scale 0.975 spring. Cursor: pointing hand (also when disabled — hoverCursor is unconditional).
- Disabled: bg surface, fg text3, no border, no glow, no hover overlay.

### 7.2 EmberToggle (EmberToggle.swift)
Capsule 44×24; fill accent (on) / borderStrong (off); knob white circle 20×20, shadow black α.35 r1 y1, leading offset x = 22 (on) / 2 (off) (vertically centered → 2pt inset). spring(0.32, 0.7). Plain button, no press scale, no hover cursor, no hover effect. Tap toggles.

### 7.3 EmberIcon (EmberIcon.swift) — custom vector, NOT SF Symbols
24×24 viewBox scaled to `size` (s = size/24). Defaults: size 16, lineWidth 1.8 (in viewBox units → stroke = lineWidth·s), color text. Strokes: round cap, round join. Coordinates in viewBox units (y down):

| glyph | geometry |
|---|---|
| search | stroke ellipse rect(4,4,14,14); line (16.5,16.5)→(21,21) |
| home | polyline (3,10.5)(12,3)(21,10.5); polyline (5,9.5)(5,21)(19,21)(19,9.5) |
| settings | lines (4,8)-(20,8), (4,16)-(20,16); filled dots r2.3 at (9,8),(15,16) |
| globe | stroke ellipse (3,3,18,18); line (3,12)-(21,12); stroke ellipse (8,3,8,18) |
| mic | stroke roundrect (9,2,6,11) r3; path M5,11 L5,12 Q(12,20.5)→(19,12) L19,11; line (12,18.5)-(12,22); line (8.5,22)-(15.5,22) |
| pause | filled roundrects (7.5,5,3.4,14) r1.5 and (13.1,5,3.4,14) r1.5 |
| play | filled triangle (8,5)(19,12)(8,19) |
| download | lines (12,3)-(12,15); polyline (7,11)(12,16)(17,11); (4,20)-(20,20) |
| check | polyline (5,12)(10,17)(20,6) |
| close | (6,6)-(18,18), (18,6)-(6,18) |
| minus | (6,12)-(18,12) |
| copy | stroke roundrect (9,9,12,12) r2; path M15.5,5 L7,5 Q(4.5,5)→(4.5,7.5) L4.5,15.5 |
| chevronRight | polyline (9,6)(15,12)(9,18) |
| trash | (3,6)-(21,6); polyline (8,6)(8,4)(16,4)(16,6); polyline (18.5,6)(17.5,20.5)(6.5,20.5)(5.5,6); (10,11)-(10,17); (14,11)-(14,17) |
| sparkle | filled closed polygon (12,2.5)(13.7,10.3)(21.5,12)(13.7,13.7)(12,21.5)(10.3,13.7)(2.5,12)(10.3,10.3) |
| waves | filled dot r2.4 at (12,12); stroked arcs center (12,12): r5 −50°→50°, r5 130°→230°, r9.5 −50°→50°, r9.5 130°→230° (SwiftUI `addArc clockwise:false` in y-down space = visually clockwise; arcs are right and left brackets around the dot) |
| lock | stroke roundrect (5,11,14,10) r2.5; path M8,11 L8,8 Q(12,2.5)→(16,8) L16,11; filled dot r1.5 at (12,15.5) |
| bolt | filled polygon (13,2)(3,14)(12,14)(11,22)(21,10)(12,10) |
| file | stroke roundrect (5,3,14,18) r2.5; polyline (14,3)(14,8)(19,8) |
| arrowRight | (4,12)-(20,12); polyline (13,5)(20,12)(13,19) |

Rounded rects: `cornerSize` = circular radius. Port: render as SVG paths (e.g. generate `M…` strings) with the same stroke params.

SF Symbols used anywhere in the app (must be supplied as vector assets in Rust, or via `NSImage(systemSymbolName:)` if using AppKit): `arrow.clockwise` (model-card retry, `.system(12, .semibold)`), `waveform` / `waveform.circle.fill` (menu bar status item, EmberApp.swift:89), `sun.max`, `moon`, `laptopcomputer` (theme segment, `.system(12.5, .medium)`, SettingsView.swift:551). `.help(...)` tooltips exist elsewhere (LiveOverlay).

### 7.4 EmberDialog (EmberDialog.swift:8-106)
Overlay: full-window black α .5 backdrop; tap backdrop → cancel. Card centered, width 420, bg surface2, 1pt border, r 14, shadow black .5 r35 y24.
- Header HStack(top, spacing 14), padding h24 t24 b20:
  - Tone tile 40×40, r11, bg toneBg, icon size 19 lw 1.8 color toneColor. Tones: danger → trash / rec / `#EF4444`α.13; warning → sparkle / warn / `#F59E0B`α.14; info → sparkle / accent / accentWeak.
  - VStack(leading, spacing 6): title `semibold(16.5)` tracking −0.16 text; message `regular(13.5)` lineSpacing 2 text2 (wraps).
  - Spacer; close button: EmberIcon close 16 lw2 text3 (16×16 hit area), press style, hand cursor.
- Footer HStack(spacing 9) right-aligned, padding h24 v14, 1pt top hairline `border`:
  - Cancel: `medium(13.5)` text, px16, H38, 1pt borderStrong r11 outline, transparent bg; Esc.
  - Confirm: `semibold(13.5)` white, px18, H38, bg toneColor, r11; Return.
- No hover overlays on these buttons (only cursor + press).
- Appear/disappear: host animates with easeInOut 0.18 (default transition = opacity).

### 7.5 RenameDialog (EmberDialog.swift:109-173)
Same shell (420, surface2, border, r14, shadow, backdrop tap = cancel). Body VStack(leading, spacing 14) padding h24 t24 b20: title `semibold(16.5)` (no tracking); TextField plain, `regular(14)` text, px14, H42, bg surface, **1.5pt accent border** (always, focus or not), r11. Initial text = current name. Footer identical to 7.4 with confirm bg = accent; confirm returns text trimmed of spaces (`.whitespaces`, not newlines). [INFERENCE] field auto-focus is not set in DS — check call site.

### 7.6 EmberModelCard (EmberModelCard.swift)
State mapping (`ModelCardState.from`): downloading(p) → downloading(p); ready → selected if selected else ready; failed → failed; absent → download.
- Layout: HStack(top, spacing 18), padding h20 v18; bg accentWeak if selected else surface2; 1pt border: failed → rec α.4, selected → accent, else border; r14; animation easeInOut 0.28 on state.
- Left VStack(leading, spacing 7):
  1. HStack(spacing 9): name `semibold(15)` tracking −0.15 text; optional badge: `mono(9.5)` tracking 0.76 UPPERCASED accentText, padding h8 v3, bg accentWeak, r6; status label; Spacer.
     - Status (ready/selected): HStack(5) good dot 6×6 + `regular(11)` good text key `model.ready` / `model.selected`. Failed: rec dot + `model.failed` in rec. Else none.
  2. If failed and errorText non-empty: `regular(12.5)` lineSpacing 2 rec, max 2 lines. Else desc: `regular(13)` lineSpacing 2 text2, wraps unlimited.
  3. meta: `mono(11.5)` text3, top padding 2.
- Right control:
  - download: HStack(7) [download icon 14 lw1.8 text + `model.download` `medium(13)` text], px14 H34 bg surface 1pt border r11; press + emberHover(r11).
  - downloading(p): VStack(trailing, 7): text `mono(12)` accentText = if totalMB>0 `"{done} / {total} MB · {pct}%"` (unit `МБ` when UI language is ru; done = round(p·total), pct = floor(p·100)) else `model.downloading` with `{p}`=`"{pct}%"`; progress bar width 128: track capsule surface H5, fill capsule accent width max(4, 128·p) H5. No animation on bar besides card's 0.28 easeInOut.
  - failed: HStack(7) SF `arrow.clockwise` 12 semibold rec + `model.retry` `medium(13)` rec, px14 H34, bg rec α.10, 1pt rec α.45 border, r11; press + emberHover; transition opacity+scale 0.94.
  - ready: `model.select` `medium(13)` text, px16 H34, 1pt borderStrong r11 outline; press + emberHover.
  - selected: Circle 26 accent with white check 14 lw 2.6 (not a button).

### 7.7 RecordingBadge (EmberStatusBadge.swift)
Capsule H34 px14, bg rec α.12, fg rec. HStack(9): dot 9×9 rec with recPulse; label `medium(13)`; timecode `mono(13)`.

### 7.8 Equalizer (Equalizer.swift)
15 bars, HStack(center, spacing 3), frame H40. Bar = capsule width 3; height = 6 + clamp(level,0,1)·34 (6…40); fill accent opacity 1. Paused: all bars H4, fill warn, opacity 0.6. Missing levels = 0. No implicit animation (driven by level updates).

### 7.9 LanguageChip (LanguageChip.swift)
Borderless `Menu` (indicator hidden, fixedSize). Label HStack(7): globe 14 lw1.8 text2 + current `nativeName` `regular(13)` text2; px14 H34; 1pt border r9; emberHover(r9). Menu items: native names in order English, Русский, 简体中文 → `setLanguage`. Rust: native `NSMenu` popup anchored at chip.

### 7.10 Onboarding indicators (OnboardingIndicators.swift)
- **OnboardingDots(active, total=3, label?)**: HStack(8); capsules H6, width 18 (active, accent) / 6 (others, borderStrong); spring(0.4, 0.85) on active; optional label `mono(11)` tracking 0.66 text3 leading padding 6.
- **OnboardingCTA(title)**: full width H46, bg accent r11, HStack(9) [`medium(15)` white + arrowRight 16 lw2 white], glow (.3, r24, y8); press + cursor; no hover overlay.
- **OnboardingFooter**: HStack padding h80 v18, top 1pt border hairline. Back: `medium(14)` text2 px18 H42 1pt border r11 transparent. Center: dots if showDots (Spacers both sides). Next: HStack(8) [`medium(14)` + icon check (if finish) or arrowRight, size15 lw2 white], px22 H42 bg accent r11, opacity 0.45 when disabled (and non-interactive). No glow on Next.

### 7.11 EmberToast (EmberToast.swift + CORE/Toast/ToastInfo.swift)
- Model: `ToastInfo{id: UUID, text, tone: info|good|warn|error}`, equality by id only.
- View: HStack(10): dot 8×8 (info accent, good good, warn warn, error rec) + text `medium(13.5)` text; padding h16 v12; bg surface2; 1pt border r12; shadow black .35 r22 y10. Width hugs content (no max width set).
- Behavior (App/Sources/AppModel.swift:170-177, AppShell.swift:54-61): single slot — **no stacking**; a new toast replaces the current one and restarts the timer. Auto-dismiss after **2.6 s**. Placement: bottom-center of main window, 28pt above bottom edge, overlaid above everything (incl. dialogs). Transition: move from bottom edge + opacity, spring(0.4, 0.85). Replacement with a new id = old slides out while new slides in. Not clickable/dismissable. Texts from `toast.*` keys (48 keys).

### 7.12 SageGlowButton (SageGlowButton.swift)
Capsule H30 px13; content HStack(7): brand dot 6×6 + title `medium(12.5)` brand color, single line, no truncation.
- brand = `#4CC38A` dark / `#16895A` light; glint = white α .95 (dark) / brand α .45 (light).
- Fill: surface α 0.65 (idle) / 1.0 (hover).
- Border = 3 stacked capsule strokes with the same AngularGradient (center, start angle = rotation): stops brand@0, brand α.6@0.22, glint@0.5, brand α.6@0.78, brand@1.
  1. `stroke` (centered) lw 3, Gaussian blur radius 6, opacity 0.55 idle / 0.8 hover.
  2. `stroke` lw 1.6, blur 2, opacity 1.
  3. `strokeBorder` (inset) lw 1.
- Rotation 0→360° linear 3 s loop (glint orbits clockwise in screen space). Hover anim easeInOut 0.2. Hand cursor. No press scale (plain style). Blurs extend outside the frame (not clipped).

## 8. Localization (CORE/Localization)

- Languages `AppLanguage`: `en` (English, en-US, 🇬🇧), `ru` (Русский, ru-RU, 🇷🇺), `zh` (简体中文, zh-CN, 🇨🇳) (Localization.swift:4-35).
- Storage: UserDefaults `ember.language`. First launch with no key: pick from `Locale.preferredLanguages.first` — prefix `ru` → ru, `zh` → zh, else en — and **persist immediately** (Localization.swift:52-64). `AppLanguage.current` reads key, default en.
- Strings: one in-code Swift dictionary per language, `LocalizedStrings.{en,ru,zh}` (LocalizedStrings.swift:30, 289, 550) — no .strings/.xcstrings files. **252 keys per language** (756 entries total; all three tables have the same count). Keys are dotted namespaces; counts per prefix (across all 3 langs): settings 279, onb 84, meeting 51, model 49, toast 48, update 39, common 39, sidebar 21, menubar 21, dialog 21, models 18, processing 15, home 15, speaker 12, nav 9, editor 9, whatsnew 6, transcript 6, overlay 6, ctx 6, recording 3, app 3 (divide by 3 per language).
- Lookup `t(key)`: current lang → en → key literal. `t(key, args)`: replaces `{name}` placeholders (plain string replace, all args). `LocalizedStrings.current(key)` for non-view code reads persisted language. Helper `transcriptionModelDescription` composes `model.tinyasr.desc`, `model.gigaam.desc + " · " + model.ramHint{g}`.
- Instant switch: `LocaleManager` is an `ObservableObject` injected at root; `setLanguage` sets `language` inside `withAnimation(.easeInOut(0.3))` (text crossfades) and persists. All views re-read `t()`; no restart. On change, templates reload (EmberApp.swift:80). Non-view strings (menubar, toasts, notifications) read persisted value on next build.
- Port: embed the three tables (generate from Swift source with a script) into a Rust `phf`/`HashMap`; keep fallback chain and `{x}` interpolation; locale-reactive signal at root.

## 9. App icon (App/Resources/Assets.xcassets/AppIcon.appiconset)
Only asset in the catalog. Files: `ic_16.png` 16², `ic_32.png` 32², `ic_64.png` 64², `ic_128.png` 128², `ic_256.png` 256², `ic_512.png` 512², `ic_1024.png` 1024². Mapping: 16@1x ic_16, 16@2x ic_32, 32@1x ic_32, 32@2x ic_64, 128@1x ic_128, 128@2x ic_256, 256@1x ic_256, 256@2x ic_512, 512@1x ic_512, 512@2x ic_1024. Rust build: `iconutil -c icns` from an `.iconset` (names `icon_16x16.png`, `icon_16x16@2x.png`, …) → `AppIcon.icns`, `CFBundleIconFile` in Info.plist (Info.plist currently has no explicit icon key; actool injected it).

## 10. Window-level facts relevant to the DS
Main window: `Window("Ember", id:"main")`, `.windowStyle(.hiddenTitleBar)`, min 920×600, `.windowResizability(.contentMinSize)` (EmberApp.swift:65-84). Menu bar extra icon SF `waveform` / `waveform.circle.fill` when recording.

---

## Port risks / hard parts
1. Dynamic appearance: tokens must resolve per window effective appearance and re-resolve on system theme change in `auto`.
2. SwiftUI springs (response/damping) and `shadow(radius:)` blur semantics must be converted; shadows/glows will look off without a matched Gaussian σ.
3. Font metrics: SwiftUI line height for Geist with `lineSpacing` + `tracking`; fractional point sizes; text rendering differences (CoreText vs. Skia/cosmic-text) are the biggest pixel-fidelity risk.
4. SageGlowButton needs angular (conic) gradient strokes + blur outside bounds.
5. ShimmerSweep needs masking to the content's alpha (not its bounds).
6. Native `Menu` (LanguageChip) and SF Symbols (`arrow.clockwise`, `waveform`, `sun.max`, `moon`, `laptopcomputer`) — need NSMenu / NSImage(systemSymbolName:) interop or vector replicas.
7. Hover cursor push/pop balancing; `Color.primary` semantics for hover overlay.
8. Accent change rebuilds the whole tree (`.id`) — decide whether to replicate state reset.

## Open questions
- Does any call site set focus on RenameDialog's TextField / use a focus ring? (check Meetings spec)
- Exact Geist version (bundled TTFs should simply be copied — use the same files).
- Whether the toast should be bounded in width for long texts (currently unbounded single-line hug; long text wraps only if window constrains).

## Behavioral test checklist
- [ ] Theme light/dark/auto: every token matches table; auto follows system live switch; persisted `ember.theme`; default auto.
- [ ] Each of 6 accents recolors accent, accentText (dark/light variants), accentWeak α .13/.10, glows, toggle, dots, model card, swatch ring; persisted `ember.accent`; unknown id → ember.
- [ ] Fonts: all 7 faces render; no fallback to SF anywhere except listed SF call sites.
- [ ] EmberButton: 3 kinds × enabled/disabled × hover/pressed; cursor; glow only for enabled primary; full-width variant; custom height 38.
- [ ] Toggle 44×24 animation spring, knob positions.
- [ ] All 20 EmberIcon glyphs at 14/16/19 px compared to Swift rendering.
- [ ] EmberDialog 3 tones; backdrop tap, ✕, Esc cancel; Return confirm; rename trims whitespace.
- [ ] Model card 5 states incl. MB/МБ text, percent, 4pt min bar, failed error text 2 lines, retry hover.
- [ ] RecordingBadge pulse 1.4s; Equalizer levels and paused amber state.
- [ ] LanguageChip menu switches language instantly with 0.3s crossfade; first-launch language detection; fallback to en then key.
- [ ] Onboarding dots/CTA/footer, disabled Next at 0.45 opacity.
- [ ] Toast tones, 2.6s dismiss, replacement resets timer, bottom 28pt, slide+fade.
- [ ] SageGlowButton rotation 3s, hover fill/glow change, light/dark brand.
- [ ] Animations: recPulse, caretBlink, softPulse, haloPulse, shimmerSweep timings.
- [ ] App icon all sizes in Finder/Dock.

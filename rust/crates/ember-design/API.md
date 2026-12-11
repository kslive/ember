# ember-design — API (owner: DesignSystem, ticket T11)

Port of `native/Modules/Core/DesignSystem/**` (+ colour part of `Core/Theme/AppTheme.swift`) on top of
`ember-ui`. Theme/accent **state** lives in `ember-core` (`ThemeManager`, `AccentPreset`, re-exported
here); this crate only reads `AccentPreset::current()` while building views, exactly like Swift reads
`AccentPreset.current` in every `body`.

```rust
use ember_design::prelude::*;   // tokens, modifiers (DesignExt), components
use ember_ui::prelude::*;
```

Spec: `docs/rust-port/specs/01-design-system.md`. Every value below is copied from the Swift source.

## 1. Tokens

| SwiftUI | ember-design |
|---|---|
| `EmberColor.bg / surface / surface2 / text / text2 / text3` | `EmberColor::BG / SURFACE / SURFACE2 / TEXT / TEXT2 / TEXT3` (`Color::dynamic` dark/light sRGB pairs) |
| `EmberColor.border / borderStrong / rec / good / warn` | `EmberColor::BORDER / BORDER_STRONG / REC / GOOD / WARN` |
| `EmberColor.accent / accentText / accentWeak` | `EmberColor::accent() / accent_text() / accent_weak()` (read `AccentPreset::current()`; `*_of(preset)` for an explicit preset, e.g. swatches) |
| `Color(hex: "F97316", opacity: .5)` | `Color::hex("F97316").opacity(0.5)` (ember-ui) |
| `EmberRadius.sm / md / lg / pill` | `EmberRadius::SM (8) / MD (11) / LG (14) / PILL (999)` |
| `EmberType.display()` / `display(40)` | `EmberType::display_default()` / `EmberType::display(40.0)` (Geist-Light) |
| `EmberType.regular / medium / semibold / bold(size)` | `EmberType::regular / medium / semibold / bold(size)` |
| `EmberType.mono(12)` / `mono(12, weight: .medium)` | `EmberType::mono(12.0)` / `EmberType::mono_weight(12.0, MonoWeight::Medium)` |
| `EmberFonts.register()` | `EmberFonts::register()` (idempotent; returns the registration result) |
| `AccentPreset.current`, `.all`, `ThemeManager` | `ember_design::{AccentPreset, ThemeManager, AppTheme}` (from ember-core) |

Accent change: `ThemeManager::set_accent(p)` then `ember_ui::invalidate()` — the next render reads the
new preset (Swift rebuilt the tree with `.id(accentId)`; a live recolour is allowed by the spec).
Theme: map `AppTheme::color_scheme()` to `ember_ui::app::set_appearance(..)`.

## 2. Modifiers (`DesignExt`, on every view)

| SwiftUI | ember-design |
|---|---|
| `.emberAccentGlow()` / `.emberAccentGlow(.3, radius: 24, y: 8)` | `.ember_accent_glow_default()` / `.ember_accent_glow(0.3, 24.0, 8.0)` |
| `.recPulse()` | `.rec_pulse()` (opacity 1↔.35, easeInOut .7 autoreverse) |
| `.caretBlink()` | `.caret_blink()` (0↔1, easeInOut .5) |
| `.softPulse()` | `.soft_pulse()` (scale .94↔1.14, opacity .55↔1, easeInOut 1.5) |
| `.haloPulse(color: c)` / `(color:, maxScale:)` | `.halo_pulse_default(c)` / `.halo_pulse(c, max)` (behind content; easeInOut 1.8 autoreverse) |
| `.shimmerSweep()` | `.shimmer_sweep()` (linear 1.3 s loop, masked to content); frozen frame: `shimmer_overlay(view, phase)` |
| `.hoverCursor()` | `.hover_cursor()` (pointing hand, balanced push/pop) |
| `.onHoverState($b)` | `.on_hover_state(binding)` |
| `.emberHover()` / `.emberHover(cornerRadius: 11)` | `.ember_hover_default()` / `.ember_hover(11.0, 0.06)`; `.ember_hover_forced(r, i, Some(true))` pins the state |
| `.buttonStyle(EmberPressStyle())` | `.button_style(press_style(None))` (scale .975, spring .25/.72); `press_style(Some(true))` pins `isPressed`; `press_body(label, pressed)` is the raw body |

Constants: `PRESS_SPRING`, `PRESS_SCALE`, `HOVER_DURATION` (effects), `TOGGLE_SPRING`, `TOAST_SPRING`,
`DOTS_SPRING`, `DIALOG_ANIMATION_DURATION`, `EQUALIZER_BAR_COUNT`, `SAGE_BRAND`.

`Interaction { hover: Option<bool>, pressed: Option<bool> }` (`LIVE`, `HOVER`, `PRESSED`) pins hover/press
for previews and the visual-diff catalog; app code never sets it.

## 3. Components

| SwiftUI | ember-design |
|---|---|
| `EmberIcon(.trash, size: 19, lineWidth: 1.8, color: c)` | `EmberIcon::with(Glyph::Trash, 19.0, 1.8, c)` or `EmberIcon::new(Glyph::Trash).size(19.0).line_width(1.8).color(c)` (defaults 16 / 1.8 / text). `Glyph::ALL` = the 20 glyphs; `glyph_ops(g)` = exact 24×24 geometry |
| `EmberButton("OK", kind: .secondary, fullWidth: true, height: 38) { … }` | `EmberButton::new("OK", f).kind(EmberButtonKind::Secondary).full_width(true).height(38.0)`; disabled via `.disabled(true)` on it/ancestor |
| `EmberToggle(isOn: $x)` | `ember_toggle(x.binding())` |
| `EmberDialog(tone:title:message:confirmLabel:cancelLabel:onConfirm:onCancel:)` | `ember_dialog(DialogTone::Danger, title, message, confirm, cancel, on_confirm, on_cancel)` (backdrop + card, Esc/Return); card only: `ember_dialog_card(..)` |
| `RenameDialog(initial:title:confirmLabel:cancelLabel:onConfirm:onCancel:)` | `rename_dialog(initial, title, confirm, cancel, \|text\| .., on_cancel)` (text trimmed with `trim_whitespaces`) |
| `EmberModelCard(name:desc:meta:badge:state:totalMB:errorText:onAction:)` + `@EnvironmentObject locale` | `EmberModelCard::new(name, desc, meta, state, language, on_action).badge(Some(..)).total_mb(mb).error_text(Some(..))` |
| `ModelCardState.from(state, selected:)` | `ModelCardState::from(&ModelDownloadState, selected)` |
| `RecordingBadge(label:timecode:)` | `recording_badge(label, timecode)` |
| `EmberToast(info:)` | `ember_toast(&ToastInfo)` (banner only; shell places it bottom 28 pt, `move(Bottom)+opacity`, `TOAST_SPRING`, 2.6 s) |
| `Equalizer(levels:paused:)` | `equalizer(&levels, paused)` |
| `LanguageChip()` | `language_chip(locale.language, \|lang\| with_animation(Animation::ease_in_out(0.3), \|\| locale.set_language(lang)))` |
| `OnboardingDots(active:total:label:)` | `onboarding_dots(active, total, label)` |
| `OnboardingCTA(title) { … }` | `onboarding_cta(title, f)` |
| `OnboardingFooter(backTitle:onBack:dotsActive:dotsTotal:nextTitle:nextIsFinish:nextEnabled:showDots:onNext:)` | `OnboardingFooter::new(back, on_back, dots_active, next, on_next)` + struct-update for `dots_total`, `next_is_finish`, `next_enabled`, `show_dots` |
| `SageGlowButton(title) { … }` | `sage_glow_button(title, f)`; frozen frame `sage_glow_body(title, scheme, rotation_deg, hovering)` |

All builders implement `IntoView` (or return `View`), so they compose with every ember-ui modifier.

## 4. Verification

* SwiftUI references: `rust/tools/swiftui-ref` compiles the ORIGINAL `Core` + `DesignSystem` sources as
  modules (`build.sh`) and renders `ds_*` cases (`Sources/CasesDesign.swift`; forced-state replicas
  for hover/press/animation frames in `CasesDesignSupport.swift`).
* Rust mirror: `crates/ember-visual-diff/src/catalog/design.rs` (same names/sizes/schemes).
* `cargo test -p ember-design` — state mapping, download text, whitespace trimming.

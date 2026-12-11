# ember-ui — API contract (owner: UIEngine, ticket T10)

SwiftUI-shaped declarative UI for the Ember port, rendered into retained Core Animation layer trees
inside AppKit views, with SwiftUI's layout algorithm, Core Text text, CA animations and real AppKit
controls. Everything is **main-thread only** (`!Send` types); services hop to main with
`ember_platform::main_thread::run_on_main` and then call `ember_ui::invalidate()` or `State::set`.

`use ember_ui::prelude::*;` brings every name below into scope.

Status legend: ✅ implemented + covered by the gallery/tests, 🟡 implemented, not pixel-verified yet.
(Status columns are updated as work lands; the signatures are the contract.)

---

## 1. Mental model

```rust
use ember_ui::prelude::*;

struct Model { on: State<bool> }

fn card(m: &Model) -> View {
    VStack::new(views![
        Text::new("Планёрка · Sprint review")
            .font(Font::custom("Geist-SemiBold", 23.0)).tracking(-0.46),
        HStack::new(views![
            Text::new("Живой контекст").font(Font::custom("Geist-Medium", 14.0)),
            Spacer::new(),
            toggle(m.on.binding()),
        ]).padding_edges(Edges::TOP, 18.0),
    ])
    .alignment(HAlign::Leading).spacing(0.0)
    .padding_edges(Edges::HORIZONTAL, 24.0)
    .frame(FrameSpec::fixed(420.0, 236.0).alignment(Alignment::TOP_LEADING))
    .background(RoundedRectangle::new(14.0).continuous().fill(Color::hex("#1C1C1F")))
    .shadow(Color::hex("#F97316").opacity(0.3), 22.0, 0.0, 8.0)
}
```

* A **`View`** is an immutable, cheaply clonable (`Rc`) description. The app rebuilds the whole
  description of a window from a root closure on every update; the engine lays it out with
  SwiftUI's algorithm and **reconciles** it against the retained layer/NSView tree (identity =
  structural position + explicit ids), animating differences.
* **Updates**: any `State::set` / `Binding::set` / `invalidate()` marks every host dirty; one
  coalesced re-render happens on the next run-loop turn (CFRunLoop observer, before waiting).
* **Animations**: `with_animation(anim, || state.set(..))` (transaction) or
  `.animation(anim, value)` on a subtree (animates that subtree when `value`'s hash changes).

## 2. SwiftUI → ember-ui translation table

| SwiftUI | ember-ui |
|---|---|
| `VStack(alignment: .leading, spacing: 6) { a; b }` | `VStack::new(views![a, b]).alignment(HAlign::Leading).spacing(6.0)` |
| `HStack(alignment: .top / .firstTextBaseline, spacing: 8)` | `HStack::new(..).alignment(VAlign::Top / VAlign::FirstTextBaseline).spacing(8.0)` |
| `ZStack(alignment: .bottom) { … }` | `ZStack::new(..).alignment(Alignment::BOTTOM)` |
| `LazyVStack(alignment:spacing:)` | `LazyVStack::new(..).alignment(..).spacing(..)` (lazy layer materialisation inside `ScrollView`) |
| `Spacer()`, `Spacer(minLength: 0)` | `Spacer::new()`, `Spacer::min_length(0.0)` |
| `Divider()` | `Divider::new()` |
| `Group { … }`, `ForEach(items, id: \.id) { … }` | `Group::new(views![..])`, `ForEach::new(items, \|it\| id, \|it\| view)` (flattened into the parent stack, child identity = id) |
| `EmptyView()`, `if cond { v }` | `EmptyView::new()`, `cond.then(\|\| v)` / `Option<impl IntoView>` |
| `Color.clear`, `Color(hex:)`, `Color.white.opacity(.5)` | `Color::CLEAR`, `Color::hex("#F97316")`, `Color::WHITE.opacity(0.5)` (sRGB) |
| dynamic `NSColor(name:dynamicProvider:)` | `Color::dynamic(light, dark)` (resolved per host effective appearance) |
| `Color.primary` | `Color::PRIMARY` (= `NSColor.labelColor` per appearance) |
| `Text("…")`, `Text(a) + Text(b)` | `Text::new("…")`, `Text::new(a) + Text::new(b)` (spans) |
| `Text(AttributedString(markdown:, .inlineOnlyPreservingWhitespace))` | `Text::markdown_inline(s)` |
| `.font(.custom("Geist-Medium", fixedSize: 13))` | `.font(Font::custom("Geist-Medium", 13.0))` |
| `.font(.system(size: 12, weight: .semibold))` | `.font(Font::system(12.0, FontWeight::Semibold))` |
| `.foregroundStyle(c)` / `.foregroundColor(c)` | `.foreground(c)` (any `Paint`) |
| `.tracking(x)` / `.kerning(x)` | `.tracking(x)` / `.kerning(x)` |
| `.lineSpacing(x)` | `.line_spacing(x)` |
| `.lineLimit(n)` | `.line_limit(Some(n))` |
| `.multilineTextAlignment(.center)` | `.multiline_text_alignment(TextAlignment::Center)` |
| `.truncationMode(.middle)` | `.truncation_mode(TruncationMode::Middle)` |
| `.textCase(.uppercase)` | `.text_case(Some(TextCase::Uppercase))` |
| `.bold()`, `.italic()` | `.bold()`, `.italic()` |
| `.textSelection(.enabled)` | `.text_selection(true)` |
| `Rectangle()`, `RoundedRectangle(cornerRadius: r)`, `RoundedRectangle(cornerRadius: r, style: .circular)`, `Capsule()`, `Circle()`, `Ellipse()` | `Rectangle::new()`, `RoundedRectangle::new(r)` (continuous, SwiftUI's default), `RoundedRectangle::new(r).circular()`, `Capsule::new()` (continuous; `.circular()`), `Circle::new()`, `Ellipse::new()` |
| `Path { p in p.move(to:); p.addLine(to:); p.addQuadCurve(..); p.addArc(..); p.addRoundedRect(..); p.addEllipse(in:) }` | `Path::build(\|p\| { p.move_to(..); p.line_to(..); p.quad_to(..); p.add_arc(..); p.add_rounded_rect(..); p.add_ellipse(..); })` |
| `shape.fill(style)` | `shape.fill(paint)` |
| `shape.stroke(style, lineWidth:)` / `StrokeStyle(lineWidth:lineCap:lineJoin:dash:)` | `shape.stroke(paint, StrokeStyle::width(w))` / `StrokeStyle { line_width, line_cap, line_join, dash, dash_phase }` |
| `shape.strokeBorder(style, lineWidth:)` | `shape.stroke_border(paint, w)` (inset by w/2, stays inside the frame) |
| `shape.trim(from:to:)` | `shape.trim(from, to)` |
| `LinearGradient(colors:/stops:, startPoint:, endPoint:)` | `LinearGradient::new(Gradient::colors(..)/stops(..), UnitPoint::LEADING, UnitPoint::TRAILING)` |
| `RadialGradient(colors:, center:, startRadius:, endRadius:)` | `RadialGradient::new(gradient, UnitPoint::new(0.36, 0.30), 1.0, 64.0)` |
| `AngularGradient(stops:, center:, angle:)` | `AngularGradient::new(gradient, UnitPoint::CENTER, Angle::degrees(a))` |
| `Image(systemName: "waveform")` (+ `.font(.system(size:weight:))`) | `Image::system("waveform")` — SF Symbol via `NSImage(systemSymbolName:)`, size/weight from the font, tint from foreground |
| `Canvas { ctx, size in … }` | `Canvas::new(\|ctx: &mut GraphicsContext, size: Size\| …)` (`ctx.fill(&path, paint)`, `ctx.stroke(&path, paint, style)`, `ctx.transform(..)`) |
| `ScrollView { … }.scrollIndicators(.never)` | `ScrollView::vertical(content).shows_indicators(false)` (real `NSScrollView`, native elastic physics) |
| `ScrollViewReader { proxy in … proxy.scrollTo(id, anchor: .bottom) }` | `let proxy = scope.scroll_proxy();` `ScrollView::vertical(..).reader(&proxy)`; `proxy.scroll_to(id, Some(UnitPoint::BOTTOM))` (animated if inside `with_animation`) |
| `GeometryReader { geo in … }` | `GeometryReader::new(\|geo: &GeometryProxy\| …)` (`geo.size()`, `geo.frame_in(CoordinateSpace::Global/Named("split"))`) |
| `ViewThatFits(in: .vertical) { a; b }` | `ViewThatFits::new(Axes::VERTICAL, views![a, b])` |
| background `GeometryReader` + `PreferenceKey` + `.onPreferenceChange` | `.on_geometry_change(\|size\| …)` (reported after layout, on the next turn — same 1-pass lag as preferences) |
| `.coordinateSpace(name: "split")` | `.coordinate_space("split")` |
| `.padding()`, `.padding(8)`, `.padding(.horizontal, 24)`, `.padding(EdgeInsets)` | `.padding_default()`, `.padding(8.0)`, `.padding_edges(Edges::HORIZONTAL, 24.0)`, `.padding_insets(EdgeInsets)` |
| `.frame(width:height:alignment:)` | `.frame(FrameSpec::fixed(w, h))`, `.width(w)`, `.height(h)`, `FrameSpec::new().width(w).alignment(a)` |
| `.frame(minWidth:idealWidth:maxWidth:minHeight:…, alignment:)` | `.frame(FrameSpec::new().min_width(..).max_width(f64::INFINITY).alignment(..))`; shorthand `.max_width_infinity()` |
| `.fixedSize()`, `.fixedSize(horizontal: false, vertical: true)` | `.fixed_size()`, `.fixed_size_axes(false, true)` |
| `.layoutPriority(1)` | `.layout_priority(1.0)` |
| `.offset(x:y:)` | `.offset(x, y)` |
| `.position(x:y:)` | `.position(x, y)` |
| `.background(view, alignment:)`, `.background(Color)` | `.background(view)`, `.background_aligned(view, Alignment::TOP)` |
| `.overlay(view, alignment:)` / `.overlay(alignment:) { … }` | `.overlay(view)`, `.overlay_aligned(view, Alignment::BOTTOM)` |
| `.opacity(x)` | `.opacity(x)` |
| `.scaleEffect(s)`, `.scaleEffect(s, anchor:)` | `.scale_effect(s)`, `.scale_effect_anchor(sx, sy, anchor)` |
| `.rotationEffect(.degrees(a), anchor:)` | `.rotation_effect(Angle::degrees(a))`, `.rotation_effect_anchor(a, anchor)` |
| `.shadow(color:radius:x:y:)` | `.shadow(color, radius, x, y)` (radius maps 1:1 to `CALayer.shadowRadius`; on a non-composited container drawn per child like SwiftUI — children shadow onto the card, clips don't clip shadows; `.compositing_group()` shadows the composite) |
| `.blur(radius:)` | `.blur(r)` (`CIGaussianBlur` layer filter) |
| `.clipShape(shape)`, `.clipped()`, `.cornerRadius(r)` | `.clip_shape(shape)`, `.clipped()`, `.corner_radius(r)` |
| `.mask(view)` / `.mask { … }` | `.mask(view)` |
| `.compositingGroup()`, `.drawingGroup()` | `.compositing_group()`, `.drawing_group()` |
| `.zIndex(z)` | `.z_index(z)` |
| `.contentShape(shape)` | `.content_shape(shape)` |
| `.allowsHitTesting(false)` | `.allows_hit_testing(false)` |
| `.disabled(b)` / `@Environment(\.isEnabled)` | `.disabled(b)` / `Env::is_enabled()` inside `env_reader` |
| `.id(x)` | `.id(x)` (any `Hash`) |
| `.equatable()` | `.equatable(hash)` (skip re-layout of the subtree while `hash` is unchanged — optional optimisation) |
| `.transition(.opacity.combined(with: .scale(scale: 0.97)))` | `.transition(Transition::opacity().combined(Transition::scale(0.97)))` |
| `.transition(.move(edge: .bottom))`, `.offset(x:)`, `.scale(scale:anchor:)`, `.asymmetric(insertion:removal:)` | `Transition::move_edge(Edge::Bottom)`, `Transition::offset(x, 0.0)`, `Transition::scale_anchor(s, anchor)`, `Transition::asymmetric(ins, rem)` |
| `.contentTransition(.opacity)` | `.content_transition_opacity()` (text content changes under an animation cross-fade — also the default; a re-layout of the same text never does) |
| `.animation(.spring(response: .32, dampingFraction: .7), value: v)` | `.animation(Animation::spring(0.32, 0.7), &v)` |
| `withAnimation(.easeInOut(duration: .3)) { … }` | `with_animation(Animation::ease_in_out(0.3), \|\| { … })` |
| `.linear / .easeIn / .easeOut / .easeInOut(duration:)`, `.default` | `Animation::linear(d) / ease_in(d) / ease_out(d) / ease_in_out(d)`, `Animation::default()` |
| `.repeatForever(autoreverses:)`, `.delay(d)`, `.speed(s)` | `.repeat_forever(autoreverses)`, `.delay(d)`, `.speed(s)` |
| `.matchedGeometryEffect(id:in:)` | `.matched_geometry_effect(id, ns)` with `let ns = scope.namespace();` |
| `@State var x = 0` | `stateful(\|scope\| { let x = scope.state(\|\| 0); … })` → `State<T>` (identity = structural position) |
| `@Binding`, `$x`, `Binding(get:set:)`, `.constant(v)` | `Binding<T>`, `x.binding()`, `Binding::new(get, set)`, `Binding::constant(v)` |
| `@FocusState var f: Bool` + `.focused($f)` | `let f = scope.state(\|\| false);` `.focused(f.binding())` |
| `.onAppear {}` / `.onDisappear {}` | `.on_appear(f)` / `.on_disappear(f)` |
| `.onChange(of: v) { old, new in }` | `.on_change(&v, f)` (fires after the render in which `v`'s hash changed) |
| `.task(id: x) { … }` | `.task(&x, f)` (runs on appear and whenever `x` changes; spawn threads yourself) |
| `.onReceive(Timer.publish(every:))` | `Timer::repeating(interval, f)` (`NSTimer` on the main run loop; cancel on drop) |
| `Button(action:) { label }` | `Button::new(action, label)` |
| `.buttonStyle(.plain)` / custom `ButtonStyle` | `.button_style(ButtonStyle::Plain)` / `ButtonStyle::custom(\|label, pressed\| …)` |
| `.onTapGesture { }`, `.onTapGesture(count: 2) { }` | `.on_tap(f)`, `.on_tap_count(2, f)` |
| `.onHover { inside in }` | `.on_hover(f)` |
| `DragGesture(minimumDistance:coordinateSpace:).onChanged{}.onEnded{}` | `.gesture(DragGesture::new().coordinate_space(..).on_changed(f).on_ended(g))` (`DragValue { location, start_location, translation }`) |
| `.contextMenu { Button(..) }` | `.context_menu(\|\| vec![MenuItem::action("Rename", f), MenuItem::destructive("Delete", g)])` (`NSMenu`) |
| `.help("…")` | `.help("…")` (AppKit tooltip) |
| `NSCursor.pointingHand.push()` / `NSCursor.pop()` | `Cursor::PointingHand.push()` / `Cursor::pop()`; `Cursor::ResizeLeftRight`, `ResizeUpDown`, `Arrow`, `IBeam` |
| `.keyboardShortcut("r", modifiers: .command)` | `.keyboard_shortcut(KeyEquivalent::Char('r'), Modifiers::COMMAND)` |
| `.keyboardShortcut(.cancelAction / .defaultAction)` | `.keyboard_shortcut_cancel()` / `.keyboard_shortcut_default()` |
| `.onKeyPress(.escape) { … }` | `.on_key_press(Key::Escape, \|\| KeyPressResult::Handled)` (focused text field) |
| `NSEvent.addLocalMonitorForEvents(matching: .keyDown)` | `KeyMonitor::local_key_down(\|ev: &KeyEvent\| -> bool /* consumed */)` (removed on drop) |
| `TextField("ph", text: $t).textFieldStyle(.plain)` | `TextField::new("ph", t.binding())` (styled `NSTextField`, Geist font/colour from env, vertical centring, placeholder in env font + `placeholderTextColor`) |
| `SecureField("ph", text: $t)` | `SecureField::new("ph", t.binding())` (`NSSecureTextField`) |
| `.onSubmit { }` | `.on_submit(f)` |
| `Picker(label, selection:) { … }.pickerStyle(.menu)` | `Picker::menu(selection_binding, vec![(value, "Label")])` (`NSPopUpButton`) |
| `Menu { Button.. } label: { … }.menuStyle(.borderlessButton).menuIndicator(.hidden)` | `Menu::new(MenuLabel::text("…").symbol("globe").font(f).color(c), \|\| items).menu_style(MenuStyle::BorderlessButton).menu_indicator(false)` (SwiftUI keeps only text + SF Symbol of the label, see §7a) |
| `.popover(isPresented: $open, arrowEdge: .bottom) { … }` | `.popover(open.binding(), Edge::Bottom, \|\| content)` (`NSPopover`, content hosted by ember-ui) |
| `ProgressView().controlSize(.small)` | `ProgressView::spinner().control_size(ControlSize::Small)` (`NSProgressIndicator`) |
| `NSViewRepresentable` | `NativeView::new(key, make, update)` |
| `WKWebView` editor host (`SummaryWebEditor.swift`) | `WebViewController` + `WebViewHost::new(&controller)` (§7) |
| `NSOpenPanel().runModal()` | `open_panel(&OpenPanelOptions::folder(prompt)) -> Option<Vec<PathBuf>>` |
| `.preferredColorScheme(.dark)` / `@Environment(\.colorScheme)` | `app::set_appearance(Some(ColorScheme::Dark))`, `window.set_appearance(..)` / `env_reader(\|env\| env.color_scheme())` |
| `.ignoresSafeArea()` | `.ignores_safe_area()` (hosts have no safe-area insets except a titled window's titlebar; `fullSizeContentView` windows already lay out under it) |
| `.accessibilityHidden(true)`, `.accessibilityLabel(..)` | `.accessibility_hidden(true)`, `.accessibility_label(..)` (bridged to NSAccessibility, §6 Hosts) |
| `Window("Ember", id: "main")` + `.windowStyle(.hiddenTitleBar)` | `MainWindow::new(&WindowConfig::main_hidden_titlebar("Ember", size, min), &host.ns_view())` (§7) |
| `NSPanel` overlay (`LiveOverlay.swift`) | `OverlayPanel::new(&host.ns_view())` + `.follow_host(&host)` (§7) |
| `MenuBarExtra { … } label: { Image(systemName:) }` | `StatusItem::new()` + `.set_symbol("waveform")` + `.set_menu(\|\| vec![MenuItem..])` |
| `ImageRenderer(content:)` | `snapshot(view, SnapshotOptions { .. }) -> RgbaImage` (§8) |

Anything not in the table is not used by Ember 1.7.1 (inventory: `native/App` + `native/Modules`, see
`PORTING_NOTES.md` §Inventory).

## 3. Value types (`geometry`, `color`, `font`)

```rust
pub struct Point { pub x: f64, pub y: f64 }        // y grows downward (SwiftUI/flipped space)
pub struct Size { pub width: f64, pub height: f64 }
pub struct Rect { pub origin: Point, pub size: Size } // min_x/max_x/mid_x… helpers
pub struct EdgeInsets { pub top: f64, pub leading: f64, pub bottom: f64, pub trailing: f64 }
pub enum Edge { Top, Leading, Bottom, Trailing }
pub struct Edges(u8); // TOP LEADING BOTTOM TRAILING HORIZONTAL VERTICAL ALL, `|`
pub enum Axis { Horizontal, Vertical }  pub struct Axes(u8); // HORIZONTAL VERTICAL BOTH
pub enum HAlign { Leading, Center, Trailing }                       // HorizontalAlignment
pub enum VAlign { Top, Center, Bottom, FirstTextBaseline, LastTextBaseline } // VerticalAlignment
pub struct Alignment { pub h: HAlign, pub v: VAlign } // TOP_LEADING TOP TOP_TRAILING LEADING CENTER TRAILING BOTTOM_LEADING BOTTOM BOTTOM_TRAILING
pub struct UnitPoint { pub x: f64, pub y: f64 }      // ZERO CENTER LEADING TRAILING TOP BOTTOM TOP_LEADING …, UnitPoint::new(x, y)
pub struct Angle;  Angle::degrees(d) / Angle::radians(r)
pub enum ColorScheme { Light, Dark }

pub struct Color;  // sRGB components or appearance-dependent
Color::srgb(r, g, b, a)  Color::hex("#RRGGBB" | "#RRGGBBAA")  Color::rgb8(0xF9, 0x73, 0x16)  Color::white(w, a)
Color::dynamic(light: Color, dark: Color)  Color::CLEAR  Color::WHITE  Color::BLACK  Color::PRIMARY
color.opacity(f)  color.resolve(ColorScheme) -> [f64; 4]

pub struct Gradient { pub stops: Vec<GradientStop> }  Gradient::colors(vec![..])  Gradient::stops(vec![(color, loc)])
pub struct LinearGradient / RadialGradient / AngularGradient   // see table
pub enum Paint { Color(Color), Linear(..), Radial(..), Angular(..), Foreground }  // `impl From<Color/..> for Paint`

pub struct Font;  Font::custom(postscript_name, size)  Font::system(size, FontWeight)  Font::system_mono(size, FontWeight)
font.weight(FontWeight)  font.bold()  font.italic()
pub enum FontWeight { UltraLight, Thin, Light, Regular, Medium, Semibold, Bold, Heavy, Black }
pub fn register_fonts(dir: &Path, names: &[&str]) -> Result<(), String> // CTFontManagerRegisterFontsForURL(.process)
pub fn resources_dir() -> PathBuf   // NSBundle.mainBundle resources, fallback rust/resources (unbundled runs)
```

## 4. Views

All constructors return a builder that implements `IntoView`; every modifier (§5) is available on
anything `IntoView` and returns `View`. `views![a, b, …]` builds `Vec<View>` from heterogeneous items
(each `.into_view()`; `Option` → empty when `None`).

```rust
VStack::new(children)  .alignment(HAlign)  .spacing(f64)          // spacing omitted = SwiftUI default (calibrated)
HStack::new(children)  .alignment(VAlign)  .spacing(f64)
ZStack::new(children)  .alignment(Alignment)
LazyVStack::new(children) .alignment(HAlign) .spacing(f64)         // takes the full proposed width
Spacer::new() / Spacer::min_length(f64)
Divider::new()
Group::new(children)     ForEach::new(iter, |item| id_hash, |item| view)
ForEach::lazy(Rc<[T]>, |&item| id, |&item| view)   // rows built on demand: in a LazyVStack only those near the visible window (long lists)
EmptyView::new()         Color (as a view fills the proposal)
Text::new(s) / Text::verbatim(s) / Text::markdown_inline(s) / Text::spans(vec![TextSpan..])
    + text-local modifiers: .font .foreground .tracking .kerning .bold .italic .underline .strikethrough .baseline_offset
Rectangle / RoundedRectangle(r) [.continuous()] / Capsule / Circle / Ellipse / Path   (Shape)
    shape.fill(paint) .stroke(paint, StrokeStyle) .stroke_border(paint, w) .trim(a, b) .inset(by)  -> View
    a bare shape used as a view is filled with the foreground paint
Image::system(name) / Image::ns_image(Retained<NSImage>) / Image::file(path)   .resizable() .aspect_fit()
Canvas::new(|ctx, size| …)
ScrollView::vertical(content) / ScrollView::horizontal(content)  .shows_indicators(bool) .reader(&ScrollProxy)
GeometryReader::new(|geo| view)
ViewThatFits::new(Axes, children)
Button::new(action: impl Fn() + 'static, label: impl IntoView)
TextField::new(placeholder, Binding<String>) / SecureField::new(placeholder, Binding<String>)
Picker::menu(Binding<T: PartialEq + Clone>, Vec<(T, String)>)
Menu::new(MenuLabel, || Vec<MenuItem>)  .menu_style(MenuStyle) .menu_indicator(bool)
ProgressView::spinner()  .control_size(ControlSize)
NativeView::new(key, make: impl Fn() -> Retained<NSView>, update: impl Fn(&NSView))  .ideal_size(Size)
WebViewHost::new(&WebViewController)
env_reader(|env: &Env| view)      // @Environment reads: color_scheme(), is_enabled(), font()
stateful(|scope: &mut Scope| view)        // @State scope (runs at layout, identity = position); see §6
```

## 5. Modifiers (trait `ViewExt`, blanket for `T: IntoView`)

Layout: `padding`, `padding_default`, `padding_edges`, `padding_insets`, `frame(FrameSpec)`, `width`,
`height`, `max_width_infinity`, `max_height_infinity`, `fixed_size`, `fixed_size_axes`,
`layout_priority`, `offset`, `position`, `background`, `background_aligned`, `overlay`,
`overlay_aligned`, `coordinate_space`, `ignores_safe_area`, `alignment_guide(HAlign|VAlign, f)`.

Text environment: `font`, `foreground`, `tracking`, `kerning`, `line_spacing`, `line_limit`,
`multiline_text_alignment`, `truncation_mode`, `text_case`, `bold`, `italic`, `text_selection`,
`content_transition_opacity`.

Rendering: `opacity`, `scale_effect`, `scale_effect_anchor`, `rotation_effect`, `rotation_effect_anchor`,
`shadow`, `blur`, `clip_shape`, `clipped`, `corner_radius`, `mask`, `compositing_group`,
`drawing_group`, `z_index`, `hidden`.

Identity/animation: `id`, `equatable`, `transition`, `animation`, `matched_geometry_effect`.

Interaction: `on_tap`, `on_tap_count`, `on_hover`, `gesture(DragGesture)`, `context_menu`, `help`,
`content_shape`, `allows_hit_testing`, `disabled`, `button_style`, `keyboard_shortcut`,
`keyboard_shortcut_cancel`, `keyboard_shortcut_default`, `focused`, `on_submit`, `on_key_press`,
`popover`, `cursor(Cursor)` (cursor while hovered, balanced push/pop), `accessibility_hidden`,
`accessibility_label` (see Hosts → Accessibility).

Lifecycle: `on_appear`, `on_disappear`, `on_change`, `task`, `on_geometry_change`, `apply(|v| v)` (custom
`ViewModifier` equivalent), `environment(|env| …)` (e.g. force `color_scheme`).

```rust
pub struct FrameSpec { width, height, min_width, ideal_width, max_width, min_height, ideal_height, max_height: Option<f64>, alignment: Alignment }
FrameSpec::fixed(w, h)  FrameSpec::new().width(w).height(h).min_width(..).max_width(..).alignment(..)
pub struct StrokeStyle { pub line_width: f64, pub line_cap: LineCap, pub line_join: LineJoin, pub miter_limit: f64, pub dash: Vec<f64>, pub dash_phase: f64 }
pub struct Animation;   // linear/ease_in/ease_out/ease_in_out(d), spring(response, damping_fraction),
                        // interpolating_spring(stiffness, damping), default(), .repeat_forever(bool), .repeat_count(n, bool), .delay(d), .speed(s)
pub struct Transition;  // identity, opacity, scale(s), scale_anchor(s, anchor), move_edge(edge), offset(x, y), asymmetric, combined
pub fn with_animation<R>(a: Animation, f: impl FnOnce() -> R) -> R
pub fn without_animation<R>(f: impl FnOnce() -> R) -> R
```

Animation mapping (verbatim CA): `ease_in_out` = `kCAMediaTimingFunctionEaseInEaseOut` (0.42,0,0.58,1),
`ease_in` (0.42,0,1,1), `ease_out` (0,0,0.58,1), `linear`; `spring(r, ζ)` → `CASpringAnimation`
`mass 1, stiffness (2π/r)², damping 4πζ/r, duration = settlingDuration`, retargeted from the
presentation layer; `default()` = SwiftUI macOS 14 `.default` = `spring(0.55, 1.0)`.
Animatable properties: frame (position+bounds), opacity, background/fill/stroke colours, gradient
colours/locations, corner radius, border, shadow (opacity/radius/offset/colour), transform
(scale/rotation/offset), shape paths (same element count), blur radius, text colour (cross-fade).

## 6. State, scopes, scheduling

```rust
pub struct State<T>;      // Rc<RefCell<T>>; set/update invalidate all hosts
State::new(v)  s.get() (T: Clone)  s.with(|v| ..)  s.set(v)  s.update(|v| ..)  s.binding()
pub struct Binding<T>;    Binding::new(get, set)  Binding::constant(v)  b.get()  b.set(v)  b.map(..)
pub fn invalidate();      // schedule a coalesced re-render of every host on the next run-loop turn
pub fn render_now();      // synchronous flush (tests / snapshots)

pub fn stateful<V: IntoView>(build: impl Fn(&mut Scope) -> V + 'static) -> View;
impl Scope {
    fn state<T: 'static>(&mut self, init: impl FnOnce() -> T) -> State<T>;   // hook order within the scope
    fn namespace(&mut self) -> Namespace;                                    // @Namespace
    fn scroll_proxy(&mut self) -> ScrollProxy;                               // ScrollViewReader
    fn retained<T: 'static>(&mut self, init: impl FnOnce() -> T) -> Rc<T>;   // owned objects (timers, monitors)
    fn id(&self) -> u64;
}
State::set_if_changed(v)   // SwiftUI skips equal writes; use for values written from on_geometry_change
pub fn with_animation<R>(a: Animation, f: impl FnOnce() -> R) -> R;  pub fn without_animation(..);  pub fn current_animation() -> Option<Animation>;
```
The `stateful` closure runs during layout, when the view's identity (structural position + `.id` +
`ForEach` ids) is known; its state lives as long as that identity is rendered (SwiftUI `@State`
lifetime). `on_appear`/`on_disappear`/`on_change`/`task`/`on_geometry_change` callbacks run right
after the render that triggered them (they may mutate state → next coalesced render).

### Hosts
```rust
pub struct Host;                                  // a root view in an NSView (window/panel/popover content)
Host::new(root: impl Fn() -> View + 'static)      // main thread; re-renders on every invalidate()
h.ns_view() -> Retained<NSView>                   // install as contentView (appkit::MainWindow/OverlayPanel take it)
h.set_color_scheme(Option<ColorScheme>)           // .preferredColorScheme; None = window effective appearance
h.on_ideal_size(|size, animation| ..)             // root ideal size changes (overlay panel sizing)
h.set_movable_by_background(bool)                 // drags on non-interactive content move the window
h.frame_of_id(id) -> Option<Rect>   h.ideal_size()   h.render_now()   h.close()
h.frame_of_text("Settings") -> Option<Rect>   h.frames_of_text(s) -> Vec<Rect>   h.button_frames() -> Vec<Rect>   // UI-test probes (paint order)
h.texts() -> Vec<(String, Rect)>   h.root_frame() -> Option<Rect>   h.hit_target_at(p) -> Option<String>   h.context_menu_at(p) -> Option<Retained<NSMenu>>   // dev live-QA probes ("native:<class>"/"button"/"tap"/None; the context menu is built, never shown)
// probes: host view coordinates; scroll documents at their current scroll offset; hit_target_at resolves into scroll documents
```
The host view does hit testing (topmost content; gestures from the hit leaf's ancestors), hover
(`.on_hover`, `.cursor`, balanced push/pop), drags (`DragGesture` min distance 10), button press
state, `.context_menu` (right/ctrl click), `.help` tooltips, `.keyboard_shortcut` (local key monitor
while the host window is key), `.popover` (`NSPopover` with its own `Host`), text selection +
⌘C for `.text_selection(true)`, and appearance changes (re-render).

Accessibility (`accessibility.rs`, SwiftUI `NSHostingView` parity, measured — PORTING_NOTES.md
"Accessibility"): the host view's `accessibilityChildren` are `NSAccessibilityElement`s for the
layer-drawn content interleaved with the native subviews (which speak for themselves; a
`ScrollView`'s document host repeats this inside its `AXScrollArea`). `Text` → `AXStaticText`
(value = displayed string), `Button` → one `AXButton` (label = its texts joined with ", ", else its
images' labels; `AXPress` runs the click action; disabled → `AXEnabled` NO), `Image` → `AXImage`
(NSImage/SF Symbol accessibility description); shapes, colours, canvases and stacks are not elements;
`.opacity(0)`/`.hidden()`/`.accessibility_hidden(true)` remove a subtree; `.accessibility_label`
overrides the label (a `Text`'s value; outermost wins; on a container it labels every element);
`.help` → `AXHelp`. Order = SwiftUI's geometric sort; frames in screen coordinates, computed on
query. Elements are built when a client first asks, then refreshed every render keeping their
identity per node key (VoiceOver focus survives updates) with `LayoutChanged` / `ValueChanged` /
`TitleChanged` / `UIElementDestroyed` notifications. `.accessibilityElement(children:)` is not
ported (Ember's Swift does not use it).

Re-entrancy: AppKit calls back into the host at any time — `hitTest:` from the cursor update in a
`CATransaction` commit's display-cycle flush, from view mounting, first-responder changes. Hit
testing reads a snapshot of the last completed reconcile (tree + culled rows), never the
reconciler; a render's transaction is committed only after every host borrow is released; no
`RefCell` borrow is held across an AppKit call or a user callback (actions, gestures, hover,
shortcuts, lifecycle, timers). Callbacks may set state, animate and call `render_now()`.
Scheduling never drops a request: `invalidate()` always queues one flush (common run-loop modes,
the run loop woken — live resize, menu/mouse tracking included); a flush may nest (a host render
spinning a nested run loop), and a host asked to render while it is already rendering renders
again right after. Size changes (`setFrameSize:`, live resize) lay out and commit synchronously.
Hover exits of vanished views and lifecycle callbacks run after the render.

Panics: every AppKit entry point (`define_class!` methods, blocks, timers, key monitors, the render
flush, per-host renders, after-render callbacks) runs its Rust body through
`ember_ui::guard::contain(site, f) -> Option<R>`: a panic is logged and the entry point returns its
fallback instead of unwinding into Objective-C (abort). `guard::is_containing()` tells an app panic
hook to log and return; `guard::contained_panics()` counts them (tests).

Timers: `Timer::once(delay, f)`, `Timer::repeating(interval, f)` → handle (invalidated on drop).

UI tests (`ember_ui::testing`): `TestWindow::new(&host, size)` hosts a `Host` in an offscreen,
never-shown borderless window (activation policy `Prohibited`); `w.click(point)`,
`w.click_text("Settings")`, `w.mouse(NSEventType, point)` deliver synthesized `NSEvent`s through
`hitTest:` → `mouseDown:`/`mouseUp:` like `NSWindow.sendEvent:` (which drops mouse events for
windows not on screen); left button and moves only, and only onto ember-ui host views — right
clicks and clicks on native menu controls are refused (they would start a real, keyboard-grabbing
menu session). `w.set_key_for_test(bool)` makes `isKeyWindow` answer `true`/`false` and posts the
key notifications without activating anything (focus tests). `w.pump(seconds)` runs the main run
loop. Needs the main thread (`harness = false` test targets).

Focus: `.focused = true` moves first responder only inside the key window (never pulls focus from
another app); a pending request applies when the window becomes key (hosts re-render on
`NSWindowDidBecomeKeyNotification`). Resigning works in any window.

Render timing: `ember_ui::host::record_render_stats(true)` + `take_render_stats()` →
`RenderStats { build, layout, reconcile, commit, finish, accessibility, total, animated }` per host
render; `EMBER_UI_TRACE_RENDER=1` prints one line per render to stderr. Benchmark:
`cargo run --release -p ember-app --example render_bench`.

## 7. Native hosts and AppKit services (`native`, `appkit`)

Implementation and exact signatures: `src/appkit/**` (owner UINative) — see §7a. Integration trait
for any AppKit view in the tree: `native::NativeSpec { kind, make, update, size_that_fits, unmount }`
+ `NativeView::new(Rc<dyn NativeSpec>)`; `NativeCx` carries env/enabled/`.focused`/`.on_submit`/
`.on_key_press`. `ClosureNative` = closure-based `NSViewRepresentable`.

```rust
// ember_ui::appkit::app
pub fn run(on_launch: impl FnOnce() + 'static, callbacks: AppCallbacks) -> !;
pub struct AppCallbacks { pub should_terminate: Option<Box<dyn Fn() -> TerminateReply>>, pub will_terminate: Option<Box<dyn Fn()>>,
                          pub should_handle_reopen: Option<Box<dyn Fn(bool) -> bool>>, pub did_become_active, pub did_resign_active }  // Default
pub enum TerminateReply { Now, Cancel, Later }    // Later → reply_to_terminate(bool)
pub fn set_activation_policy(ActivationPolicy::{Regular, Accessory, Prohibited});
pub fn activate();  pub fn terminate();  pub fn reply_to_terminate(bool);
pub fn set_appearance(Option<ColorScheme>);   pub fn ns_appearance(Option<ColorScheme>) -> Option<Retained<NSAppearance>>;
pub fn system_color_scheme() -> ColorScheme;  pub fn scheme_of(&NSAppearance) -> ColorScheme;
pub fn set_main_menu(Vec<MenuItem>);           // top-level items = submenus; "Window"/"Help"/"Services" registered with NSApp
pub fn default_main_menu(app_name, window_title, show_main: impl Fn()) -> Vec<MenuItem>;   // the menu SwiftUI generates (§7a)
pub fn popup_menu_at(items: &[MenuItem], view: &NSView, at: NSPoint);
// menus: crate::native::{MenuItem, build_menu} (MenuItem::action/destructive/separator/submenu/standard(title, "sel:") .key .enabled .checked)

// ember_ui::appkit::window
WindowConfig { title, identifier: Option<String>, content_size: NSSize, min_content_size: NSSize, title_hidden, titlebar_transparent,
               full_size_content, autosave_name: Option<String>, background: Option<Retained<NSColor>>, released_when_closed }
WindowConfig::main_hidden_titlebar("Ember", NSSize(920, 600), NSSize(920, 600))   // id + autosave "main"
MainWindow::new(&cfg, content: &NSView)      // content = Host::ns_view(), autoresized, fills the full-size content area
w.show(activate_app: bool)  w.order_back()  w.order_out()  w.close()  w.is_visible()  w.on_close(f)  w.on_resize(f(NSSize))
w.set_appearance(Option<ColorScheme>)  w.content_size()  w.titlebar_inset()  w.ns_window()
autosave_defaults_key("main") == "NSWindow Frame main"

// ember_ui::appkit::overlay  (LiveOverlay.swift OverlayPanel 1:1)
OverlayPanel::new(content: &NSView)          // 120×40, borderless|nonactivatingPanel, floating, becomesKeyOnlyIfNeeded, !hidesOnDeactivate,
                                             // movableByWindowBackground, .statusBar, [canJoinAllSpaces, fullScreenAuxiliary, stationary,
                                             // ignoresCycle], clear/non-opaque, shadow, sharingType none, utilityWindow, never key/main,
                                             // canHide = false (⌘H-hidden app: no unhide/activation on show)
p.set_pin(Option<NSPoint>) p.pin()          // top-right anchor; setFrame:display: re-pins SIZE changes synchronously + clamps 8 pt inside
p.on_move(f(top_right))  p.repin()  p.follow_host(&Host)  p.set_content_size(NSSize)
p.fade_in()  p.fade_out(done)  p.order_front_regardless()  p.order_out()  p.frame()  p.set_frame_origin(..)  p.set_appearance(..)  p.ns_panel()
pinned_origin(pin, size)  clamp_to_visible(rect, vis)  clamped(rect, pin)  default_pin()  bloom_corner(corner, vis) -> (trailing, top)
animated_size(from, to, &Animation, t) -> (NSSize, done)

// ember_ui::appkit::status_item
StatusItem::new()  .set_symbol(name, accessibility)  .set_menu(|| Vec<MenuItem>)  .remove_from_menu_bar() /* persists nothing, unlike isVisible */  .rebuild_now()  .ns_status_item()

// ember_ui::appkit::popover  (used by `.popover(..)` in host.rs)
present_popover(anchor: &NSView, rect: Rect /* anchor coords */, edge: Edge, content: Retained<NSView>, size: Size, on_close: Rc<dyn Fn()>)
    -> PopoverHandle { close(), set_content_size(Size), is_shown(), ns_popover() }   // .transient, animates

// ember_ui::appkit::webview
WebViewConfig { message_handlers: vec!["sage"], draws_background: false, inspectable: false }   // Default = Ember
WebViewController::new(cfg, on_message: impl Fn(&str /*handler*/, serde_json::Value) + 'static)
c.load_file_url(index: &Path, read_access: &Path)  c.evaluate_js(js, Option<Box<dyn FnOnce(Result<serde_json::Value, String>)>>)
c.on_did_finish(f)  c.focus() -> bool /* only when key */  c.ns_view() -> &WKWebView      js_string(s)  // == Swift jsString (JSON, `/` → `\/`)
WebViewHost::new(&controller) -> View

// ember_ui::appkit::open_panel
OpenPanelOptions { can_choose_files, can_choose_directories, allows_multiple_selection, can_create_directories,
                   allowed_extensions: Vec<String>, prompt, message, directory }   ::folder(prompt) ::markdown_file()
open_panel(&opts) -> Option<Vec<PathBuf>>   configured_panel(&opts) -> Retained<NSOpenPanel>

// in-tree controls (NativeSpec), re-exported in the prelude
TextField::new(placeholder, Binding<String>)  SecureField::new(placeholder, Binding<String>)   // .plain style
Picker::menu(Binding<T: Clone + PartialEq>, Vec<(T, String)>)
Menu::new(MenuLabel, || Vec<MenuItem>) .menu_style(MenuStyle::BorderlessButton) .menu_indicator(bool) ; MenuLabel::text(t).symbol(sf).font(f).color(c)
ProgressView::spinner()        // size from .control_size(..)

// crate::events (UIEngine): Cursor push/pop/set, KeyMonitor::local_key_down (removed on drop), KeyEvent, first_responder_is_text()
```

### 7a. Ground truth for the AppKit layer (SwiftUI probes on macOS 26, `ember-rs-lab/UINative/*probe`)

- Main window (SwiftUI `Window` + `.hiddenTitleBar` + `.contentMinSize`): `AppKitWindow`, styleMask 32783
  (titled|closable|miniaturizable|resizable|fullSizeContentView), titleVisibility hidden, transparent titlebar, identifier and
  frame autosave `main` (`NSWindow Frame main`), tabbingMode disallowed, collectionBehavior primary|fullScreenNone,
  restorable, `isReleasedWhenClosed = false`, contentMinSize 920×632 (600 + 32 pt titlebar safe area), default frame 920×632.
- Default main menu: Ember (About, Services, Hide ⌘H, Hide Others ⌥⌘H, Show All, Quit ⌘Q) · Edit (Undo ⌘Z, Redo ⇧⌘Z, Cut,
  Copy, Paste, Delete, Select All; AppKit appends AutoFill/Dictation/Emoji) · View (empty; AppKit adds full-screen) · Window
  (Minimize ⌘M, Zoom, —, "Ember" [SwiftUI's own item: stays while the window is closed and reopens it], —, Bring All to Front;
  the window itself has `isExcludedFromWindowsMenu = true`) · Help (Ember Help ⌘?). No File menu.
- `.plain` TextField/SecureField: NSTextField / NSSecureTextField, bezeled = bordered = drawsBackground = false, focusRingType
  none, scrollable non-wrapping clipping cell. Host = one line tall (Geist 14 → 18, GeistMono 13 → 17, SF 14 → 17), width of
  the proposal; the field sits at x −2, width +4. Centring inside `.frame(height:)` is ordinary layout.
- `.menu` Picker: NSPopUpButton pullsDown = false, bordered push bezel, regular, system 13; width =
  ceil½(widest title + 47.5), height 24 (AppKit's own intrinsic is 0.5–1 pt wider).
- `.borderlessButton` Menu: NSPopUpButton pullsDown = true, bordered = false, items built lazily; the label is reduced to an
  attributed title (label font + colour) and an `Image(systemName:)` — custom label layout (padding, frames, overlays,
  Canvas icons such as EmberIcon, hover) is NOT rendered (LanguageChip renders as plain "Русский" text, 57×17). Button at
  x −5, width +5 inside its host; indicator centred unless `.menuIndicator(.hidden)`. `Font.custom(_:size:)` labels are
  rounded to whole points (12.5 → 13); EmberType uses `fixedSize:` which keeps 12.5.
- `ProgressView().controlSize(.small)`: spinning NSProgressIndicator, 16×16.

## 8. Offscreen snapshots

```rust
pub struct SnapshotOptions { pub proposal: Option<Size> /* None = ideal size */, pub scale: f64 /* 2 */,
                             pub color_scheme: ColorScheme, pub time: Option<f64> /* presentation time for running animations */ }
pub fn snapshot(view: impl IntoView, opts: &SnapshotOptions) -> Result<RgbaImage, String>;   // SnapshotOptions: Default (None, 2, Dark, None)
pub fn snapshot_layer(root: &CALayer, size: Size, scale: f64, scheme: ColorScheme, time: Option<f64>) -> Result<RgbaImage, String>;
// detached layer trees only; animations must be added in the current, unflushed transaction
// (CA drops them from detached trees at the next commit). Owner of snapshot.rs: UIVerify.
pub struct RgbaImage { pub width: u32, pub height: u32, pub data: Vec<u8> /* premultiplied RGBA8, sRGB */ }
img.write_png(path)  RgbaImage::read_png(path)  img.unpremultiplied()
```
Rendering uses `CARenderer` into a Metal texture, i.e. the full Core Animation composition model
(filters, masks, shadows, gradients) — the same pipeline that draws on screen. Native AppKit views in
the tree are rasterised offscreen (`NativeSpec::make/update` + `displayRectIgnoringOpacity:inContext:`
under the snapshot appearance); scroll views render their document at offset 0, clipped. Before
drawing, layout is settled over several passes (onAppear / onChange / task / on_geometry_change
callbacks run between passes), like `ImageRenderer`. Tooling: `ember-visual-diff --help`,
`ember-visual-diff selftest --out <dir>`.

## 9. Layout semantics (calibrated against SwiftUI, see PORTING_NOTES.md)

Proposal → size → place, exactly like SwiftUI: stacks reserve the minimum of every `Spacer`, then
distribute the rest by `layout_priority` groups and, inside a group, by ascending flexibility
(max − min size), each child offered `remaining / remaining_count` of the non-spacer children;
spacers take what is left. Default spacing follows SwiftUI's per-edge `ViewSpacing` (horizontal 8;
vertical Text→Text 0, Text→other 0.69·s+0.7, other→Text 0.395·s+0.7, other→other 8, symbol images
2/3). `Text` measures with Core Text: line height round(ascent)+round(descent), first baseline
round(ascent), width rounded up to the pixel grid and clamped to the width proposal, wrapped lines
include trailing spaces, TextKit "push-out" for short orphans in two-line paragraphs, height
proposals truncate the last visible line with "…". Views are pixel-aligned at the display scale.

//! View modifiers (`ViewExt`, blanket-implemented for every `IntoView`).

use std::hash::Hash;
use std::rc::Rc;

use crate::animation::{Animation, Transition};
use crate::color::{Color, Paint};
use crate::env::{ControlSize, Env};
use crate::events::{DragGesture, Key, KeyEquivalent, KeyPressResult, Modifiers};
use crate::font::Font;
use crate::geometry::{Alignment, Angle, Edge, EdgeInsets, Edges, HAlign, Size, UnitPoint, VAlign};
use crate::metrics;
use crate::native::MenuItem;
use crate::shape::Shape;
use crate::state::{Binding, Namespace};
use crate::text::{TextAlignment, TextCase, TruncationMode};
use crate::view::{hash_of, ButtonStyle, Cursor, FrameSpec, IntoView, Modifier, ShadowSpec, View};

fn env_mod(v: impl IntoView, f: impl Fn(&mut Env) + 'static) -> View {
    v.into_view().modified(Modifier::Env(Rc::new(f)))
}

/// All SwiftUI-style modifiers.
pub trait ViewExt: IntoView + Sized {
    // ---- layout
    fn padding(self, v: f64) -> View {
        self.into_view().modified(Modifier::Padding(EdgeInsets::all(v)))
    }
    fn padding_default(self) -> View {
        self.padding(metrics::DEFAULT_PADDING)
    }
    fn padding_edges(self, edges: Edges, v: f64) -> View {
        self.into_view().modified(Modifier::Padding(EdgeInsets::edges(edges, v)))
    }
    fn padding_insets(self, i: EdgeInsets) -> View {
        self.into_view().modified(Modifier::Padding(i))
    }
    fn frame(self, f: FrameSpec) -> View {
        self.into_view().modified(Modifier::Frame(f))
    }
    fn width(self, w: f64) -> View {
        self.frame(FrameSpec::new().width(w))
    }
    fn height(self, h: f64) -> View {
        self.frame(FrameSpec::new().height(h))
    }
    fn size(self, w: f64, h: f64) -> View {
        self.frame(FrameSpec::fixed(w, h))
    }
    fn max_width_infinity(self) -> View {
        self.frame(FrameSpec::new().max_width(f64::INFINITY))
    }
    fn max_height_infinity(self) -> View {
        self.frame(FrameSpec::new().max_height(f64::INFINITY))
    }
    fn fixed_size(self) -> View {
        self.into_view().modified(Modifier::FixedSize(true, true))
    }
    fn fixed_size_axes(self, horizontal: bool, vertical: bool) -> View {
        self.into_view().modified(Modifier::FixedSize(horizontal, vertical))
    }
    fn layout_priority(self, p: f64) -> View {
        self.into_view().modified(Modifier::LayoutPriority(p))
    }
    fn offset(self, x: f64, y: f64) -> View {
        self.into_view().modified(Modifier::Offset(x, y))
    }
    fn position(self, x: f64, y: f64) -> View {
        self.into_view().modified(Modifier::Position(x, y))
    }
    fn background(self, v: impl IntoView) -> View {
        self.into_view().modified(Modifier::Background(v.into_view(), Alignment::CENTER))
    }
    fn background_aligned(self, v: impl IntoView, a: Alignment) -> View {
        self.into_view().modified(Modifier::Background(v.into_view(), a))
    }
    fn overlay(self, v: impl IntoView) -> View {
        self.into_view().modified(Modifier::Overlay(v.into_view(), Alignment::CENTER))
    }
    fn overlay_aligned(self, v: impl IntoView, a: Alignment) -> View {
        self.into_view().modified(Modifier::Overlay(v.into_view(), a))
    }
    fn coordinate_space(self, name: &str) -> View {
        self.into_view().modified(Modifier::CoordinateSpace(Rc::from(name)))
    }
    fn ignores_safe_area(self) -> View {
        self.into_view().modified(Modifier::IgnoresSafeArea)
    }
    fn alignment_guide_h(self, g: HAlign, f: impl Fn(Size) -> f64 + 'static) -> View {
        self.into_view().modified(Modifier::AlignmentGuideH(g, Rc::new(f)))
    }
    fn alignment_guide_v(self, g: VAlign, f: impl Fn(Size) -> f64 + 'static) -> View {
        self.into_view().modified(Modifier::AlignmentGuideV(g, Rc::new(f)))
    }

    // ---- text environment
    fn font(self, f: Font) -> View {
        env_mod(self, move |e| e.font = Some(f.clone()))
    }
    fn foreground(self, p: impl Into<Paint>) -> View {
        let p = p.into();
        env_mod(self, move |e| e.foreground = p.clone())
    }
    fn foreground_color(self, c: Color) -> View {
        self.foreground(c)
    }
    fn tracking(self, t: f64) -> View {
        env_mod(self, move |e| e.tracking = Some(t))
    }
    fn kerning(self, k: f64) -> View {
        env_mod(self, move |e| e.kerning = Some(k))
    }
    fn line_spacing(self, s: f64) -> View {
        env_mod(self, move |e| e.line_spacing = s)
    }
    fn line_limit(self, n: Option<usize>) -> View {
        env_mod(self, move |e| e.line_limit = n)
    }
    fn multiline_text_alignment(self, a: TextAlignment) -> View {
        env_mod(self, move |e| e.multiline_alignment = a)
    }
    fn truncation_mode(self, m: TruncationMode) -> View {
        env_mod(self, move |e| e.truncation = m)
    }
    fn text_case(self, c: Option<TextCase>) -> View {
        env_mod(self, move |e| e.text_case = c)
    }
    fn bold(self) -> View {
        env_mod(self, |e| e.bold = true)
    }
    fn italic(self) -> View {
        env_mod(self, |e| e.italic = true)
    }
    fn text_selection(self, enabled: bool) -> View {
        self.into_view().modified(Modifier::TextSelection(enabled))
    }
    fn content_transition_opacity(self) -> View {
        env_mod(self, |e| e.content_transition_opacity = true)
    }
    fn control_size(self, s: ControlSize) -> View {
        env_mod(self, move |e| e.control_size = s)
    }
    /// Custom environment write (e.g. `env.color_scheme = …` for `.environment(\.colorScheme, …)`).
    fn environment(self, f: impl Fn(&mut Env) + 'static) -> View {
        env_mod(self, f)
    }

    // ---- rendering
    fn opacity(self, o: f64) -> View {
        self.into_view().modified(Modifier::Opacity(o))
    }
    fn scale_effect(self, s: f64) -> View {
        self.into_view().modified(Modifier::Scale(s, s, UnitPoint::CENTER))
    }
    fn scale_effect_anchor(self, sx: f64, sy: f64, anchor: UnitPoint) -> View {
        self.into_view().modified(Modifier::Scale(sx, sy, anchor))
    }
    fn rotation_effect(self, a: Angle) -> View {
        self.into_view().modified(Modifier::Rotation(a, UnitPoint::CENTER))
    }
    fn rotation_effect_anchor(self, a: Angle, anchor: UnitPoint) -> View {
        self.into_view().modified(Modifier::Rotation(a, anchor))
    }
    fn shadow(self, color: Color, radius: f64, x: f64, y: f64) -> View {
        self.into_view().modified(Modifier::Shadow(ShadowSpec { color, radius, x, y }))
    }
    fn blur(self, radius: f64) -> View {
        self.into_view().modified(Modifier::Blur(radius))
    }
    fn clip_shape(self, s: impl Into<Shape>) -> View {
        self.into_view().modified(Modifier::Clip(s.into()))
    }
    fn clipped(self) -> View {
        self.into_view().modified(Modifier::Clip(Shape::Rectangle))
    }
    fn corner_radius(self, r: f64) -> View {
        self.into_view().modified(Modifier::Clip(Shape::RoundedRectangle { radius: r, style: crate::shape::CornerStyle::Continuous }))
    }
    /// SwiftUI `.border(_:width:)` = overlay of `Rectangle().strokeBorder(style, lineWidth:)`.
    fn border(self, p: impl Into<Paint>, width: f64) -> View {
        let r = crate::shape::Rectangle::new().stroke_border(p, width);
        self.into_view().modified(Modifier::Overlay(r, Alignment::CENTER))
    }
    fn mask(self, v: impl IntoView) -> View {
        self.into_view().modified(Modifier::Mask(v.into_view(), Alignment::CENTER))
    }
    fn compositing_group(self) -> View {
        self.into_view().modified(Modifier::CompositingGroup)
    }
    fn drawing_group(self) -> View {
        self.into_view().modified(Modifier::CompositingGroup)
    }
    fn z_index(self, z: f64) -> View {
        self.into_view().modified(Modifier::ZIndex(z))
    }
    fn hidden(self) -> View {
        self.into_view().modified(Modifier::Hidden)
    }

    // ---- identity / animation
    fn id(self, id: impl Hash) -> View {
        self.into_view().modified(Modifier::Id(hash_of(&id)))
    }
    /// Marks the branch of an `if`/`else` or `switch` this view belongs to (SwiftUI's
    /// `_ConditionalContent` identity): `match tab { A => a.branch(Tab::A), B => b.branch(Tab::B) }`.
    fn branch(self, tag: impl Hash) -> View {
        self.into_view().modified(Modifier::Branch(hash_of(&tag)))
    }
    fn equatable(self, h: impl Hash) -> View {
        self.into_view().modified(Modifier::Equatable(hash_of(&h)))
    }
    fn transition(self, t: Transition) -> View {
        self.into_view().modified(Modifier::Transition(t))
    }
    /// `.animation(anim, value:)`; `None` disables animation for changes of `value`.
    fn animation(self, a: impl Into<Option<Animation>>, value: impl Hash) -> View {
        self.into_view().modified(Modifier::Animation(a.into(), hash_of(&value)))
    }
    fn matched_geometry_effect(self, id: impl Hash, ns: Namespace) -> View {
        self.into_view().modified(Modifier::MatchedGeometry(hash_of(&id), ns))
    }

    // ---- interaction
    fn on_tap(self, f: impl Fn() + 'static) -> View {
        self.into_view().modified(Modifier::Tap(1, Rc::new(f)))
    }
    fn on_tap_count(self, count: usize, f: impl Fn() + 'static) -> View {
        self.into_view().modified(Modifier::Tap(count, Rc::new(f)))
    }
    fn on_hover(self, f: impl Fn(bool) + 'static) -> View {
        self.into_view().modified(Modifier::Hover(Rc::new(f)))
    }
    fn gesture(self, g: DragGesture) -> View {
        self.into_view().modified(Modifier::Drag(Rc::new(g)))
    }
    fn context_menu(self, items: impl Fn() -> Vec<MenuItem> + 'static) -> View {
        self.into_view().modified(Modifier::ContextMenu(Rc::new(items)))
    }
    fn help(self, text: &str) -> View {
        self.into_view().modified(Modifier::Help(Rc::from(text)))
    }
    fn content_shape(self, s: impl Into<Shape>) -> View {
        self.into_view().modified(Modifier::ContentShape(s.into()))
    }
    fn allows_hit_testing(self, b: bool) -> View {
        self.into_view().modified(Modifier::HitTesting(b))
    }
    fn disabled(self, d: bool) -> View {
        self.into_view().modified(Modifier::Disabled(d))
    }
    fn button_style(self, s: ButtonStyle) -> View {
        self.into_view().modified(Modifier::ButtonStyle(s))
    }
    fn keyboard_shortcut(self, k: KeyEquivalent, m: Modifiers) -> View {
        self.into_view().modified(Modifier::KeyboardShortcut(k, m))
    }
    /// `.keyboardShortcut(.cancelAction)` = Esc.
    fn keyboard_shortcut_cancel(self) -> View {
        self.keyboard_shortcut(KeyEquivalent::Key(Key::Escape), Modifiers::NONE)
    }
    /// `.keyboardShortcut(.defaultAction)` = Return.
    fn keyboard_shortcut_default(self) -> View {
        self.keyboard_shortcut(KeyEquivalent::Key(Key::Return), Modifiers::NONE)
    }
    fn focused(self, b: Binding<bool>) -> View {
        self.into_view().modified(Modifier::Focused(b))
    }
    fn on_submit(self, f: impl Fn() + 'static) -> View {
        self.into_view().modified(Modifier::OnSubmit(Rc::new(f)))
    }
    fn on_key_press(self, k: Key, f: impl Fn() -> KeyPressResult + 'static) -> View {
        self.into_view().modified(Modifier::OnKeyPress(k, Rc::new(f)))
    }
    fn popover<V: IntoView>(self, is_presented: Binding<bool>, arrow_edge: Edge, content: impl Fn() -> V + 'static) -> View {
        self.into_view().modified(Modifier::Popover(is_presented, arrow_edge, Rc::new(move || content().into_view())))
    }
    /// Cursor while hovered (balanced `NSCursor.push/pop`, like Ember's `hoverCursor()`).
    fn cursor(self, c: Cursor) -> View {
        self.into_view().modified(Modifier::Cursor(c))
    }
    fn accessibility_hidden(self, h: bool) -> View {
        self.into_view().modified(Modifier::AccessibilityHidden(h))
    }
    fn accessibility_label(self, l: &str) -> View {
        self.into_view().modified(Modifier::AccessibilityLabel(Rc::from(l)))
    }

    // ---- lifecycle
    fn on_appear(self, f: impl Fn() + 'static) -> View {
        self.into_view().modified(Modifier::OnAppear(Rc::new(f)))
    }
    fn on_disappear(self, f: impl Fn() + 'static) -> View {
        self.into_view().modified(Modifier::OnDisappear(Rc::new(f)))
    }
    fn on_change(self, value: impl Hash, f: impl Fn() + 'static) -> View {
        self.into_view().modified(Modifier::OnChange(hash_of(&value), Rc::new(f)))
    }
    fn task(self, id: impl Hash, f: impl Fn() + 'static) -> View {
        self.into_view().modified(Modifier::Task(hash_of(&id), Rc::new(f)))
    }
    fn on_geometry_change(self, f: impl Fn(Size) + 'static) -> View {
        self.into_view().modified(Modifier::OnGeometryChange(Rc::new(f)))
    }
    /// Custom `ViewModifier`.
    fn apply(self, f: impl FnOnce(View) -> View) -> View {
        f(self.into_view())
    }
}

impl<T: IntoView> ViewExt for T {}

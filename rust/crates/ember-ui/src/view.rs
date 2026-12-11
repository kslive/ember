//! View descriptions (immutable, `Rc`-shared) and the SwiftUI-named builders.

use std::any::Any;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2_app_kit::NSImage;

use crate::animation::{Animation, Transition};
use crate::canvas::{CanvasOp, GraphicsContext};
use crate::color::{Color, Paint};
use crate::env::Env;
use crate::events::{DragGesture, Key, KeyEquivalent, KeyPressResult, Modifiers};
use crate::geometry::{Alignment, Axes, Axis, EdgeInsets, HAlign, Rect, Size, VAlign};
use crate::layout::GeometryProxy;
use crate::native::{MenuItem, NativeSpec};
use crate::shape::{Shape, ShapeDraw, ShapeView};
use crate::state::{Binding, Namespace, Scope, ScrollProxy};
use crate::text::Text;

/// A type-erased, cheaply clonable view description.
#[derive(Clone)]
pub struct View(pub(crate) Rc<Node>);

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "View({})", self.0.kind_name())
    }
}

/// Anything that can become a `View` (SwiftUI `some View`).
pub trait IntoView {
    fn into_view(self) -> View;
}

impl IntoView for View {
    fn into_view(self) -> View {
        self
    }
}

impl<T: IntoView> IntoView for Option<T> {
    fn into_view(self) -> View {
        match self {
            Some(v) => v.into_view(),
            None => View::empty(),
        }
    }
}

impl IntoView for Text {
    fn into_view(self) -> View {
        View::new(Node::Text(self))
    }
}

impl IntoView for &str {
    fn into_view(self) -> View {
        Text::new(self).into_view()
    }
}

impl IntoView for String {
    fn into_view(self) -> View {
        Text::new(self).into_view()
    }
}

impl IntoView for Color {
    fn into_view(self) -> View {
        View::new(Node::Shape(ShapeView { shape: Shape::Rectangle, draw: ShapeDraw::Fill(Paint::Color(self)), trim: None }))
    }
}

macro_rules! gradient_view {
    ($t:ty) => {
        /// A gradient used as a view fills the proposal (SwiftUI `ShapeStyle` as `View`).
        impl IntoView for $t {
            fn into_view(self) -> View {
                View::new(Node::Shape(ShapeView { shape: Shape::Rectangle, draw: ShapeDraw::Fill(Paint::from(self)), trim: None }))
            }
        }
    };
}
gradient_view!(crate::color::LinearGradient);
gradient_view!(crate::color::RadialGradient);
gradient_view!(crate::color::AngularGradient);

impl IntoView for ShapeView {
    fn into_view(self) -> View {
        View::new(Node::Shape(self))
    }
}

/// `views![a, b, c]` → `Vec<View>` from heterogeneous `IntoView` items.
#[macro_export]
macro_rules! views {
    () => { ::std::vec::Vec::<$crate::View>::new() };
    ($($e:expr),+ $(,)?) => { vec![$($crate::IntoView::into_view($e)),+] };
}

pub(crate) struct StackNode {
    pub axis: Axis,
    pub h_align: HAlign,
    pub v_align: VAlign,
    pub spacing: Option<f64>,
    pub children: Vec<View>,
    pub lazy: bool,
}

pub(crate) struct ScrollNode {
    pub axis: Axis,
    pub content: View,
    pub shows_indicators: bool,
    pub proxy: Option<ScrollProxy>,
}

#[derive(Clone)]
pub enum ImageSource {
    System(Rc<str>),
    Ns(Retained<NSImage>),
    File(Rc<str>),
}

pub(crate) struct ImageNode {
    pub source: ImageSource,
    pub resizable: bool,
    pub aspect_fit: Option<bool>,
}

#[derive(Clone)]
pub enum ButtonStyle {
    /// `.plain` — label as is.
    Plain,
    /// Custom `ButtonStyle`: `make_body(label, is_pressed)`.
    Custom(Rc<dyn Fn(View, bool) -> View>),
}

impl ButtonStyle {
    pub fn custom(f: impl Fn(View, bool) -> View + 'static) -> ButtonStyle {
        ButtonStyle::Custom(Rc::new(f))
    }
}

pub(crate) struct ButtonNode {
    pub action: Rc<dyn Fn()>,
    pub label: View,
}
/// `Canvas` drawing closure.
pub(crate) type CanvasDraw = Rc<dyn Fn(&mut GraphicsContext, Size)>;

pub(crate) enum Node {
    Empty,
    Text(Text),
    Shape(ShapeView),
    Image(ImageNode),
    Canvas(CanvasDraw),
    Stack(StackNode),
    ZStack(Alignment, Vec<View>),
    Spacer(Option<f64>),
    Divider,
    Group(Vec<View>),
    ForEach(Vec<(u64, View)>),
    Modified(View, Modifier),
    Scroll(ScrollNode),
    Geometry(Rc<dyn Fn(&GeometryProxy) -> View>),
    ThatFits(Axes, Vec<View>),
    Native(Rc<dyn NativeSpec>),
    EnvReader(Rc<dyn Fn(&Env) -> View>),
    Stateful(Rc<dyn Fn(&mut Scope) -> View>),
    Button(ButtonNode),
}

impl Node {
    fn kind_name(&self) -> &'static str {
        match self {
            Node::Empty => "Empty",
            Node::Text(_) => "Text",
            Node::Shape(_) => "Shape",
            Node::Image(_) => "Image",
            Node::Canvas(_) => "Canvas",
            Node::Stack(s) if s.axis == Axis::Horizontal => "HStack",
            Node::Stack(_) => "VStack",
            Node::ZStack(..) => "ZStack",
            Node::Spacer(_) => "Spacer",
            Node::Divider => "Divider",
            Node::Group(_) => "Group",
            Node::ForEach(_) => "ForEach",
            Node::Modified(..) => "Modified",
            Node::Scroll(_) => "ScrollView",
            Node::Geometry(_) => "GeometryReader",
            Node::ThatFits(..) => "ViewThatFits",
            Node::Native(_) => "Native",
            Node::EnvReader(_) => "EnvReader",
            Node::Stateful(_) => "Stateful",
            Node::Button(_) => "Button",
        }
    }
}

/// Coordinate spaces for `GeometryProxy::frame_in` and drag gestures.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CoordinateSpace {
    Local,
    Global,
    Named(Rc<str>),
}

/// SwiftUI `.frame(...)` parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSpec {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub min_width: Option<f64>,
    pub ideal_width: Option<f64>,
    pub max_width: Option<f64>,
    pub min_height: Option<f64>,
    pub ideal_height: Option<f64>,
    pub max_height: Option<f64>,
    pub alignment: Alignment,
}

impl Default for FrameSpec {
    fn default() -> Self {
        FrameSpec {
            width: None,
            height: None,
            min_width: None,
            ideal_width: None,
            max_width: None,
            min_height: None,
            ideal_height: None,
            max_height: None,
            alignment: Alignment::CENTER,
        }
    }
}

impl FrameSpec {
    pub fn new() -> FrameSpec {
        FrameSpec::default()
    }
    pub fn fixed(w: f64, h: f64) -> FrameSpec {
        FrameSpec { width: Some(w), height: Some(h), ..Default::default() }
    }
    pub fn width(mut self, w: f64) -> Self {
        self.width = Some(w);
        self
    }
    pub fn height(mut self, h: f64) -> Self {
        self.height = Some(h);
        self
    }
    pub fn min_width(mut self, w: f64) -> Self {
        self.min_width = Some(w);
        self
    }
    pub fn ideal_width(mut self, w: f64) -> Self {
        self.ideal_width = Some(w);
        self
    }
    pub fn max_width(mut self, w: f64) -> Self {
        self.max_width = Some(w);
        self
    }
    pub fn min_height(mut self, h: f64) -> Self {
        self.min_height = Some(h);
        self
    }
    pub fn ideal_height(mut self, h: f64) -> Self {
        self.ideal_height = Some(h);
        self
    }
    pub fn max_height(mut self, h: f64) -> Self {
        self.max_height = Some(h);
        self
    }
    pub fn alignment(mut self, a: Alignment) -> Self {
        self.alignment = a;
        self
    }
    pub(crate) fn is_fixed(&self) -> bool {
        self.min_width.is_none()
            && self.ideal_width.is_none()
            && self.max_width.is_none()
            && self.min_height.is_none()
            && self.ideal_height.is_none()
            && self.max_height.is_none()
    }
}

#[derive(Clone)]
pub(crate) struct ShadowSpec {
    pub color: Color,
    pub radius: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    PointingHand,
    IBeam,
    ResizeLeftRight,
    ResizeUpDown,
    OpenHand,
    ClosedHand,
}

pub(crate) enum Modifier {
    Padding(EdgeInsets),
    Frame(FrameSpec),
    FixedSize(bool, bool),
    LayoutPriority(f64),
    Offset(f64, f64),
    Position(f64, f64),
    Background(View, Alignment),
    Overlay(View, Alignment),
    Env(Rc<dyn Fn(&mut Env)>),
    Opacity(f64),
    Scale(f64, f64, crate::geometry::UnitPoint),
    Rotation(crate::geometry::Angle, crate::geometry::UnitPoint),
    Shadow(ShadowSpec),
    Blur(f64),
    Clip(Shape),
    Mask(View, Alignment),
    CompositingGroup,
    ZIndex(f64),
    Hidden,
    Id(u64),
    /// SwiftUI `_ConditionalContent` / `switch` branch identity: the content's identity gains the
    /// branch tag (no wrapper node, unlike `.id`), so views of different branches at the same
    /// position never share layers — the old branch is removed and the new one inserted (default
    /// `.opacity` transitions under an animation) instead of morphing into each other.
    Branch(u64),
    /// Hash for an optional skip-relayout optimisation (not used: every subtree re-lays out).
    #[allow(dead_code)]
    Equatable(u64),
    Transition(Transition),
    Animation(Option<Animation>, u64),
    MatchedGeometry(u64, Namespace),
    Tap(usize, Rc<dyn Fn()>),
    Hover(Rc<dyn Fn(bool)>),
    Drag(Rc<DragGesture>),
    ContextMenu(Rc<dyn Fn() -> Vec<MenuItem>>),
    Help(Rc<str>),
    ContentShape(Shape),
    HitTesting(bool),
    Disabled(bool),
    KeyboardShortcut(KeyEquivalent, Modifiers),
    ButtonStyle(ButtonStyle),
    Focused(Binding<bool>),
    OnSubmit(Rc<dyn Fn()>),
    OnKeyPress(Key, Rc<dyn Fn() -> KeyPressResult>),
    Popover(Binding<bool>, crate::geometry::Edge, Rc<dyn Fn() -> View>),
    Cursor(Cursor),
    OnAppear(Rc<dyn Fn()>),
    OnDisappear(Rc<dyn Fn()>),
    OnChange(u64, Rc<dyn Fn()>),
    Task(u64, Rc<dyn Fn()>),
    OnGeometryChange(Rc<dyn Fn(Size)>),
    CoordinateSpace(Rc<str>),
    AlignmentGuideH(HAlign, Rc<dyn Fn(Size) -> f64>),
    AlignmentGuideV(VAlign, Rc<dyn Fn(Size) -> f64>),
    /// Carried onto `RNode`s for the accessibility bridge (`accessibility.rs`).
    AccessibilityHidden(bool),
    AccessibilityLabel(Rc<str>),
    TextSelection(bool),
    IgnoresSafeArea,
    /// Opaque user payload (`Any`) for tooling; unused by layout.
    #[allow(dead_code)]
    Tag(Rc<dyn Any>),
}

impl View {
    pub(crate) fn new(n: Node) -> View {
        View(Rc::new(n))
    }
    pub fn empty() -> View {
        View::new(Node::Empty)
    }
    pub(crate) fn node(&self) -> &Node {
        &self.0
    }
    pub(crate) fn modified(self, m: Modifier) -> View {
        View::new(Node::Modified(self, m))
    }
    pub(crate) fn ptr(&self) -> usize {
        Rc::as_ptr(&self.0) as *const () as usize
    }
    /// An empty SwiftUI view list: `EmptyView`, an `if` without `else` whose condition is false, and
    /// any modifiers applied to one (SwiftUI applies modifiers per list element, so with no element
    /// they produce nothing). Stacks skip such a child entirely — no slot, no spacing — and its
    /// modifiers (`.frame`, `.animation`, `.onAppear`, …) never run.
    pub fn is_empty(&self) -> bool {
        match self.node() {
            Node::Empty => true,
            Node::Modified(c, _) => c.is_empty(),
            Node::Group(ch) => ch.iter().all(View::is_empty),
            Node::ForEach(items) => items.iter().all(|(_, v)| v.is_empty()),
            _ => false,
        }
    }
}

pub fn hash_of<T: Hash + ?Sized>(v: &T) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

// ---------------------------------------------------------------- builders

/// SwiftUI `VStack`.
pub struct VStack {
    alignment: HAlign,
    spacing: Option<f64>,
    children: Vec<View>,
}

impl VStack {
    pub fn new(children: Vec<View>) -> VStack {
        VStack { alignment: HAlign::Center, spacing: None, children }
    }
    pub fn alignment(mut self, a: HAlign) -> Self {
        self.alignment = a;
        self
    }
    pub fn spacing(mut self, s: f64) -> Self {
        self.spacing = Some(s);
        self
    }
}

impl IntoView for VStack {
    fn into_view(self) -> View {
        View::new(Node::Stack(StackNode { axis: Axis::Vertical, h_align: self.alignment, v_align: VAlign::Center, spacing: self.spacing, children: self.children, lazy: false }))
    }
}

/// SwiftUI `LazyVStack` (takes the full proposed width; rows materialise lazily in a `ScrollView`).
pub struct LazyVStack {
    alignment: HAlign,
    spacing: Option<f64>,
    children: Vec<View>,
}

impl LazyVStack {
    pub fn new(children: Vec<View>) -> LazyVStack {
        LazyVStack { alignment: HAlign::Center, spacing: None, children }
    }
    pub fn alignment(mut self, a: HAlign) -> Self {
        self.alignment = a;
        self
    }
    pub fn spacing(mut self, s: f64) -> Self {
        self.spacing = Some(s);
        self
    }
}

impl IntoView for LazyVStack {
    fn into_view(self) -> View {
        View::new(Node::Stack(StackNode { axis: Axis::Vertical, h_align: self.alignment, v_align: VAlign::Center, spacing: self.spacing, children: self.children, lazy: true }))
    }
}

/// SwiftUI `HStack`.
pub struct HStack {
    alignment: VAlign,
    spacing: Option<f64>,
    children: Vec<View>,
}

impl HStack {
    pub fn new(children: Vec<View>) -> HStack {
        HStack { alignment: VAlign::Center, spacing: None, children }
    }
    pub fn alignment(mut self, a: VAlign) -> Self {
        self.alignment = a;
        self
    }
    pub fn spacing(mut self, s: f64) -> Self {
        self.spacing = Some(s);
        self
    }
}

impl IntoView for HStack {
    fn into_view(self) -> View {
        View::new(Node::Stack(StackNode { axis: Axis::Horizontal, h_align: HAlign::Center, v_align: self.alignment, spacing: self.spacing, children: self.children, lazy: false }))
    }
}

/// SwiftUI `ZStack`.
pub struct ZStack {
    alignment: Alignment,
    children: Vec<View>,
}

impl ZStack {
    pub fn new(children: Vec<View>) -> ZStack {
        ZStack { alignment: Alignment::CENTER, children }
    }
    pub fn alignment(mut self, a: Alignment) -> Self {
        self.alignment = a;
        self
    }
}

impl IntoView for ZStack {
    fn into_view(self) -> View {
        View::new(Node::ZStack(self.alignment, self.children))
    }
}

/// SwiftUI `Spacer`.
pub struct Spacer;

impl Spacer {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> View {
        View::new(Node::Spacer(None))
    }
    pub fn min_length(l: f64) -> View {
        View::new(Node::Spacer(Some(l)))
    }
}

/// SwiftUI `Divider`.
pub struct Divider;

impl Divider {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> View {
        View::new(Node::Divider)
    }
}

/// SwiftUI `EmptyView`.
pub struct EmptyView;

impl EmptyView {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> View {
        View::empty()
    }
}

/// SwiftUI `Group` (children are flattened into the parent container).
pub struct Group;

impl Group {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(children: Vec<View>) -> View {
        View::new(Node::Group(children))
    }
}

/// SwiftUI `ForEach(data, id:)`: children identified by `id`, flattened into the parent.
pub struct ForEach;

impl ForEach {
    #[allow(clippy::new_ret_no_self)]
    pub fn new<I, T, K, F, V>(items: I, id: impl Fn(&T) -> K, content: F) -> View
    where
        I: IntoIterator<Item = T>,
        K: Hash,
        F: Fn(T) -> V,
        V: IntoView,
    {
        let children = items
            .into_iter()
            .map(|it| {
                let k = hash_of(&id(&it));
                (k, content(it).into_view())
            })
            .collect();
        View::new(Node::ForEach(children))
    }

    /// `ForEach` whose rows are built on demand: `content` runs only for the rows a layout
    /// actually sizes or places, so inside a `LazyVStack`/`LazyHStack` the rows outside the
    /// visible window (± one viewport) cost nothing but their id — SwiftUI's lazy-stack
    /// behaviour for long lists (transcripts with thousands of segments). Each row is one view
    /// (a `Group` returned by `content` is not flattened into the parent).
    pub fn lazy<T, K, V>(items: Rc<[T]>, id: impl Fn(&T) -> K, content: impl Fn(&T) -> V + 'static) -> View
    where
        T: 'static,
        K: Hash,
        V: IntoView,
    {
        let content: Rc<dyn Fn(&T) -> View> = Rc::new(move |t| content(t).into_view());
        let children = (0..items.len())
            .map(|i| {
                let k = hash_of(&id(&items[i]));
                let (items, content) = (items.clone(), content.clone());
                (k, View::new(Node::EnvReader(Rc::new(move |_: &Env| content(&items[i])))))
            })
            .collect();
        View::new(Node::ForEach(children))
    }
}

/// SwiftUI `Image`.
pub struct Image {
    source: ImageSource,
    resizable: bool,
    aspect_fit: Option<bool>,
}

impl Image {
    /// `Image(systemName:)`: SF Symbol drawn with the environment font's size/weight and foreground.
    pub fn system(name: &str) -> Image {
        Image { source: ImageSource::System(Rc::from(name)), resizable: false, aspect_fit: None }
    }
    pub fn ns_image(img: Retained<NSImage>) -> Image {
        Image { source: ImageSource::Ns(img), resizable: false, aspect_fit: None }
    }
    pub fn file(path: &str) -> Image {
        Image { source: ImageSource::File(Rc::from(path)), resizable: false, aspect_fit: None }
    }
    pub fn resizable(mut self) -> Image {
        self.resizable = true;
        self
    }
    pub fn aspect_fit(mut self) -> Image {
        self.aspect_fit = Some(true);
        self
    }
    pub fn aspect_fill(mut self) -> Image {
        self.aspect_fit = Some(false);
        self
    }
}

impl IntoView for Image {
    fn into_view(self) -> View {
        View::new(Node::Image(ImageNode { source: self.source, resizable: self.resizable, aspect_fit: self.aspect_fit }))
    }
}

/// SwiftUI `Canvas`. The closure is called at render time with a recording context; drawing is
/// replayed into a layer and only redrawn when the recorded operations change.
pub struct Canvas;

impl Canvas {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(f: impl Fn(&mut GraphicsContext, Size) + 'static) -> View {
        View::new(Node::Canvas(Rc::new(f)))
    }
}

/// SwiftUI `ScrollView`.
pub struct ScrollView {
    axis: Axis,
    content: View,
    shows_indicators: bool,
    proxy: Option<ScrollProxy>,
}

impl ScrollView {
    pub fn vertical(content: impl IntoView) -> ScrollView {
        ScrollView { axis: Axis::Vertical, content: content.into_view(), shows_indicators: true, proxy: None }
    }
    pub fn horizontal(content: impl IntoView) -> ScrollView {
        ScrollView { axis: Axis::Horizontal, content: content.into_view(), shows_indicators: true, proxy: None }
    }
    /// `.scrollIndicators(.never)` = `shows_indicators(false)`.
    pub fn shows_indicators(mut self, s: bool) -> Self {
        self.shows_indicators = s;
        self
    }
    /// Binds a `ScrollViewReader` proxy.
    pub fn reader(mut self, p: &ScrollProxy) -> Self {
        self.proxy = Some(p.clone());
        self
    }
}

impl IntoView for ScrollView {
    fn into_view(self) -> View {
        View::new(Node::Scroll(ScrollNode { axis: self.axis, content: self.content, shows_indicators: self.shows_indicators, proxy: self.proxy }))
    }
}

/// SwiftUI `GeometryReader` (flexible: takes the proposed size; content placed top-leading).
pub struct GeometryReader;

impl GeometryReader {
    #[allow(clippy::new_ret_no_self)]
    pub fn new<V: IntoView>(f: impl Fn(&GeometryProxy) -> V + 'static) -> View {
        View::new(Node::Geometry(Rc::new(move |g| f(g).into_view())))
    }
}

/// SwiftUI `ViewThatFits(in:)`.
pub struct ViewThatFits;

impl ViewThatFits {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(axes: Axes, children: Vec<View>) -> View {
        View::new(Node::ThatFits(axes, children))
    }
}

/// SwiftUI `Button(action:label:)`.
pub struct Button;

impl Button {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(action: impl Fn() + 'static, label: impl IntoView) -> View {
        View::new(Node::Button(ButtonNode { action: Rc::new(action), label: label.into_view() }))
    }
}

/// `@Environment` reader.
pub fn env_reader<V: IntoView>(f: impl Fn(&Env) -> V + 'static) -> View {
    View::new(Node::EnvReader(Rc::new(move |e| f(e).into_view())))
}

/// A view with SwiftUI `@State` storage. The closure runs during layout, when the view's
/// structural identity is known; state lives as long as that identity is rendered.
pub fn stateful<V: IntoView>(f: impl Fn(&mut Scope) -> V + 'static) -> View {
    View::new(Node::Stateful(Rc::new(move |s| f(s).into_view())))
}

pub(crate) fn native(spec: Rc<dyn NativeSpec>) -> View {
    View::new(Node::Native(spec))
}

/// Helper so `Rect` can be used in `GeometryProxy` without importing layout.
pub type FrameRect = Rect;

/// Recorded canvas operations (re-exported for layer diffing).
pub type CanvasOps = Vec<CanvasOp>;

//! Shapes (`Rectangle`, `RoundedRectangle`, `Capsule`, `Circle`, `Ellipse`, `Path`), stroke styles
//! and `CGPath` construction.

use std::f64::consts::PI;
use std::rc::Rc;

use objc2_core_foundation::{CFRetained, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGLineCap, CGLineJoin, CGMutablePath, CGPath};

use crate::color::Paint;
use crate::geometry::{Point, Rect};
use crate::view::{IntoView, View};

/// `RoundedCornerStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum CornerStyle {
    #[default]
    Circular,
    Continuous,
}

/// One path element (SwiftUI `Path` API, coordinates in the shape's own space).
#[derive(Clone, Debug, PartialEq)]
pub enum PathEl {
    MoveTo(Point),
    LineTo(Point),
    QuadTo(Point, Point),
    CubicTo(Point, Point, Point),
    Close,
    /// `addArc(center:radius:startAngle:endAngle:clockwise:)` in SwiftUI's y-down space.
    Arc { center: Point, radius: f64, start: f64, end: f64, clockwise: bool },
    Rect(Rect),
    RoundedRect { rect: Rect, rx: f64, ry: f64, style: CornerStyle },
    Ellipse(Rect),
}

/// SwiftUI `Path` value.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PathData {
    pub els: Vec<PathEl>,
}

impl PathData {
    pub fn new() -> PathData {
        PathData { els: Vec::new() }
    }
    pub fn move_to(&mut self, x: f64, y: f64) {
        self.els.push(PathEl::MoveTo(Point::new(x, y)));
    }
    pub fn line_to(&mut self, x: f64, y: f64) {
        self.els.push(PathEl::LineTo(Point::new(x, y)));
    }
    pub fn quad_to(&mut self, x: f64, y: f64, cx: f64, cy: f64) {
        self.els.push(PathEl::QuadTo(Point::new(x, y), Point::new(cx, cy)));
    }
    pub fn cubic_to(&mut self, x: f64, y: f64, c1: Point, c2: Point) {
        self.els.push(PathEl::CubicTo(Point::new(x, y), c1, c2));
    }
    pub fn close(&mut self) {
        self.els.push(PathEl::Close);
    }
    pub fn add_arc(&mut self, center: Point, radius: f64, start_deg: f64, end_deg: f64, clockwise: bool) {
        self.els.push(PathEl::Arc { center, radius, start: start_deg * PI / 180.0, end: end_deg * PI / 180.0, clockwise });
    }
    pub fn add_rect(&mut self, r: Rect) {
        self.els.push(PathEl::Rect(r));
    }
    pub fn add_rounded_rect(&mut self, r: Rect, radius: f64, style: CornerStyle) {
        self.els.push(PathEl::RoundedRect { rect: r, rx: radius, ry: radius, style });
    }
    pub fn add_ellipse(&mut self, r: Rect) {
        self.els.push(PathEl::Ellipse(r));
    }
    /// `addLines([...])`.
    pub fn add_lines(&mut self, pts: &[(f64, f64)]) {
        if let Some((x, y)) = pts.first() {
            self.move_to(*x, *y);
        }
        for (x, y) in pts.iter().skip(1) {
            self.line_to(*x, *y);
        }
    }
    /// `path.applying(CGAffineTransform(scaleX: s, y: s))` (EmberIcon scaling).
    pub fn scaled(&self, s: f64) -> PathData {
        let sp = |p: &Point| Point::new(p.x * s, p.y * s);
        let sr = |r: &Rect| Rect::new(r.origin.x * s, r.origin.y * s, r.size.width * s, r.size.height * s);
        PathData {
            els: self
                .els
                .iter()
                .map(|e| match e {
                    PathEl::MoveTo(p) => PathEl::MoveTo(sp(p)),
                    PathEl::LineTo(p) => PathEl::LineTo(sp(p)),
                    PathEl::QuadTo(p, c) => PathEl::QuadTo(sp(p), sp(c)),
                    PathEl::CubicTo(p, a, b) => PathEl::CubicTo(sp(p), sp(a), sp(b)),
                    PathEl::Close => PathEl::Close,
                    PathEl::Arc { center, radius, start, end, clockwise } => {
                        PathEl::Arc { center: sp(center), radius: radius * s, start: *start, end: *end, clockwise: *clockwise }
                    }
                    PathEl::Rect(r) => PathEl::Rect(sr(r)),
                    PathEl::RoundedRect { rect, rx, ry, style } => PathEl::RoundedRect { rect: sr(rect), rx: rx * s, ry: ry * s, style: *style },
                    PathEl::Ellipse(r) => PathEl::Ellipse(sr(r)),
                })
                .collect(),
        }
    }
    pub fn translated(&self, dx: f64, dy: f64) -> PathData {
        let tp = |p: &Point| Point::new(p.x + dx, p.y + dy);
        let tr = |r: &Rect| r.offset(dx, dy);
        PathData {
            els: self
                .els
                .iter()
                .map(|e| match e {
                    PathEl::MoveTo(p) => PathEl::MoveTo(tp(p)),
                    PathEl::LineTo(p) => PathEl::LineTo(tp(p)),
                    PathEl::QuadTo(p, c) => PathEl::QuadTo(tp(p), tp(c)),
                    PathEl::CubicTo(p, a, b) => PathEl::CubicTo(tp(p), tp(a), tp(b)),
                    PathEl::Close => PathEl::Close,
                    PathEl::Arc { center, radius, start, end, clockwise } => {
                        PathEl::Arc { center: tp(center), radius: *radius, start: *start, end: *end, clockwise: *clockwise }
                    }
                    PathEl::Rect(r) => PathEl::Rect(tr(r)),
                    PathEl::RoundedRect { rect, rx, ry, style } => PathEl::RoundedRect { rect: tr(rect), rx: *rx, ry: *ry, style: *style },
                    PathEl::Ellipse(r) => PathEl::Ellipse(tr(r)),
                })
                .collect(),
        }
    }

    /// Builds a `CGPath` (y-down coordinates, same as the layer tree).
    pub fn cg_path(&self) -> CFRetained<CGPath> {
        let p = CGMutablePath::new();
        let m: *const CGAffineTransform = std::ptr::null();
        let pp = Some(&*p);
        for e in &self.els {
            // SAFETY: valid mutable path, null transform.
            unsafe {
                match e {
                    PathEl::MoveTo(a) => CGMutablePath::move_to_point(pp, m, a.x, a.y),
                    PathEl::LineTo(a) => CGMutablePath::add_line_to_point(pp, m, a.x, a.y),
                    PathEl::QuadTo(a, c) => CGMutablePath::add_quad_curve_to_point(pp, m, c.x, c.y, a.x, a.y),
                    PathEl::CubicTo(a, c1, c2) => CGMutablePath::add_curve_to_point(pp, m, c1.x, c1.y, c2.x, c2.y, a.x, a.y),
                    PathEl::Close => CGMutablePath::close_subpath(pp),
                    PathEl::Arc { center, radius, start, end, clockwise } => {
                        // SwiftUI's `clockwise` refers to a y-up frame; in y-down CG space we pass it through
                        // unchanged because CGPath's `clockwise` is also defined in the (flipped) user space.
                        CGMutablePath::add_arc(pp, m, center.x, center.y, *radius, *start, *end, *clockwise)
                    }
                    PathEl::Rect(r) => CGMutablePath::add_rect(pp, m, cg_rect(r)),
                    PathEl::RoundedRect { rect, rx, ry, style } => match style {
                        CornerStyle::Circular => {
                            let rx = rx.min(rect.width() / 2.0).max(0.0);
                            let ry = ry.min(rect.height() / 2.0).max(0.0);
                            if rx <= 0.0 || ry <= 0.0 {
                                CGMutablePath::add_rect(pp, m, cg_rect(rect))
                            } else {
                                CGMutablePath::add_rounded_rect(pp, m, cg_rect(rect), rx, ry)
                            }
                        }
                        CornerStyle::Continuous => add_continuous_rrect(&p, rect, *rx),
                    },
                    PathEl::Ellipse(r) => CGMutablePath::add_ellipse_in_rect(pp, m, cg_rect(r)),
                }
            }
        }
        CGPath::new_copy(Some(&p)).expect("path")
    }
}

pub(crate) fn cg_rect(r: &Rect) -> CGRect {
    CGRect { origin: CGPoint { x: r.origin.x, y: r.origin.y }, size: CGSize { width: r.size.width, height: r.size.height } }
}

/// Apple's continuous ("squircle") corner, the curve used by `RoundedRectangle(style: .continuous)`
/// and `CALayer.cornerCurve = .continuous` (control points per corner from the iOS 7 curve).
fn add_continuous_rrect(p: &CGMutablePath, r: &Rect, radius: f64) {
    let (x, y, w, h) = (r.origin.x, r.origin.y, r.width(), r.height());
    let limit = (w.min(h) / 2.0 / 1.528_665).max(0.0);
    let rad = radius.min(limit);
    let pp = Some(p);
    let m: *const CGAffineTransform = std::ptr::null();
    let tl = |dx: f64, dy: f64| (x + dx * rad, y + dy * rad);
    let tr = |dx: f64, dy: f64| (x + w - dx * rad, y + dy * rad);
    let br = |dx: f64, dy: f64| (x + w - dx * rad, y + h - dy * rad);
    let bl = |dx: f64, dy: f64| (x + dx * rad, y + h - dy * rad);
    // SAFETY: valid mutable path.
    unsafe {
        let (sx, sy) = tl(1.528_665, 0.0);
        CGMutablePath::move_to_point(pp, m, sx, sy);
        let (lx, ly) = tr(1.528_665, 0.0);
        CGMutablePath::add_line_to_point(pp, m, lx, ly);
        let c = |f: &dyn Fn(f64, f64) -> (f64, f64), pts: [(f64, f64); 9]| {
            for i in 0..3 {
                let (ax, ay) = f(pts[i * 3].0, pts[i * 3].1);
                let (bx, by) = f(pts[i * 3 + 1].0, pts[i * 3 + 1].1);
                let (ex, ey) = f(pts[i * 3 + 2].0, pts[i * 3 + 2].1);
                CGMutablePath::add_curve_to_point(pp, m, ax, ay, bx, by, ex, ey);
            }
        };
        // Top-right corner.
        c(&tr, [(1.08849296, 0.0), (0.86840694, 0.0), (0.63149379, 0.07491139), (0.37282383, 0.16905956), (0.16905956, 0.37282383), (0.07491139, 0.63149379), (0.0, 0.86840694), (0.0, 1.08849296), (0.0, 1.528_665)]);
        let (lx, ly) = br(0.0, 1.528_665);
        CGMutablePath::add_line_to_point(pp, m, lx, ly);
        c(&br, [(0.0, 1.08849296), (0.0, 0.86840694), (0.07491139, 0.63149379), (0.16905956, 0.37282383), (0.37282383, 0.16905956), (0.63149379, 0.07491139), (0.86840694, 0.0), (1.08849296, 0.0), (1.528_665, 0.0)]);
        let (lx, ly) = bl(1.528_665, 0.0);
        CGMutablePath::add_line_to_point(pp, m, lx, ly);
        c(&bl, [(1.08849296, 0.0), (0.86840694, 0.0), (0.63149379, 0.07491139), (0.37282383, 0.16905956), (0.16905956, 0.37282383), (0.07491139, 0.63149379), (0.0, 0.86840694), (0.0, 1.08849296), (0.0, 1.528_665)]);
        let (lx, ly) = tl(0.0, 1.528_665);
        CGMutablePath::add_line_to_point(pp, m, lx, ly);
        c(&tl, [(0.0, 1.08849296), (0.0, 0.86840694), (0.07491139, 0.63149379), (0.16905956, 0.37282383), (0.37282383, 0.16905956), (0.63149379, 0.07491139), (0.86840694, 0.0), (1.08849296, 0.0), (1.528_665, 0.0)]);
        CGMutablePath::close_subpath(pp);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

impl LineCap {
    pub(crate) fn cg(self) -> CGLineCap {
        match self {
            LineCap::Butt => CGLineCap::Butt,
            LineCap::Round => CGLineCap::Round,
            LineCap::Square => CGLineCap::Square,
        }
    }
}

impl LineJoin {
    pub(crate) fn cg(self) -> CGLineJoin {
        match self {
            LineJoin::Miter => CGLineJoin::Miter,
            LineJoin::Round => CGLineJoin::Round,
            LineJoin::Bevel => CGLineJoin::Bevel,
        }
    }
}

/// SwiftUI `StrokeStyle`.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeStyle {
    pub line_width: f64,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    pub miter_limit: f64,
    pub dash: Vec<f64>,
    pub dash_phase: f64,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        StrokeStyle { line_width: 1.0, line_cap: LineCap::Butt, line_join: LineJoin::Miter, miter_limit: 10.0, dash: Vec::new(), dash_phase: 0.0 }
    }
}

impl StrokeStyle {
    pub fn width(w: f64) -> StrokeStyle {
        StrokeStyle { line_width: w, ..Default::default() }
    }
    pub fn round(w: f64) -> StrokeStyle {
        StrokeStyle { line_width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }
    }
    pub fn dash(mut self, d: Vec<f64>) -> StrokeStyle {
        self.dash = d;
        self
    }
}

/// A shape outline that can be resolved for a rect.
#[derive(Clone)]
pub enum Shape {
    Rectangle,
    RoundedRectangle { radius: f64, style: CornerStyle },
    Capsule { style: CornerStyle },
    Circle,
    Ellipse,
    /// A literal path (not scaled to the frame, like SwiftUI `Path` as a `Shape`).
    Path(Rc<PathData>),
    /// Custom `Shape` (`path(in:)`).
    Custom(Rc<dyn Fn(Rect) -> PathData>),
    /// `.inset(by:)`.
    Inset(Rc<Shape>, f64),
}

impl std::fmt::Debug for Shape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Shape::Rectangle => write!(f, "Rectangle"),
            Shape::RoundedRectangle { radius, style } => write!(f, "RoundedRectangle({radius}, {style:?})"),
            Shape::Capsule { .. } => write!(f, "Capsule"),
            Shape::Circle => write!(f, "Circle"),
            Shape::Ellipse => write!(f, "Ellipse"),
            Shape::Path(p) => write!(f, "Path({} els)", p.els.len()),
            Shape::Custom(_) => write!(f, "Custom"),
            Shape::Inset(s, d) => write!(f, "Inset({s:?}, {d})"),
        }
    }
}

impl PartialEq for Shape {
    fn eq(&self, o: &Shape) -> bool {
        match (self, o) {
            (Shape::Rectangle, Shape::Rectangle) | (Shape::Circle, Shape::Circle) | (Shape::Ellipse, Shape::Ellipse) => true,
            (Shape::RoundedRectangle { radius: a, style: s }, Shape::RoundedRectangle { radius: b, style: t }) => a == b && s == t,
            (Shape::Capsule { style: a }, Shape::Capsule { style: b }) => a == b,
            (Shape::Path(a), Shape::Path(b)) => a == b,
            (Shape::Custom(a), Shape::Custom(b)) => Rc::ptr_eq(a, b),
            (Shape::Inset(a, x), Shape::Inset(b, y)) => a == b && x == y,
            _ => false,
        }
    }
}

/// Simple geometric description used by the renderer to pick a cheap CALayer representation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Simple {
    /// Rect with corner radius (0 = sharp) and corner style.
    RoundRect { rect: Rect, radius: f64, continuous: bool },
    Ellipse(Rect),
}

impl Shape {
    pub fn path_in(&self, r: Rect) -> PathData {
        let mut p = PathData::new();
        match self {
            Shape::Rectangle => p.add_rect(r),
            Shape::RoundedRectangle { radius, style } => p.add_rounded_rect(r, *radius, *style),
            Shape::Capsule { style } => p.add_rounded_rect(r, r.width().min(r.height()) / 2.0, *style),
            Shape::Circle => {
                let d = r.width().min(r.height());
                p.add_ellipse(Rect::new(r.mid_x() - d / 2.0, r.mid_y() - d / 2.0, d, d));
            }
            Shape::Ellipse => p.add_ellipse(r),
            Shape::Path(data) => return (**data).clone(),
            Shape::Custom(f) => return f(r),
            Shape::Inset(s, d) => return s.path_in(r.inset(*d, *d)),
        }
        p
    }

    pub(crate) fn simple(&self, r: Rect) -> Option<Simple> {
        match self {
            Shape::Rectangle => Some(Simple::RoundRect { rect: r, radius: 0.0, continuous: false }),
            Shape::RoundedRectangle { radius, style } => {
                Some(Simple::RoundRect { rect: r, radius: radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0), continuous: *style == CornerStyle::Continuous })
            }
            Shape::Capsule { style } => Some(Simple::RoundRect { rect: r, radius: r.width().min(r.height()) / 2.0, continuous: *style == CornerStyle::Continuous }),
            Shape::Circle => {
                let d = r.width().min(r.height());
                Some(Simple::Ellipse(Rect::new(r.mid_x() - d / 2.0, r.mid_y() - d / 2.0, d, d)))
            }
            Shape::Ellipse => Some(Simple::Ellipse(r)),
            Shape::Inset(s, d) => s.simple(r.inset(*d, *d)),
            _ => None,
        }
    }

}

/// How a shape view draws.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeDraw {
    Fill(Paint),
    Stroke(Paint, StrokeStyle),
    /// `strokeBorder`: stroke inset by half the line width.
    StrokeBorder(Paint, StrokeStyle),
}

/// A shape plus how it draws (`Circle().fill(...)`), plus `trim`.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeView {
    pub shape: Shape,
    pub draw: ShapeDraw,
    pub trim: Option<(f64, f64)>,
}

macro_rules! shape_ctor {
    ($name:ident, $doc:literal, $make:expr) => {
        #[doc = $doc]
        #[derive(Clone, Debug)]
        pub struct $name(pub Shape);
        impl $name {
            pub fn shape(&self) -> Shape {
                self.0.clone()
            }
            pub fn fill(self, p: impl Into<Paint>) -> View {
                ShapeView { shape: self.0, draw: ShapeDraw::Fill(p.into()), trim: None }.into_view()
            }
            pub fn stroke(self, p: impl Into<Paint>, s: StrokeStyle) -> View {
                ShapeView { shape: self.0, draw: ShapeDraw::Stroke(p.into(), s), trim: None }.into_view()
            }
            pub fn stroke_width(self, p: impl Into<Paint>, w: f64) -> View {
                self.stroke(p, StrokeStyle::width(w))
            }
            pub fn stroke_border(self, p: impl Into<Paint>, w: f64) -> View {
                ShapeView { shape: self.0, draw: ShapeDraw::StrokeBorder(p.into(), StrokeStyle::width(w)), trim: None }.into_view()
            }
            pub fn stroke_border_style(self, p: impl Into<Paint>, s: StrokeStyle) -> View {
                ShapeView { shape: self.0, draw: ShapeDraw::StrokeBorder(p.into(), s), trim: None }.into_view()
            }
            /// `.trim(from:to:)` — returns a builder that can still be filled/stroked.
            pub fn trim(self, from: f64, to: f64) -> TrimmedShape {
                TrimmedShape { shape: self.0, trim: (from, to) }
            }
            pub fn inset(self, by: f64) -> $name {
                $name(Shape::Inset(Rc::new(self.0), by))
            }
        }
        impl IntoView for $name {
            fn into_view(self) -> View {
                ShapeView { shape: self.0, draw: ShapeDraw::Fill(Paint::Foreground), trim: None }.into_view()
            }
        }
        impl From<$name> for Shape {
            fn from(s: $name) -> Shape {
                s.0
            }
        }
        #[allow(clippy::new_without_default)]
        impl $name {
            pub fn new_shape() -> $name {
                $make
            }
        }
    };
}

shape_ctor!(Rectangle, "SwiftUI `Rectangle()`.", Rectangle(Shape::Rectangle));
shape_ctor!(Circle, "SwiftUI `Circle()`.", Circle(Shape::Circle));
shape_ctor!(Ellipse, "SwiftUI `Ellipse()`.", Ellipse(Shape::Ellipse));
shape_ctor!(Capsule, "SwiftUI `Capsule()`.", Capsule(Shape::Capsule { style: CornerStyle::Circular }));
shape_ctor!(RoundedRectangle, "SwiftUI `RoundedRectangle(cornerRadius:)`.", RoundedRectangle(Shape::RoundedRectangle { radius: 0.0, style: CornerStyle::Circular }));
shape_ctor!(Path, "SwiftUI `Path { … }` used as a shape.", Path(Shape::Path(Rc::new(PathData::new()))));

impl Rectangle {
    pub fn new() -> Rectangle {
        Rectangle(Shape::Rectangle)
    }
}
impl Circle {
    pub fn new() -> Circle {
        Circle(Shape::Circle)
    }
}
impl Ellipse {
    pub fn new() -> Ellipse {
        Ellipse(Shape::Ellipse)
    }
}
impl Capsule {
    pub fn new() -> Capsule {
        Capsule(Shape::Capsule { style: CornerStyle::Circular })
    }
    pub fn continuous(self) -> Capsule {
        Capsule(Shape::Capsule { style: CornerStyle::Continuous })
    }
}
impl RoundedRectangle {
    pub fn new(radius: f64) -> RoundedRectangle {
        RoundedRectangle(Shape::RoundedRectangle { radius, style: CornerStyle::Circular })
    }
    pub fn continuous(self) -> RoundedRectangle {
        match self.0 {
            Shape::RoundedRectangle { radius, .. } => RoundedRectangle(Shape::RoundedRectangle { radius, style: CornerStyle::Continuous }),
            s => RoundedRectangle(s),
        }
    }
}
impl Path {
    pub fn build(f: impl FnOnce(&mut PathData)) -> Path {
        let mut p = PathData::new();
        f(&mut p);
        Path(Shape::Path(Rc::new(p)))
    }
    pub fn from_data(p: PathData) -> Path {
        Path(Shape::Path(Rc::new(p)))
    }
    /// A custom `Shape` whose path depends on the frame.
    pub fn custom(f: impl Fn(Rect) -> PathData + 'static) -> Path {
        Path(Shape::Custom(Rc::new(f)))
    }
}

/// A trimmed shape (`.trim(from:to:)`) awaiting fill/stroke.
#[derive(Clone, Debug)]
pub struct TrimmedShape {
    shape: Shape,
    trim: (f64, f64),
}

impl TrimmedShape {
    pub fn fill(self, p: impl Into<Paint>) -> View {
        ShapeView { shape: self.shape, draw: ShapeDraw::Fill(p.into()), trim: Some(self.trim) }.into_view()
    }
    pub fn stroke(self, p: impl Into<Paint>, s: StrokeStyle) -> View {
        ShapeView { shape: self.shape, draw: ShapeDraw::Stroke(p.into(), s), trim: Some(self.trim) }.into_view()
    }
    pub fn stroke_width(self, p: impl Into<Paint>, w: f64) -> View {
        self.stroke(p, StrokeStyle::width(w))
    }
}

impl IntoView for TrimmedShape {
    fn into_view(self) -> View {
        ShapeView { shape: self.shape, draw: ShapeDraw::Stroke(Paint::Foreground, StrokeStyle::width(1.0)), trim: Some(self.trim) }.into_view()
    }
}

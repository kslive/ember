//! Geometry value types mirroring SwiftUI (`CGPoint`, `CGSize`, `EdgeInsets`, `Alignment`, …).
//! Coordinates are points, y grows downward (SwiftUI / flipped AppKit space).

use std::ops::{Add, BitOr, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };
    pub const fn new(x: f64, y: f64) -> Self {
        Point { x, y }
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub const ZERO: Size = Size { width: 0.0, height: 0.0 };
    pub const fn new(width: f64, height: f64) -> Self {
        Size { width, height }
    }
    pub fn along(&self, axis: Axis) -> f64 {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }
    pub fn from_axis(axis: Axis, main: f64, cross: f64) -> Size {
        match axis {
            Axis::Horizontal => Size::new(main, cross),
            Axis::Vertical => Size::new(cross, main),
        }
    }
}

impl Mul<f64> for Size {
    type Output = Size;
    fn mul(self, s: f64) -> Size {
        Size::new(self.width * s, self.height * s)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub const ZERO: Rect = Rect { origin: Point::ZERO, size: Size::ZERO };
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Rect { origin: Point { x, y }, size: Size { width: w, height: h } }
    }
    pub fn from_origin_size(origin: Point, size: Size) -> Self {
        Rect { origin, size }
    }
    pub fn min_x(&self) -> f64 {
        self.origin.x
    }
    pub fn min_y(&self) -> f64 {
        self.origin.y
    }
    pub fn max_x(&self) -> f64 {
        self.origin.x + self.size.width
    }
    pub fn max_y(&self) -> f64 {
        self.origin.y + self.size.height
    }
    pub fn mid_x(&self) -> f64 {
        self.origin.x + self.size.width / 2.0
    }
    pub fn mid_y(&self) -> f64 {
        self.origin.y + self.size.height / 2.0
    }
    pub fn width(&self) -> f64 {
        self.size.width
    }
    pub fn height(&self) -> f64 {
        self.size.height
    }
    pub fn center(&self) -> Point {
        Point::new(self.mid_x(), self.mid_y())
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.min_x() && p.x < self.max_x() && p.y >= self.min_y() && p.y < self.max_y()
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.min_x() < o.max_x() && o.min_x() < self.max_x() && self.min_y() < o.max_y() && o.min_y() < self.max_y()
    }
    pub fn offset(&self, dx: f64, dy: f64) -> Rect {
        Rect::new(self.origin.x + dx, self.origin.y + dy, self.size.width, self.size.height)
    }
    pub fn inset(&self, dx: f64, dy: f64) -> Rect {
        Rect::new(self.origin.x + dx, self.origin.y + dy, (self.size.width - 2.0 * dx).max(0.0), (self.size.height - 2.0 * dy).max(0.0))
    }
    pub fn union(&self, o: &Rect) -> Rect {
        let x0 = self.min_x().min(o.min_x());
        let y0 = self.min_y().min(o.min_y());
        let x1 = self.max_x().max(o.max_x());
        let y1 = self.max_y().max(o.max_y());
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
    pub fn point_at(&self, u: UnitPoint) -> Point {
        Point::new(self.origin.x + u.x * self.size.width, self.origin.y + u.y * self.size.height)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeInsets {
    pub top: f64,
    pub leading: f64,
    pub bottom: f64,
    pub trailing: f64,
}

impl EdgeInsets {
    pub const ZERO: EdgeInsets = EdgeInsets { top: 0.0, leading: 0.0, bottom: 0.0, trailing: 0.0 };
    pub const fn new(top: f64, leading: f64, bottom: f64, trailing: f64) -> Self {
        EdgeInsets { top, leading, bottom, trailing }
    }
    pub const fn all(v: f64) -> Self {
        EdgeInsets { top: v, leading: v, bottom: v, trailing: v }
    }
    pub fn edges(edges: Edges, v: f64) -> Self {
        EdgeInsets {
            top: if edges.contains(Edges::TOP) { v } else { 0.0 },
            leading: if edges.contains(Edges::LEADING) { v } else { 0.0 },
            bottom: if edges.contains(Edges::BOTTOM) { v } else { 0.0 },
            trailing: if edges.contains(Edges::TRAILING) { v } else { 0.0 },
        }
    }
    pub fn horizontal(&self) -> f64 {
        self.leading + self.trailing
    }
    pub fn vertical(&self) -> f64 {
        self.top + self.bottom
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Top,
    Leading,
    Bottom,
    Trailing,
}

/// SwiftUI `Edge.Set`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Edges(pub u8);

impl Edges {
    pub const TOP: Edges = Edges(1);
    pub const LEADING: Edges = Edges(2);
    pub const BOTTOM: Edges = Edges(4);
    pub const TRAILING: Edges = Edges(8);
    pub const HORIZONTAL: Edges = Edges(2 | 8);
    pub const VERTICAL: Edges = Edges(1 | 4);
    pub const ALL: Edges = Edges(15);
    pub fn contains(self, o: Edges) -> bool {
        self.0 & o.0 == o.0
    }
}

impl BitOr for Edges {
    type Output = Edges;
    fn bitor(self, o: Edges) -> Edges {
        Edges(self.0 | o.0)
    }
}

impl From<Edge> for Edges {
    fn from(e: Edge) -> Edges {
        match e {
            Edge::Top => Edges::TOP,
            Edge::Leading => Edges::LEADING,
            Edge::Bottom => Edges::BOTTOM,
            Edge::Trailing => Edges::TRAILING,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    pub fn other(self) -> Axis {
        match self {
            Axis::Horizontal => Axis::Vertical,
            Axis::Vertical => Axis::Horizontal,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Axes(pub u8);

impl Axes {
    pub const HORIZONTAL: Axes = Axes(1);
    pub const VERTICAL: Axes = Axes(2);
    pub const BOTH: Axes = Axes(3);
    pub fn contains(self, a: Axis) -> bool {
        match a {
            Axis::Horizontal => self.0 & 1 != 0,
            Axis::Vertical => self.0 & 2 != 0,
        }
    }
}

/// SwiftUI `HorizontalAlignment`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HAlign {
    Leading,
    Center,
    Trailing,
}

/// SwiftUI `VerticalAlignment`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
    FirstTextBaseline,
    LastTextBaseline,
}

/// SwiftUI `Alignment`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Alignment {
    pub h: HAlign,
    pub v: VAlign,
}

impl Alignment {
    pub const TOP_LEADING: Alignment = Alignment { h: HAlign::Leading, v: VAlign::Top };
    pub const TOP: Alignment = Alignment { h: HAlign::Center, v: VAlign::Top };
    pub const TOP_TRAILING: Alignment = Alignment { h: HAlign::Trailing, v: VAlign::Top };
    pub const LEADING: Alignment = Alignment { h: HAlign::Leading, v: VAlign::Center };
    pub const CENTER: Alignment = Alignment { h: HAlign::Center, v: VAlign::Center };
    pub const TRAILING: Alignment = Alignment { h: HAlign::Trailing, v: VAlign::Center };
    pub const BOTTOM_LEADING: Alignment = Alignment { h: HAlign::Leading, v: VAlign::Bottom };
    pub const BOTTOM: Alignment = Alignment { h: HAlign::Center, v: VAlign::Bottom };
    pub const BOTTOM_TRAILING: Alignment = Alignment { h: HAlign::Trailing, v: VAlign::Bottom };
    pub const LEADING_FIRST_TEXT_BASELINE: Alignment = Alignment { h: HAlign::Leading, v: VAlign::FirstTextBaseline };
    pub const fn new(h: HAlign, v: VAlign) -> Self {
        Alignment { h, v }
    }
}

/// SwiftUI `UnitPoint`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitPoint {
    pub x: f64,
    pub y: f64,
}

impl UnitPoint {
    pub const ZERO: UnitPoint = UnitPoint { x: 0.0, y: 0.0 };
    pub const CENTER: UnitPoint = UnitPoint { x: 0.5, y: 0.5 };
    pub const LEADING: UnitPoint = UnitPoint { x: 0.0, y: 0.5 };
    pub const TRAILING: UnitPoint = UnitPoint { x: 1.0, y: 0.5 };
    pub const TOP: UnitPoint = UnitPoint { x: 0.5, y: 0.0 };
    pub const BOTTOM: UnitPoint = UnitPoint { x: 0.5, y: 1.0 };
    pub const TOP_LEADING: UnitPoint = UnitPoint { x: 0.0, y: 0.0 };
    pub const TOP_TRAILING: UnitPoint = UnitPoint { x: 1.0, y: 0.0 };
    pub const BOTTOM_LEADING: UnitPoint = UnitPoint { x: 0.0, y: 1.0 };
    pub const BOTTOM_TRAILING: UnitPoint = UnitPoint { x: 1.0, y: 1.0 };
    pub const fn new(x: f64, y: f64) -> Self {
        UnitPoint { x, y }
    }
}

/// SwiftUI `Angle`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Angle {
    pub radians: f64,
}

impl Angle {
    pub fn degrees(d: f64) -> Angle {
        Angle { radians: d * std::f64::consts::PI / 180.0 }
    }
    pub fn radians(r: f64) -> Angle {
        Angle { radians: r }
    }
    pub fn as_degrees(&self) -> f64 {
        self.radians * 180.0 / std::f64::consts::PI
    }
}

/// SwiftUI `ProposedViewSize`: `None` = unspecified (ideal size).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proposal {
    pub width: Option<f64>,
    pub height: Option<f64>,
}

impl Proposal {
    pub const UNSPECIFIED: Proposal = Proposal { width: None, height: None };
    pub const ZERO: Proposal = Proposal { width: Some(0.0), height: Some(0.0) };
    pub const INFINITY: Proposal = Proposal { width: Some(f64::INFINITY), height: Some(f64::INFINITY) };
    pub const fn new(width: Option<f64>, height: Option<f64>) -> Self {
        Proposal { width, height }
    }
    pub fn size(s: Size) -> Self {
        Proposal { width: Some(s.width), height: Some(s.height) }
    }
    pub fn along(&self, axis: Axis) -> Option<f64> {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }
    pub fn from_axis(axis: Axis, main: Option<f64>, cross: Option<f64>) -> Proposal {
        match axis {
            Axis::Horizontal => Proposal::new(main, cross),
            Axis::Vertical => Proposal::new(cross, main),
        }
    }
    /// `replacingUnspecifiedDimensions(by:)` with SwiftUI's default 10×10.
    pub fn replacing_unspecified(&self, by: Size) -> Size {
        Size::new(self.width.unwrap_or(by.width), self.height.unwrap_or(by.height))
    }
    pub(crate) fn bits(&self) -> (u64, u64) {
        (opt_bits(self.width), opt_bits(self.height))
    }
}

fn opt_bits(v: Option<f64>) -> u64 {
    match v {
        None => u64::MAX - 1,
        Some(x) => x.to_bits(),
    }
}

/// Rounds a coordinate to the pixel grid of `scale` (SwiftUI pixel-aligns view geometry).
pub fn round_to_pixel(v: f64, scale: f64) -> f64 {
    (v * scale).round() / scale
}

pub fn ceil_to_pixel(v: f64, scale: f64) -> f64 {
    // Tolerate float noise so 12.000000001 does not become 12.5.
    ((v * scale) - 1e-6).ceil() / scale
}

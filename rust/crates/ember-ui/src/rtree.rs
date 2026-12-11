//! The laid-out render tree (`RNode`) produced by layout and consumed by the reconciler.

use std::rc::Rc;

use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGPath;

use crate::animation::{Animation, Transition};
use crate::canvas::CanvasOp;
use crate::color::{Color, ColorScheme, Paint};
use crate::events::{DragGesture, KeyEquivalent, Modifiers};
use crate::geometry::{Axis, Edge, Point, Rect, Size, UnitPoint};
use crate::native::{MenuItem, NativeCx, NativeSpec};
use crate::shape::{Shape, ShapeDraw};
use crate::state::{Binding, ScrollProxy};
use crate::text::TextLayout;
use crate::view::{CoordinateSpace, Cursor, ImageSource, View};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RShadow {
    pub color: Color,
    pub radius: f64,
    pub x: f64,
    pub y: f64,
}

/// Affine effect about an anchor in the node's own bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Effect2D {
    pub sx: f64,
    pub sy: f64,
    pub rotation: f64,
    pub anchor: UnitPoint,
}

impl Effect2D {
    pub fn identity() -> Effect2D {
        Effect2D { sx: 1.0, sy: 1.0, rotation: 0.0, anchor: UnitPoint::CENTER }
    }
}

pub(crate) struct Interaction {
    pub taps: Vec<(usize, Rc<dyn Fn()>)>,
    pub hover: Vec<Rc<dyn Fn(bool)>>,
    pub drag: Option<Rc<DragGesture>>,
    pub drag_space_origin: Point,
    pub context_menu: Option<Rc<dyn Fn() -> Vec<MenuItem>>>,
    pub help: Option<Rc<str>>,
    pub cursor: Option<Cursor>,
    pub content_shape: Option<Shape>,
    /// Button action + identity (press state tracked by the host).
    pub button: Option<Rc<dyn Fn()>>,
    pub enabled: bool,
}

impl Interaction {
    pub fn new(enabled: bool) -> Interaction {
        Interaction { taps: Vec::new(), hover: Vec::new(), drag: None, drag_space_origin: Point::ZERO, context_menu: None, help: None, cursor: None, content_shape: None, button: None, enabled }
    }
    pub fn is_pointer_target(&self) -> bool {
        !self.taps.is_empty() || self.drag.is_some() || self.context_menu.is_some() || self.button.is_some()
    }
}

#[derive(Clone)]
pub(crate) enum RKind {
    Group,
    Text { layout: Rc<TextLayout>, selectable: bool },
    Shape { shape: Shape, draw: ShapeDraw, trim: Option<(f64, f64)>, fg: Paint },
    Image { source: ImageSource, size: Size, point_size: f64, weight: f64, tint: Option<Color> },
    Canvas { ops: Vec<CanvasOp>, fg: Paint },
    Native { spec: Rc<dyn NativeSpec>, cx: NativeCx },
    Scroll(Box<RScroll>),
}

#[derive(Clone)]
pub(crate) struct RScroll {
    pub axis: Axis,
    pub shows_indicators: bool,
    pub content_size: Size,
    pub content: Rc<RNode>,
    pub proxy: Option<ScrollProxy>,
    /// Document rect lazy rows were laid out in (scrolling beyond it needs a re-layout).
    pub window: Rect,
    /// `.id`s of lazy rows outside `window` (not laid out) with their document rects.
    pub lazy_ids: Vec<(u64, Rect)>,
}

#[derive(Clone)]
pub(crate) struct RNode {
    pub key: u64,
    /// Frame relative to the parent `RNode` (before `effect`).
    pub frame: Rect,
    pub kind: RKind,
    pub opacity: f64,
    pub effect: Effect2D,
    pub shadow: Option<RShadow>,
    pub blur: f64,
    pub clip: Option<Shape>,
    /// Clip of the node's own content only (node coordinates), below its shadow: clips hoisted
    /// out of a non-composited `.shadow` scope (see `render::distribute_shadows`).
    pub content_clip: Option<CFRetained<CGPath>>,
    pub mask: Option<Box<RNode>>,
    pub group_opacity: bool,
    pub z: f64,
    pub transition: Option<Transition>,
    pub anim: Option<Animation>,
    /// `.matchedGeometryEffect`: (namespace, structural slot key). The node's `key` is the shared
    /// id (one identity across positions); a slot change is a move between two views.
    pub matched: Option<(u64, u64)>,
    pub interaction: Option<Rc<Interaction>>,
    pub hit_testing: bool,
    pub explicit_id: Option<u64>,
    pub lazy_rows: bool,
    /// `.accessibility_hidden(true)`: the subtree is not exposed to accessibility clients.
    pub ax_hidden: bool,
    /// `.accessibility_label(..)`: label of the element(s) this node produces.
    pub ax_label: Option<Rc<str>>,
    /// Root only: animations for nodes removed this frame by an `.animation(_:value:)` whose value
    /// changed while its content became empty (AppShell dialogs, toast) — `(node key, animation)`.
    /// A removed node otherwise takes its parent's animation, which sits outside the modifier.
    pub removal_anims: Option<Rc<Vec<(u64, Animation)>>>,
    /// Part of `frame.origin` contributed by enclosing `.offset` modifiers (a render effect in
    /// SwiftUI: it animates even under repeating animations, unlike layout moves).
    pub offset: Point,
    pub children: Vec<RNode>,
}

impl RNode {
    pub fn new(key: u64, frame: Rect, kind: RKind) -> RNode {
        RNode {
            key,
            frame,
            kind,
            opacity: 1.0,
            effect: Effect2D::identity(),
            shadow: None,
            blur: 0.0,
            clip: None,
            content_clip: None,
            mask: None,
            group_opacity: false,
            z: 0.0,
            transition: None,
            anim: None,
            matched: None,
            interaction: None,
            hit_testing: true,
            explicit_id: None,
            lazy_rows: false,
            ax_hidden: false,
            ax_label: None,
            removal_anims: None,
            offset: Point::ZERO,
            children: Vec::new(),
        }
    }

    /// Depth-first search by explicit `.id()` (absolute origin of the found node returned).
    pub fn find_id(&self, id: u64, origin: Point) -> Option<Rect> {
        let o = Point::new(origin.x + self.frame.origin.x, origin.y + self.frame.origin.y);
        if self.explicit_id == Some(id) {
            return Some(Rect::from_origin_size(o, self.frame.size));
        }
        for c in &self.children {
            if let Some(r) = c.find_id(id, o) {
                return Some(r);
            }
        }
        None
    }
}

/// Lifecycle hooks collected during layout.
pub(crate) enum Lifecycle {
    Appear(Rc<dyn Fn()>),
    Disappear(Rc<dyn Fn()>),
    Change(u64, Rc<dyn Fn()>),
    Task(u64, Rc<dyn Fn()>),
    Geometry(Size, Rc<dyn Fn(Size)>),
}

pub(crate) struct PopoverReq {
    pub key: u64,
    pub presented: Binding<bool>,
    pub edge: Edge,
    pub content: Rc<dyn Fn() -> View>,
    pub anchor: Rect,
    /// Innermost enclosing scroll view (node key): `anchor` is in its document's coordinates.
    pub scroll: Option<u64>,
    pub scheme: ColorScheme,
}

pub(crate) struct Shortcut {
    pub key: KeyEquivalent,
    pub modifiers: Modifiers,
    pub action: Rc<dyn Fn()>,
}

/// Everything layout produces for one host.
pub(crate) struct Frame {
    pub root: RNode,
    pub lifecycle: Vec<(u64, Lifecycle)>,
    pub popovers: Vec<PopoverReq>,
    pub shortcuts: Vec<Shortcut>,
    pub ideal_size: Size,
}

pub(crate) fn space_origin(spaces: &[(Rc<str>, Point)], s: &CoordinateSpace) -> Point {
    match s {
        CoordinateSpace::Named(n) => spaces.iter().rev().find(|(k, _)| k == n).map(|(_, p)| *p).unwrap_or(Point::ZERO),
        _ => Point::ZERO,
    }
}

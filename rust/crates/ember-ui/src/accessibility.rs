//! NSAccessibility bridge: exposes layer-drawn content of a host view the way SwiftUI's
//! `NSHostingView` does on macOS, interleaved with the real native subviews (which speak for
//! themselves).
//!
//! Rules (measured against SwiftUI on macOS 26 with an in-process dump of `NSHostingView`, see
//! PORTING_NOTES.md "Accessibility"):
//! * `Text` → `AXStaticText`, value = the displayed string (`.textCase` applied); an
//!   `.accessibility_label` replaces the value.
//! * `Button` → one `AXButton` leaf (its content is not exposed): label = its texts joined with
//!   ", " (images only when it has no text; shapes never), `.accessibility_label` wins; frame = union
//!   of the drawn content; disabled → `AXEnabled = NO`; `AXPress` runs the click action.
//! * `Image` → `AXImage`, label = the image's accessibility description (SF Symbol name when the
//!   symbol has none).
//! * Shapes, colours, canvases, stacks and gestures (`.on_tap_gesture`) are not elements; stacks are
//!   flattened. `.opacity(0)`/`.hidden()`/`.accessibility_hidden(true)` remove a subtree.
//! * `.help` → `AXHelp` of the elements below it.
//! * Children are ordered by SwiftUI's geometric sort ([`ax_less`], insertion sort over tree order).
//!
//! Elements are rebuilt from the `RNode` tree only once an assistive client has asked for the
//! children (like SwiftUI, nothing is built otherwise); after that every render refreshes them,
//! reusing the element object of a node key so VoiceOver focus survives updates, and posts
//! `LayoutChanged` (structure/order), `ValueChanged` (text), `TitleChanged` (label) and
//! `UIElementDestroyed` notifications.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAccessibilityElement, NSAccessibilityImageRole, NSAccessibilityLayoutChangedNotification,
    NSAccessibilityPostNotification, NSAccessibilityRole, NSAccessibilityStaticTextRole, NSAccessibilityTitleChangedNotification,
    NSAccessibilityUIElementDestroyedNotification, NSAccessibilityValueChangedNotification, NSImage, NSView,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use crate::geometry::{Point, Rect};
use crate::guard::contain;
use crate::rtree::{Effect2D, RKind, RNode};
use crate::view::ImageSource;

// ---------------------------------------------------------------- extraction

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AxRole {
    StaticText,
    Button,
    Image,
}

pub(crate) enum AxKind {
    Element {
        role: AxRole,
        label: Option<Rc<str>>,
        value: Option<Rc<str>>,
        help: Option<Rc<str>>,
        enabled: bool,
        press: Option<Rc<dyn Fn()>>,
    },
    /// A native subview (`NSTextField`, `NSScrollView`, …) mounted under this node key; an
    /// `.accessibility_label` is applied to the view (SwiftUI labels platform views the same way).
    Native { label: Option<Rc<str>> },
}

/// One accessibility child of a host view; `frame` in host-view coordinates (top-left origin).
pub(crate) struct AxNode {
    pub key: u64,
    pub frame: Rect,
    pub kind: AxKind,
}

/// 2D affine map `p' = (a c; b d) p + (tx, ty)` from a node's local space to host coordinates.
#[derive(Clone, Copy)]
struct Affine {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

impl Affine {
    const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    /// `self ∘ other` (apply `other` first).
    fn then(&self, o: &Affine) -> Affine {
        Affine {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            tx: self.a * o.tx + self.c * o.ty + self.tx,
            ty: self.b * o.tx + self.d * o.ty + self.ty,
        }
    }

    fn map(&self, p: Point) -> Point {
        Point::new(self.a * p.x + self.c * p.y + self.tx, self.b * p.x + self.d * p.y + self.ty)
    }

    fn map_rect(&self, r: Rect) -> Rect {
        let pts = [
            self.map(Point::new(r.min_x(), r.min_y())),
            self.map(Point::new(r.max_x(), r.min_y())),
            self.map(Point::new(r.min_x(), r.max_y())),
            self.map(Point::new(r.max_x(), r.max_y())),
        ];
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in pts {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Parent-space map of a node: its frame origin, then its scale/rotation about the anchor.
    fn of_node(n: &RNode) -> Affine {
        let t = Affine { tx: n.frame.origin.x, ty: n.frame.origin.y, ..Affine::IDENTITY };
        let e: &Effect2D = &n.effect;
        if e.sx == 1.0 && e.sy == 1.0 && e.rotation == 0.0 {
            return t;
        }
        let (ax, ay) = (e.anchor.x * n.frame.size.width, e.anchor.y * n.frame.size.height);
        let (s, c) = e.rotation.sin_cos();
        // translate(anchor) · rotate · scale · translate(-anchor)
        let rs = Affine { a: c * e.sx, b: s * e.sx, c: -s * e.sy, d: c * e.sy, tx: 0.0, ty: 0.0 };
        let to = Affine { tx: ax, ty: ay, ..Affine::IDENTITY };
        let back = Affine { tx: -ax, ty: -ay, ..Affine::IDENTITY };
        t.then(&to.then(&rs.then(&back)))
    }
}

#[derive(Clone, Default)]
struct Inherited {
    label: Option<Rc<str>>,
    help: Option<Rc<str>>,
}

/// The accessibility children of `root` in tree (paint) order; see [`geometric_order`].
pub(crate) fn collect(root: &RNode) -> Vec<AxNode> {
    let mut out = Vec::new();
    walk(root, Affine::IDENTITY, &Inherited::default(), &mut out);
    // Keys are unique per tree; guard against aliasing anyway (element identity is the key).
    let mut seen: HashSet<u64> = HashSet::new();
    for n in &mut out {
        while !seen.insert(n.key) {
            n.key = n.key.rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15;
        }
    }
    out
}

fn excluded(n: &RNode) -> bool {
    n.opacity <= 0.0 || n.ax_hidden
}

fn walk(n: &RNode, parent: Affine, inh: &Inherited, out: &mut Vec<AxNode>) {
    if excluded(n) {
        return;
    }
    let m = parent.then(&Affine::of_node(n));
    let own = m.map_rect(Rect::from_origin_size(Point::ZERO, n.frame.size));
    // The outermost `.accessibility_label` wins (SwiftUI); a label on a container labels each element.
    let label = inh.label.clone().or_else(|| n.ax_label.clone());
    let help = n.interaction.as_ref().and_then(|i| i.help.clone()).or_else(|| inh.help.clone());
    if let Some(it) = &n.interaction
        && let Some(action) = &it.button
    {
        let label = label.or_else(|| button_label(n));
        let mut frame: Option<Rect> = None;
        drawn_union(n, m, true, &mut frame);
        out.push(AxNode {
            key: n.key,
            frame: frame.unwrap_or(own),
            kind: AxKind::Element { role: AxRole::Button, label, value: None, help, enabled: it.enabled, press: Some(action.clone()) },
        });
        return;
    }
    match &n.kind {
        RKind::Text { layout, .. } => {
            let value = label.unwrap_or_else(|| Rc::from(layout.string.as_str()));
            out.push(AxNode { key: n.key, frame: own, kind: AxKind::Element { role: AxRole::StaticText, label: None, value: Some(value), help, enabled: true, press: None } });
        }
        RKind::Image { source, .. } => {
            let label = label.or_else(|| image_description(source));
            out.push(AxNode { key: n.key, frame: own, kind: AxKind::Element { role: AxRole::Image, label, value: None, help, enabled: true, press: None } });
        }
        RKind::Native { .. } | RKind::Scroll(_) => out.push(AxNode { key: n.key, frame: own, kind: AxKind::Native { label } }),
        RKind::Group | RKind::Shape { .. } | RKind::Canvas { .. } => {
            let inh = Inherited { label, help };
            let start = out.len();
            for c in &n.children {
                walk(c, m, &inh, out);
            }
            // `.contentShape` around a single element extends its frame (SwiftUI: a padded
            // `Text(..).contentShape(Rectangle())` reports the padded rectangle).
            if has_content_shape(n)
                && out.len() == start + 1
                && let Some(e) = out.last_mut()
                && matches!(e.kind, AxKind::Element { .. })
            {
                e.frame = e.frame.union(&own);
            }
        }
    }
}

fn has_content_shape(n: &RNode) -> bool {
    n.interaction.as_ref().is_some_and(|i| i.content_shape.is_some())
}

/// SwiftUI's button label: the texts of the content (`, `-joined), else its images' labels.
fn button_label(n: &RNode) -> Option<Rc<str>> {
    fn gather(n: &RNode, root: bool, texts: &mut Vec<Rc<str>>, images: &mut Vec<Rc<str>>) {
        if excluded(n) {
            return;
        }
        if let Some(l) = &n.ax_label {
            texts.push(l.clone());
            return;
        }
        // A nested button is its own element: it does not label the outer one.
        if !root && n.interaction.as_ref().is_some_and(|i| i.button.is_some()) {
            return;
        }
        match &n.kind {
            RKind::Text { layout, .. } => texts.push(Rc::from(layout.string.as_str())),
            RKind::Image { source, .. } => images.extend(image_description(source)),
            _ => {
                for c in &n.children {
                    gather(c, false, texts, images);
                }
            }
        }
    }
    let (mut texts, mut images) = (Vec::new(), Vec::new());
    gather(n, true, &mut texts, &mut images);
    let parts = if texts.is_empty() { images } else { texts };
    let parts: Vec<&str> = parts.iter().map(|s| &**s).filter(|s| !s.is_empty()).collect();
    (!parts.is_empty()).then(|| Rc::from(parts.join(", ")))
}

/// Union of the drawn leaves and `.contentShape` areas below `n`, effects applied (hidden ones
/// included: SwiftUI sizes a button by its whole label, `.opacity(0)` / `.accessibilityHidden`
/// parts too; empty `.frame`/`.padding` space is not part of it).
fn drawn_union(n: &RNode, m: Affine, root: bool, acc: &mut Option<Rect>) {
    let m = if root { m } else { m.then(&Affine::of_node(n)) };
    if !matches!(n.kind, RKind::Group) || has_content_shape(n) {
        let r = m.map_rect(Rect::from_origin_size(Point::ZERO, n.frame.size));
        *acc = Some(match acc {
            Some(a) => a.union(&r),
            None => r,
        });
    }
    for c in &n.children {
        drawn_union(c, m, false, acc);
    }
}

thread_local! {
    static SYMBOL_LABELS: RefCell<HashMap<Rc<str>, Option<Rc<str>>>> = RefCell::new(HashMap::new());
}

/// `Image` label: the NSImage accessibility description; an SF Symbol without one is named.
fn image_description(src: &ImageSource) -> Option<Rc<str>> {
    match src {
        ImageSource::System(name) => SYMBOL_LABELS.with(|c| {
            c.borrow_mut()
                .entry(name.clone())
                .or_insert_with(|| {
                    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None);
                    let d = img.and_then(|i| i.accessibilityDescription()).map(|d| d.to_string());
                    Some(Rc::from(d.filter(|d| !d.is_empty()).unwrap_or_else(|| name.to_string())))
                })
                .clone()
        }),
        ImageSource::Ns(img) => img.accessibilityDescription().map(|d| d.to_string()).filter(|d| !d.is_empty()).map(Rc::from),
        ImageSource::File(_) => None,
    }
}

// ---------------------------------------------------------------- ordering

/// SwiftUI's (macOS) accessibility sibling order, fitted on 1160 randomized layouts (exact match):
/// frames whose vertical centre lies strictly inside the other's vertical span are on one row and
/// ordered by strict horizontal precedence; otherwise `a` precedes `b` unless `b` starts and ends at
/// or above it. Identical frames precede each other (the later one wins). The relation is not
/// transitive for nested frames, so the algorithm matters: SwiftUI runs a stable insertion sort
/// over tree order, reproduced by [`geometric_order`].
pub(crate) fn ax_less(a: &Rect, b: &Rect) -> bool {
    if a == b {
        return true;
    }
    let same_row = |p: &Rect, q: &Rect| p.min_y() < q.mid_y() && q.mid_y() < p.max_y();
    if same_row(a, b) || same_row(b, a) {
        if a.min_x() < b.min_x() && a.max_x() < b.max_x() {
            return true;
        }
        if b.min_x() < a.min_x() && b.max_x() < a.max_x() {
            return false;
        }
    }
    a.min_y() < b.min_y() || a.max_y() < b.max_y()
}

/// Indices of `frames` (tree order) in SwiftUI's accessibility order.
pub(crate) fn geometric_order(frames: &[Rect]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..frames.len()).collect();
    for i in 1..order.len() {
        let mut j = i;
        while j > 0 && ax_less(&frames[order[j]], &frames[order[j - 1]]) {
            order.swap(j, j - 1);
            j -= 1;
        }
    }
    order
}

// ---------------------------------------------------------------- AppKit elements

pub(crate) struct AxElementIvars {
    press: RefCell<Option<Rc<dyn Fn()>>>,
    enabled: Cell<bool>,
    /// Frame in the host view's (flipped) coordinates; converted to the screen on every query,
    /// so frames follow window moves and scrolling of an enclosing scroll view.
    frame: Cell<Rect>,
    host: objc2::rc::Weak<NSView>,
}

define_class!(
    /// A layer-drawn element of a host view (static text, button, image).
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIAccessibilityElement"]
    #[ivars = AxElementIvars]
    pub(crate) struct AxElement;

    unsafe impl NSObjectProtocol for AxElement {}

    impl AxElement {
        /// Screen frame (Cocoa coordinates). `accessibilityFrameInParentSpace` is not used: AppKit
        /// treats it as unflipped, the host view is flipped.
        #[unsafe(method(accessibilityFrame))]
        fn ax_frame(&self) -> NSRect {
            contain("AccessibilityElement.accessibilityFrame", || {
                let host = self.ivars().host.load()?;
                let r = host.convertRect_toView(ns_rect(self.ivars().frame.get()), None);
                Some(host.window()?.convertRectToScreen(r))
            })
            .flatten()
            .unwrap_or(NSRect::ZERO)
        }

        /// `AXPress`: the action a click on the button runs (enabled buttons only).
        #[unsafe(method(accessibilityPerformPress))]
        fn perform_press(&self) -> bool {
            contain("AccessibilityElement.accessibilityPerformPress", || {
                let action = self.ivars().press.try_borrow().ok().and_then(|p| p.clone());
                match action {
                    Some(a) if self.ivars().enabled.get() => {
                        a();
                        true
                    }
                    _ => false,
                }
            })
            .unwrap_or(false)
        }

        /// Only buttons advertise `AXPress`.
        #[unsafe(method(isAccessibilitySelectorAllowed:))]
        fn selector_allowed(&self, s: Sel) -> bool {
            if s == sel!(accessibilityPerformPress) {
                self.ivars().press.try_borrow().is_ok_and(|p| p.is_some())
            } else {
                unsafe { msg_send![super(self), isAccessibilitySelectorAllowed: s] }
            }
        }
    }
);

impl AxElement {
    fn new(mtm: MainThreadMarker, host: &NSView) -> Retained<AxElement> {
        let ivars = AxElementIvars { press: RefCell::new(None), enabled: Cell::new(true), frame: Cell::new(Rect::new(0.0, 0.0, 0.0, 0.0)), host: objc2::rc::Weak::from(host) };
        let this = AxElement::alloc(mtm).set_ivars(ivars);
        let e: Retained<AxElement> = unsafe { msg_send![super(this), init] };
        e.setAccessibilityElement(true);
        e
    }
}

fn ns_rect(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.origin.x, r.origin.y), NSSize::new(r.size.width, r.size.height))
}

fn role_name(r: AxRole) -> &'static NSAccessibilityRole {
    // SAFETY: AppKit constants.
    unsafe {
        match r {
            AxRole::StaticText => NSAccessibilityStaticTextRole,
            AxRole::Button => NSAccessibilityButtonRole,
            AxRole::Image => NSAccessibilityImageRole,
        }
    }
}

fn post(obj: &AnyObject, n: &NSString) {
    // SAFETY: `obj` is an accessibility element or view.
    unsafe { NSAccessibilityPostNotification(obj, n) };
}

/// Last applied state of one element (to set only what changed and notify about it).
#[derive(PartialEq)]
struct Applied {
    role: AxRole,
    label: Option<Rc<str>>,
    value: Option<Rc<str>>,
    help: Option<Rc<str>>,
    enabled: bool,
    frame: Rect,
}

#[derive(Clone)]
enum Child {
    Element(Retained<AxElement>),
    View(Retained<NSView>),
}

/// Per-host-view accessibility state. Every method is re-entrancy safe: AppKit may query the
/// host while it is being refreshed (borrows are short, notifications are posted after them).
#[derive(Default)]
pub(crate) struct AxBridge {
    /// An assistive client asked for the children: keep the elements live from now on.
    active: Cell<bool>,
    dirty: Cell<bool>,
    elements: RefCell<HashMap<u64, (Retained<AxElement>, Applied)>>,
    /// Children in SwiftUI order (what `accessibilityChildren` returns).
    children: RefCell<Vec<Child>>,
    /// (frame, child) in paint order, topmost last (hit testing).
    paint: RefCell<Vec<(Rect, Child)>>,
}

fn any_object(c: &Child) -> Retained<AnyObject> {
    match c {
        Child::Element(e) => Retained::into_super(Retained::into_super(Retained::into_super(e.clone()))),
        Child::View(v) => Retained::into_super(Retained::into_super(Retained::into_super(v.clone()))),
    }
}

impl AxBridge {
    /// A new tree was installed: refresh now when a client is listening, else on the next query.
    pub(crate) fn tree_changed(&self, host: &NSView, tree: Option<&RNode>, native: &dyn Fn(u64) -> Option<Retained<NSView>>) {
        self.dirty.set(true);
        if self.active.get() {
            self.rebuild(host, tree, native, true);
        }
    }

    /// `accessibilityChildren` of the host view.
    pub(crate) fn children(&self, host: &NSView, tree: Option<&RNode>, native: &dyn Fn(u64) -> Option<Retained<NSView>>) -> Retained<NSArray> {
        self.active.set(true);
        if self.dirty.get() {
            self.rebuild(host, tree, native, false);
        }
        let objs: Vec<Retained<AnyObject>> = match self.children.try_borrow() {
            Ok(c) => c.iter().map(any_object).collect(),
            Err(_) => Vec::new(),
        };
        NSArray::from_retained_slice(&objs)
    }

    /// `accessibilityHitTest:` — `p` in host-view coordinates; `None` → the view's default.
    pub(crate) fn hit_test(&self, p: Point, screen: NSPoint) -> Option<Retained<AnyObject>> {
        if !self.active.get() {
            return None;
        }
        let hit = self.paint.try_borrow().ok()?.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, c)| c.clone())?;
        Some(match &hit {
            Child::Element(_) => any_object(&hit),
            Child::View(v) => {
                let inner: Option<Retained<AnyObject>> = unsafe { msg_send![&**v, accessibilityHitTest: screen] };
                inner.unwrap_or_else(|| any_object(&hit))
            }
        })
    }

    fn rebuild(&self, host: &NSView, tree: Option<&RNode>, native: &dyn Fn(u64) -> Option<Retained<NSView>>, notify: bool) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        // Re-entered while refreshing (an AppKit callback): keep the previous state, stay dirty.
        let Ok(mut slot) = self.elements.try_borrow_mut() else { return };
        let mut elements = std::mem::take(&mut *slot);
        drop(slot);
        self.dirty.set(false);
        let nodes = tree.map(collect).unwrap_or_default();
        let mut notes: Vec<(Retained<AnyObject>, &'static NSString)> = Vec::new();
        let mut live: HashMap<u64, (Retained<AxElement>, Applied)> = HashMap::with_capacity(nodes.len());
        let mut placed: Vec<(Rect, Child)> = Vec::with_capacity(nodes.len());
        for n in nodes {
            let child = match n.kind {
                AxKind::Native { label } => match native(n.key) {
                    Some(v) => {
                        if let Some(l) = label
                            && v.accessibilityLabel().is_none_or(|cur| cur.to_string() != *l)
                        {
                            v.setAccessibilityLabel(Some(&NSString::from_str(&l)));
                        }
                        Child::View(v)
                    }
                    None => continue,
                },
                AxKind::Element { role, label, value, help, enabled, press } => {
                    let next = Applied { role, label, value, help, enabled, frame: n.frame };
                    let (el, prev) = match elements.remove(&n.key) {
                        Some((el, prev)) => (el, Some(prev)),
                        None => (AxElement::new(mtm, host), None),
                    };
                    if let Ok(mut p) = el.ivars().press.try_borrow_mut() {
                        *p = press;
                    }
                    el.ivars().enabled.set(enabled);
                    if prev.as_ref() != Some(&next) {
                        apply(&el, host, prev.as_ref(), &next, notify, &mut notes);
                    }
                    live.insert(n.key, (el.clone(), next));
                    Child::Element(el)
                }
            };
            placed.push((n.frame, child));
        }
        // Elements whose node is gone.
        if notify {
            for (el, _) in elements.into_values() {
                notes.push((Retained::into_super(Retained::into_super(Retained::into_super(el))), unsafe { NSAccessibilityUIElementDestroyedNotification }));
            }
        }
        // `placed` is tree (paint) order; children use SwiftUI's geometric order.
        let frames: Vec<Rect> = placed.iter().map(|(r, _)| *r).collect();
        let children: Vec<Child> = geometric_order(&frames).into_iter().map(|i| placed[i].1.clone()).collect();
        let same_structure = self.children.try_borrow().is_ok_and(|old| {
            old.len() == children.len()
                && old.iter().zip(children.iter()).all(|(a, b)| match (a, b) {
                    (Child::Element(x), Child::Element(y)) => Retained::as_ptr(x) == Retained::as_ptr(y),
                    (Child::View(x), Child::View(y)) => Retained::as_ptr(x) == Retained::as_ptr(y),
                    _ => false,
                })
        });
        if let Ok(mut c) = self.children.try_borrow_mut() {
            *c = children;
        }
        if let Ok(mut p) = self.paint.try_borrow_mut() {
            *p = placed;
        }
        if let Ok(mut slot) = self.elements.try_borrow_mut() {
            *slot = live;
        }
        if notify && !same_structure {
            notes.push((host.retain_any(), unsafe { NSAccessibilityLayoutChangedNotification }));
        }
        for (obj, n) in notes {
            post(&obj, n);
        }
    }
}

trait RetainAny {
    fn retain_any(&self) -> Retained<AnyObject>;
}

impl RetainAny for NSView {
    fn retain_any(&self) -> Retained<AnyObject> {
        // SAFETY: `self` is a live object; retaining it is always valid.
        unsafe { Retained::retain(self as *const NSView as *mut AnyObject) }.expect("non-null")
    }
}

fn apply(el: &AxElement, host: &NSView, prev: Option<&Applied>, next: &Applied, notify: bool, notes: &mut Vec<(Retained<AnyObject>, &'static NSString)>) {
    let me = || -> Retained<AnyObject> {
        // SAFETY: `el` is a live element.
        unsafe { Retained::retain(el as *const AxElement as *mut AnyObject) }.expect("non-null")
    };
    if prev.map(|p| p.role) != Some(next.role) {
        el.setAccessibilityRole(Some(role_name(next.role)));
        // SAFETY: the parent is the host view (an NSView) that returns this element as a child.
        unsafe { el.setAccessibilityParent(Some(host)) };
    }
    if prev.map(|p| &p.label) != Some(&next.label) {
        el.setAccessibilityLabel(next.label.as_deref().map(NSString::from_str).as_deref());
        if notify && prev.is_some() {
            notes.push((me(), unsafe { NSAccessibilityTitleChangedNotification }));
        }
    }
    if prev.map(|p| &p.value) != Some(&next.value) {
        let v = next.value.as_deref().map(NSString::from_str);
        // SAFETY: an NSString value.
        unsafe { el.setAccessibilityValue(v.as_deref().map(|s| s.as_ref())) };
        if notify && prev.is_some() {
            notes.push((me(), unsafe { NSAccessibilityValueChangedNotification }));
        }
    }
    if prev.map(|p| &p.help) != Some(&next.help) {
        el.setAccessibilityHelp(next.help.as_deref().map(NSString::from_str).as_deref());
    }
    if prev.map(|p| p.enabled) != Some(next.enabled) {
        el.setAccessibilityEnabled(next.enabled);
    }
    el.ivars().frame.set(next.frame);
}

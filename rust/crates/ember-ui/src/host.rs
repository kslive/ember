//! `Host`: owns a root view closure, runs layout on every coalesced render and reconciles into a
//! `Surface` — a flipped NSView with layer "planes" and native subviews — which also does hit
//! testing, gestures, hover/cursors, tooltips, context menus and keyboard shortcuts.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAnimationContext, NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSEvent,
    NSEventModifierFlags, NSMenu, NSScrollView, NSTrackingArea, NSTrackingAreaOptions, NSView, NSViewToolTipOwner,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CATransaction};

use crate::animation::{Animation, Curve};
use crate::color::ColorScheme;
use crate::env::Env;
use crate::events::{DragValue, KeyEvent, KeyMonitor};
use crate::guard::contain;
use crate::geometry::{Point, Rect, Size, UnitPoint};
use crate::layout::LayoutCx;
use crate::native::scroll::configure_scroll_view;
use crate::native::{build_menu, NativeCx, NativeSpec};
use crate::render::{configure_new_layer, Reconciler, SingleSink, Sink};
use crate::rtree::{Interaction, Lifecycle, RKind, RNode, Shortcut};
use crate::state::{after_render, invalidate, register_host, Renderable, ScopeStore, ScrollTarget};
use crate::view::View;

thread_local! {
    static POPOVER_RESIZE: RefCell<Vec<(u64, Size)>> = const { RefCell::new(Vec::new()) };
    /// Identity of the button currently pressed (SwiftUI `configuration.isPressed`).
    static PRESSED: Cell<Option<u64>> = const { Cell::new(None) };
}

pub(crate) fn pressed_key() -> Option<u64> {
    PRESSED.with(|p| p.get())
}

fn set_pressed(k: Option<u64>) {
    if PRESSED.with(|p| p.replace(k)) != k {
        invalidate();
    }
}

fn scheme_of_appearance(a: &NSAppearance) -> ColorScheme {
    // SAFETY: static appearance names.
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    match a.bestMatchFromAppearancesWithNames(&names) {
        Some(n) if &*n == unsafe { NSAppearanceNameDarkAqua } => ColorScheme::Dark,
        _ => ColorScheme::Light,
    }
}

// ---------------------------------------------------------------- AppKit classes

pub(crate) struct HostViewIvars {
    surface: RefCell<Weak<Surface>>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
    /// `NSWindowDidBecomeKeyNotification` observer of the current window.
    key_observer: RefCell<Option<KeyObserver>>,
}

/// Removes its notification observer when dropped.
struct KeyObserver(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Drop for KeyObserver {
    fn drop(&mut self) {
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(AsRef::<AnyObject>::as_ref(&*self.0)) };
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIHostView"]
    #[ivars = HostViewIvars]
    pub(crate) struct HostView;

    unsafe impl NSObjectProtocol for HostView {}

    unsafe impl NSViewToolTipOwner for HostView {
        #[unsafe(method_id(view:stringForToolTip:point:userData:))]
        fn tooltip(&self, _view: &NSView, _tag: isize, _point: NSPoint, data: *mut std::ffi::c_void) -> Retained<NSString> {
            let idx = data as usize;
            let s = contain("HostView.stringForToolTip", || {
                self.surface().and_then(|s| s.tooltips.try_borrow().ok().and_then(|t| t.get(idx).cloned()))
            });
            NSString::from_str(s.flatten().as_deref().unwrap_or(""))
        }
    }

    impl HostView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            contain("HostView.acceptsFirstResponder", || {
                self.surface().is_some_and(|s| s.selection.try_borrow().is_ok_and(|sel| sel.is_some()))
            })
            .unwrap_or(false)
        }

        #[unsafe(method(copy:))]
        fn copy(&self, _sender: Option<&AnyObject>) {
            contain("HostView.copy", || {
                if let Some(s) = self.surface() {
                    s.copy_selection();
                }
            });
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, p: NSPoint) -> *mut NSView {
            let hit = contain("HostView.hitTest", || {
                let sup = unsafe { self.superview() };
                let local = self.convertPoint_fromView(p, sup.as_deref());
                match self.surface() {
                    Some(s) => s.hit_test_view(self, Point::new(local.x, local.y)),
                    None => std::ptr::null_mut(),
                }
            });
            match hit {
                Some(v) => v,
                None => unsafe { msg_send![super(self), hitTest: p] },
            }
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            contain("HostView.setFrameSize", || {
                if let Some(s) = self.surface() {
                    s.did_resize();
                }
            });
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            contain("HostView.viewDidChangeEffectiveAppearance", invalidate);
        }

        /// A window becoming key re-renders its hosts: `.focused` requests made while it was not
        /// key (focus never moves inside a background window) apply now, SwiftUI-like.
        #[unsafe(method(viewDidMoveToWindow))]
        fn did_move_to_window(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            contain("HostView.viewDidMoveToWindow", || {
                let observer = self.window().map(|w| {
                    let block = RcBlock::new(|_n: NonNull<NSNotification>| {
                        contain("ember-ui window did become key", invalidate);
                    });
                    // SAFETY: AppKit notification name; the block is copied by the center.
                    KeyObserver(unsafe {
                        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                            Some(objc2_app_kit::NSWindowDidBecomeKeyNotification),
                            Some(&w),
                            None,
                            &block,
                        )
                    })
                });
                drop(self.ivars().key_observer.replace(observer));
            });
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            contain("HostView.updateTrackingAreas", || {
                let old = self.ivars().tracking.borrow_mut().take();
                if let Some(t) = old {
                    self.removeTrackingArea(&t);
                }
                let opts = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
                let t = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), self.bounds(), opts, Some(self), None) };
                self.addTrackingArea(&t);
                drop(self.ivars().tracking.replace(Some(t)));
            });
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            contain("HostView.mouseDown", || if let Some(s) = self.surface() { s.mouse_down(self, e) });
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            contain("HostView.mouseDragged", || if let Some(s) = self.surface() { s.mouse_dragged(self, e) });
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            contain("HostView.mouseUp", || if let Some(s) = self.surface() { s.mouse_up(self, e) });
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, e: &NSEvent) {
            contain("HostView.rightMouseDown", || if let Some(s) = self.surface() { s.context_menu(self, e) });
        }
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            contain("HostView.mouseMoved", || if let Some(s) = self.surface() { s.update_hover(Some(local_point(self, e))) });
        }
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, e: &NSEvent) {
            contain("HostView.mouseEntered", || if let Some(s) = self.surface() { s.update_hover(Some(local_point(self, e))) });
        }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            contain("HostView.mouseExited", || if let Some(s) = self.surface() { s.update_hover(None) });
        }

        /// Layer-drawn elements interleaved with the native subviews (`accessibility.rs`).
        #[unsafe(method_id(accessibilityChildren))]
        fn ax_children(&self) -> Option<Retained<NSArray>> {
            match contain("HostView.accessibilityChildren", || self.surface().map(|s| s.ax_children())).flatten() {
                Some(a) => Some(a),
                None => unsafe { msg_send![super(self), accessibilityChildren] },
            }
        }

        #[unsafe(method_id(accessibilityHitTest:))]
        fn ax_hit_test(&self, screen: NSPoint) -> Option<Retained<AnyObject>> {
            match contain("HostView.accessibilityHitTest", || self.surface().and_then(|s| s.ax_hit_test(self, screen))).flatten() {
                Some(h) => Some(h),
                None => unsafe { msg_send![super(self), accessibilityHitTest: screen] },
            }
        }
    }
);

impl HostView {
    fn new(mtm: MainThreadMarker) -> Retained<HostView> {
        let this = HostView::alloc(mtm).set_ivars(HostViewIvars { surface: RefCell::new(Weak::new()), tracking: RefCell::new(None), key_observer: RefCell::new(None) });
        let v: Retained<HostView> = unsafe { msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0))] };
        v.setWantsLayer(true);
        v.setLayerUsesCoreImageFilters(true);
        v
    }
    fn surface(&self) -> Option<Rc<Surface>> {
        self.ivars().surface.borrow().upgrade()
    }
}

fn local_point(v: &NSView, e: &NSEvent) -> Point {
    let p = v.convertPoint_fromView(e.locationInWindow(), None);
    Point::new(p.x, p.y)
}

define_class!(
    /// Layer-hosting plane: holds ember-ui layers, never takes events.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIPlaneView"]
    pub(crate) struct PlaneView;

    impl PlaneView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _p: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

impl PlaneView {
    fn new(mtm: MainThreadMarker) -> (Retained<PlaneView>, Retained<CALayer>) {
        let v: Retained<PlaneView> = unsafe { msg_send![PlaneView::alloc(mtm), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0))] };
        let root = CALayer::new();
        crate::render::disable_implicit_actions(&root);
        root.setGeometryFlipped(true);
        root.setAnchorPoint(CGPoint { x: 0.0, y: 0.0 });
        v.setLayer(Some(&root));
        v.setWantsLayer(true);
        v.setLayerUsesCoreImageFilters(true);
        (v, root)
    }
}

// ---------------------------------------------------------------- Surface

struct NativeMount {
    view: Retained<NSView>,
    kind: &'static str,
    spec: Rc<dyn NativeSpec>,
    scroll: Option<Rc<ScrollMount>>,
}

struct TextSelection {
    key: u64,
    layout: Rc<crate::text::TextLayout>,
    origin: Point,
    anchor: usize,
    focus: usize,
}

struct DragState {
    start: Point,
    chain: Vec<Rc<Interaction>>,
    button_key: Option<u64>,
    button_rect: Option<Rect>,
    dragging: bool,
    window_drag: bool,
}

pub(crate) struct Surface {
    view: Retained<HostView>,
    rec: RefCell<Reconciler>,
    planes: RefCell<Vec<(Retained<PlaneView>, Retained<CALayer>)>>,
    natives: RefCell<HashMap<u64, NativeMount>>,
    order: RefCell<Vec<(u32, u64)>>,
    seen_natives: RefCell<HashSet<u64>>,
    /// Natives updated this frame before they were in a window (just created): their update runs
    /// again after `arrange` so window-dependent state (`.focused` → first responder) applies.
    windowless_updates: RefCell<Vec<(u64, NativeCx)>>,
    /// Hit-test snapshot of the last completed reconcile: `tree` + its culled lazy rows. AppKit
    /// hit-tests re-entrantly (cursor updates during a transaction commit, view mounting), so hit
    /// testing never touches `rec`, which is mutably borrowed while reconciling.
    tree: RefCell<Option<Rc<RNode>>>,
    culled: RefCell<HashSet<u64>>,
    reconciling: Cell<bool>,
    /// A scroll-bounds change arrived while reconciling: re-cull once the reconcile finished.
    recull_pending: Cell<bool>,
    hovered: RefCell<Vec<(u64, Rc<Interaction>)>>,
    drag: RefCell<Option<DragState>>,
    tooltips: RefCell<Vec<Rc<str>>>,
    pub(crate) scheme: Cell<ColorScheme>,
    on_resize: RefCell<Option<Rc<dyn Fn()>>>,
    selection: RefCell<Option<TextSelection>>,
    visible: Cell<Option<Rect>>,
    pub(crate) movable_by_background: Cell<bool>,
    anim: Cell<Option<Animation>>,
    ax: crate::accessibility::AxBridge,
}

impl Surface {
    pub(crate) fn new() -> Rc<Surface> {
        let mtm = MainThreadMarker::new().expect("ember-ui must run on the main thread");
        let view = HostView::new(mtm);
        let s = Rc::new(Surface {
            view: view.clone(),
            rec: RefCell::new(Reconciler::new(ColorScheme::Dark)),
            planes: RefCell::new(Vec::new()),
            natives: RefCell::new(HashMap::new()),
            order: RefCell::new(Vec::new()),
            seen_natives: RefCell::new(HashSet::new()),
            windowless_updates: RefCell::new(Vec::new()),
            tree: RefCell::new(None),
            culled: RefCell::new(HashSet::new()),
            reconciling: Cell::new(false),
            recull_pending: Cell::new(false),
            hovered: RefCell::new(Vec::new()),
            drag: RefCell::new(None),
            tooltips: RefCell::new(Vec::new()),
            scheme: Cell::new(ColorScheme::Dark),
            on_resize: RefCell::new(None),
            selection: RefCell::new(None),
            visible: Cell::new(None),
            movable_by_background: Cell::new(false),
            anim: Cell::new(None),
            ax: Default::default(),
        });
        *view.ivars().surface.borrow_mut() = Rc::downgrade(&s);
        s
    }

    pub(crate) fn ns_view(&self) -> Retained<NSView> {
        Retained::into_super(self.view.clone())
    }

    pub(crate) fn size(&self) -> Size {
        let b = self.view.bounds();
        Size::new(b.size.width, b.size.height)
    }

    fn did_resize(&self) {
        let planes: Vec<Retained<PlaneView>> = self.planes.borrow().iter().map(|(p, _)| p.clone()).collect();
        for p in planes {
            p.setFrame(self.view.bounds());
        }
        let cb = self.on_resize.borrow().clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    pub(crate) fn effective_scheme(&self) -> ColorScheme {
        scheme_of_appearance(&self.view.effectiveAppearance())
    }

    /// Reconciles `root` and commits it; fills the reconcile/commit/finish/accessibility phases
    /// of `stats` (scroll documents reconcile inside their parent's reconcile phase).
    pub(crate) fn update(&self, root: Rc<RNode>, anim: Option<Animation>, stats: &mut RenderStats) {
        self.anim.set(anim);
        let t0 = Instant::now();
        // The commit (guard drop) runs the display cycle — cursor update → `hitTest:` on this
        // view — so it happens after every borrow of this surface was released.
        let tx = Transaction::begin();
        self.reconcile(&root, anim);
        let old = self.tree.replace(Some(root));
        self.run_pending_recull();
        let t1 = Instant::now();
        drop(tx);
        let t2 = Instant::now();
        drop(old);
        self.refresh_tooltips();
        let t3 = Instant::now();
        self.ax_tree_changed();
        stats.reconcile += t1 - t0;
        stats.commit += t2 - t1;
        stats.finish += t3 - t2;
        stats.accessibility += t3.elapsed();
    }

    fn native_view(&self, key: u64) -> Option<Retained<NSView>> {
        self.natives.try_borrow().ok()?.get(&key).map(|m| m.view.clone())
    }

    fn ax_tree_changed(&self) {
        let tree = self.tree.try_borrow().ok().and_then(|t| t.clone());
        self.ax.tree_changed(&self.view, tree.as_deref(), &|k| self.native_view(k));
    }

    fn ax_children(&self) -> Retained<NSArray> {
        let tree = self.tree.try_borrow().ok().and_then(|t| t.clone());
        self.ax.children(&self.view, tree.as_deref(), &|k| self.native_view(k))
    }

    /// `screen`: Cocoa screen coordinates (`accessibilityHitTest:`).
    fn ax_hit_test(&self, v: &HostView, screen: NSPoint) -> Option<Retained<AnyObject>> {
        let w = v.window()?;
        let p = v.convertPoint_fromView(w.convertPointFromScreen(screen), None);
        self.ax.hit_test(Point::new(p.x, p.y), screen)
    }

    /// Reconciles `root` into the layer planes and native views (inside the caller's
    /// transaction), then publishes the hit-test snapshot's culled set.
    fn reconcile(&self, root: &RNode, anim: Option<Animation>) {
        self.reconciling.set(true);
        let culled = {
            let _reconciling = ClearOnDrop(&self.reconciling);
            let mut rec = self.rec.borrow_mut();
            rec.scheme = self.scheme.get();
            let visible = self.visible.get();
            rec.update(root, &mut SurfaceSink { s: self }, anim, visible);
            std::mem::take(&mut rec.culled)
        };
        drop(self.culled.replace(culled));
    }

    /// See [`Host::layer_identities`].
    fn layer_identities(&self, surface: u64, out: &mut Vec<crate::testing::LayerIdentity>) {
        self.rec.borrow().identities(surface, out);
        let docs: Vec<(u64, Rc<Surface>)> = self.natives.borrow().iter().filter_map(|(k, m)| m.scroll.as_ref().map(|s| (*k, s.doc.clone()))).collect();
        for (key, doc) in docs {
            doc.layer_identities(key, out);
        }
    }

    /// Re-reconciles the last tree (lazy rows after scrolling). A bounds change fired from inside
    /// a reconcile (first responder scrolled into view, document resized) runs after it.
    fn recull(&self) {
        if self.reconciling.get() {
            self.recull_pending.set(true);
            return;
        }
        self.recull_pending.set(true);
        let _tx = Transaction::begin();
        self.run_pending_recull();
    }

    /// Pending re-culls (bounded: a reconcile that keeps moving the clip bounds must not spin).
    fn run_pending_recull(&self) {
        for _ in 0..3 {
            if !self.recull_pending.replace(false) {
                return;
            }
            let tree = self.tree.borrow().clone();
            let Some(t) = tree else { return };
            self.reconcile(&t, None);
        }
        self.recull_pending.set(false);
    }

    fn plane(&self, i: u32) -> Retained<CALayer> {
        let mtm = MainThreadMarker::new().unwrap();
        let mut planes = self.planes.borrow_mut();
        while planes.len() <= i as usize {
            let (pv, root) = PlaneView::new(mtm);
            pv.setFrame(self.view.bounds());
            pv.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
            planes.push((pv, root));
        }
        planes[i as usize].1.clone()
    }

    fn arrange(&self, planes_used: u32) {
        self.arrange_views(planes_used);
        let pending = std::mem::take(&mut *self.windowless_updates.borrow_mut());
        for (key, cx) in pending {
            let m = self.natives.borrow().get(&key).map(|m| (m.view.clone(), m.spec.clone()));
            if let Some((view, spec)) = m
                && view.window().is_some() {
                    spec.update(&view, &cx);
                }
        }
    }

    fn arrange_views(&self, planes_used: u32) {
        // Drop unused natives.
        let seen = self.seen_natives.borrow().clone();
        let gone: Vec<u64> = self.natives.borrow().keys().filter(|k| !seen.contains(k)).copied().collect();
        for k in gone {
            let removed = self.natives.borrow_mut().remove(&k);
            if let Some(m) = removed {
                m.spec.unmount(&m.view);
                m.view.removeFromSuperview();
            }
        }
        let extra: Vec<Retained<PlaneView>> = {
            let mut planes = self.planes.borrow_mut();
            let keep = (planes_used.max(1) as usize).min(planes.len());
            planes.drain(keep..).map(|(pv, _)| pv).collect()
        };
        for pv in extra {
            pv.removeFromSuperview();
        }
        let _ = self.plane(0);
        // Desired subview order, computed before touching AppKit (no borrow across AppKit calls).
        let mut desired: Vec<Retained<NSView>> = Vec::new();
        {
            let planes = self.planes.borrow();
            let natives = self.natives.borrow();
            let order = self.order.borrow();
            for (i, (pv, _)) in planes.iter().enumerate() {
                desired.push(Retained::into_super(pv.clone()));
                for (p, k) in order.iter() {
                    if *p as usize == i
                        && let Some(m) = natives.get(k) {
                            desired.push(m.view.clone());
                        }
                }
            }
        }
        let current = self.view.subviews();
        let same = current.len() == desired.len() && current.iter().zip(desired.iter()).all(|(a, b)| crate::render::same(&a, b));
        if same {
            return;
        }
        let mut prev: Option<Retained<NSView>> = None;
        for v in &desired {
            let in_place = match &prev {
                None => current.firstObject().map(|f| crate::render::same(&f, v)).unwrap_or(false),
                Some(p) => {
                    let subs = self.view.subviews();
                    let ip = subs.iter().position(|x| crate::render::same(&x, p));
                    let iv = subs.iter().position(|x| crate::render::same(&x, v));
                    matches!((ip, iv), (Some(a), Some(b)) if b == a + 1)
                }
            };
            if !in_place {
                self.view.addSubview_positioned_relativeTo(v, objc2_app_kit::NSWindowOrderingMode::Above, prev.as_deref());
            }
            prev = Some(v.clone());
        }
    }

    #[allow(clippy::too_many_arguments)] // mirrors `Sink::native`
    fn mount_native(&self, key: u64, spec: &Rc<dyn NativeSpec>, node: &RNode, abs: Rect, plane: u32, alpha: f64, anim: Option<Animation>) -> bool {
        self.seen_natives.borrow_mut().insert(key);
        self.order.borrow_mut().push((plane, key));
        let kind = spec.kind();
        let cx = match &node.kind {
            RKind::Native { cx, .. } => cx.clone(),
            _ => NativeCx::default(),
        };
        let existing = self.natives.borrow().get(&key).map(|m| m.kind == kind).unwrap_or(false);
        if !existing {
            let old = self.natives.borrow_mut().remove(&key);
            if let Some(old) = old {
                old.spec.unmount(&old.view);
                old.view.removeFromSuperview();
            }
            let (view, scroll) = if let RKind::Scroll(s) = &node.kind {
                let sm = ScrollMount::new(s.axis, s.shows_indicators);
                (Retained::into_super(sm.scroll.clone()), Some(sm))
            } else {
                (spec.make(&cx), None)
            };
            view.setWantsLayer(true);
            self.natives.borrow_mut().insert(key, NativeMount { view, kind, spec: spec.clone(), scroll });
        }
        let (view, scroll) = {
            let n = self.natives.borrow();
            let m = n.get(&key).unwrap();
            (m.view.clone(), m.scroll.clone())
        };
        let frame = NSRect::new(NSPoint::new(abs.origin.x, abs.origin.y), NSSize::new(abs.size.width, abs.size.height));
        if view.frame() != frame {
            if let (Some(a), true) = (anim, existing) {
                animate_view_frame(&view, frame, &a);
            } else {
                view.setFrame(frame);
            }
        }
        if (view.alphaValue() - alpha).abs() > 1e-6 {
            match (anim, existing) {
                (Some(a), true) => animate_view(&view, &a, move |v| v.setAlphaValue(alpha)),
                _ => view.setAlphaValue(alpha),
            }
        }
        // SwiftUI's `.opacity(0)` keeps a platform view in the hierarchy and visible to its own
        // machinery (a WKWebView keeps running requestAnimationFrame): alpha only, never hidden.
        if view.isHidden() {
            view.setHidden(false);
        }
        if let (Some(sm), RKind::Scroll(s)) = (scroll, &node.kind) {
            sm.update(s, self.scheme.get(), anim);
        } else {
            if view.window().is_none() {
                self.windowless_updates.borrow_mut().push((key, cx.clone()));
            }
            spec.update(&view, &cx);
        }
        true
    }

    fn refresh_tooltips(&self) {
        self.view.removeAllToolTips();
        let mut tips = Vec::new();
        let tree = self.tree.borrow().clone();
        if let (Some(t), Ok(rec)) = (tree, self.rec.try_borrow()) {
            collect_tooltips(&t, &rec.abs_frames, &mut tips);
        }
        let (rects, strings): (Vec<Rect>, Vec<Rc<str>>) = tips.into_iter().unzip();
        drop(self.tooltips.replace(strings));
        for (i, rect) in rects.into_iter().enumerate() {
            let r = NSRect::new(NSPoint::new(rect.origin.x, rect.origin.y), NSSize::new(rect.size.width, rect.size.height));
            unsafe { self.view.addToolTipRect_owner_userData(r, AsRef::<AnyObject>::as_ref(&*self.view), i as *mut std::ffi::c_void) };
        }
    }

    /// The document view of the mounted scroll view `scroll_key` (nested ones included).
    fn document_view(&self, scroll_key: u64) -> Option<Retained<NSView>> {
        let mounts: Vec<(u64, Rc<ScrollMount>)> = self.natives.try_borrow().ok()?.iter().filter_map(|(k, m)| m.scroll.clone().map(|s| (*k, s))).collect();
        mounts.into_iter().find_map(|(k, sm)| if k == scroll_key { Some(sm.doc.ns_view()) } else { sm.doc.document_view(scroll_key) })
    }

    /// Visible rect (document coordinates) of every mounted scroll view, nested ones included, by
    /// scroll node key: layout builds lazy rows around it.
    fn scroll_windows(&self, out: &mut HashMap<u64, Rect>) {
        let mounts: Vec<(u64, Rc<ScrollMount>)> = match self.natives.try_borrow() {
            Ok(n) => n.iter().filter_map(|(k, m)| m.scroll.clone().map(|s| (*k, s))).collect(),
            Err(_) => return,
        };
        for (k, sm) in mounts {
            let v = sm.scroll.documentVisibleRect();
            out.insert(k, Rect::new(v.origin.x, v.origin.y, v.size.width, v.size.height));
            sm.doc.scroll_windows(out);
        }
    }

    /// Visits every node of the last reconciled tree with its absolute frame (host view
    /// coordinates); scroll documents are visited at their current scroll offset (test probes).
    fn walk_abs(&self, f: &mut dyn FnMut(&RNode, Rect)) {
        let tree = self.tree.try_borrow().ok().and_then(|t| t.clone());
        if let Some(t) = tree {
            self.walk_node(&t, Point::ZERO, f);
        }
    }

    fn walk_node(&self, n: &RNode, origin: Point, f: &mut dyn FnMut(&RNode, Rect)) {
        let o = Point::new(origin.x + n.frame.origin.x, origin.y + n.frame.origin.y);
        f(n, Rect::from_origin_size(o, n.frame.size));
        if let RKind::Scroll(s) = &n.kind {
            let mount = self.natives.try_borrow().ok().and_then(|m| m.get(&n.key).and_then(|m| m.scroll.clone()));
            match mount {
                Some(sm) => {
                    let v = sm.scroll.documentVisibleRect();
                    sm.doc.walk_node(&s.content, Point::new(o.x - v.origin.x, o.y - v.origin.y), f);
                }
                None => self.walk_node(&s.content, o, f),
            }
        }
        for c in &n.children {
            self.walk_node(c, o, f);
        }
    }

    // ------------------------------------------------------------ hit testing

    /// Ancestor chain (outermost first) of the topmost hittable content under `p`, from the
    /// snapshot of the last completed reconcile (safe to call re-entrantly from AppKit).
    /// Absolute frames match the reconciler: the root's own origin counts once.
    fn hit_chain(&self, p: Point) -> Option<HitChain> {
        let tree = self.tree.try_borrow().ok()?.clone()?;
        let culled = self.culled.try_borrow().ok()?;
        let mut chain: Vec<(&RNode, Point)> = Vec::new();
        let mut result: Option<HitChain> = None;
        hit_walk(&tree, Point::ZERO, p, &mut chain, &mut result, &culled);
        result
    }

    /// Kind of what a click at `p` reaches (see `Host::hit_target_at`); scroll views resolve into
    /// their document surface through AppKit's own point conversion.
    fn hit_target(&self, p: Point) -> Option<String> {
        let (chain, _, native) = self.hit_chain(p)?;
        if let Some(k) = native {
            let m = self.natives.try_borrow().ok().and_then(|n| n.get(&k).map(|m| (m.view.clone(), m.scroll.clone())));
            let (view, scroll) = m?;
            if let Some(sm) = scroll {
                let d = sm.doc.view.convertPoint_fromView(NSPoint::new(p.x, p.y), Some(&self.view));
                return sm.doc.hit_target(Point::new(d.x, d.y));
            }
            return Some(format!("native:{}", view.class().name().to_string_lossy()));
        }
        if chain.iter().any(|i| i.enabled && i.button.is_some()) {
            return Some("button".into());
        }
        chain.iter().any(|i| i.enabled && i.is_pointer_target()).then(|| "tap".into())
    }

    /// Items of the context menu a right-click at `p` would show (scroll documents included, like
    /// [`Surface::hit_target`]).
    fn context_menu_items(&self, p: Point) -> Option<Vec<crate::native::MenuItem>> {
        let (chain, _, native) = self.hit_chain(p)?;
        if let Some(k) = native {
            let scroll = self.natives.try_borrow().ok().and_then(|n| n.get(&k).and_then(|m| m.scroll.clone()))?;
            let d = scroll.doc.view.convertPoint_fromView(NSPoint::new(p.x, p.y), Some(&self.view));
            return scroll.doc.context_menu_items(Point::new(d.x, d.y));
        }
        chain.iter().rev().find_map(|i| i.context_menu.as_ref().map(|f| f()))
    }

    fn hit_test_view(&self, v: &HostView, p: Point) -> *mut NSView {
        let b = v.bounds();
        if p.x < 0.0 || p.y < 0.0 || p.x > b.size.width || p.y > b.size.height {
            return std::ptr::null_mut();
        }
        match self.hit_chain(p) {
            None => std::ptr::null_mut(),
            Some((_, _, Some(native))) => {
                let nv = self.natives.try_borrow().ok().and_then(|n| n.get(&native).map(|m| m.view.clone()));
                match nv {
                    Some(nv) => {
                        let r: *mut NSView = unsafe { msg_send![&*nv, hitTest: NSPoint::new(p.x, p.y)] };
                        r
                    }
                    None => std::ptr::null_mut(),
                }
            }
            Some(_) => v as *const HostView as *mut NSView,
        }
    }

    fn selectable_text_at(&self, p: Point) -> Option<(u64, Rc<crate::text::TextLayout>, Point)> {
        fn walk(n: &RNode, o: Point, p: Point) -> Option<(u64, Rc<crate::text::TextLayout>, Point)> {
            let abs = Point::new(o.x + n.frame.origin.x, o.y + n.frame.origin.y);
            for c in n.children.iter().rev() {
                if let Some(r) = walk(c, abs, p) {
                    return Some(r);
                }
            }
            if let RKind::Text { layout, selectable: true, .. } = &n.kind
                && Rect::from_origin_size(abs, n.frame.size).contains(p) {
                    return Some((n.key, layout.clone(), abs));
                }
            None
        }
        let t = self.tree.try_borrow().ok()?.clone()?;
        walk(&t, Point::ZERO, p)
    }

    fn clear_selection(&self) {
        let old = self.selection.borrow_mut().take();
        if let (Some(s), Ok(rec)) = (old, self.rec.try_borrow()) {
            rec.set_text_selection(s.key, None);
        }
    }

    fn update_selection(&self, p: Point) {
        let range = {
            let mut sel = self.selection.borrow_mut();
            let Some(s) = sel.as_mut() else { return };
            s.focus = s.layout.index_at(Point::new(p.x - s.origin.x, p.y - s.origin.y));
            (s.key, s.anchor, s.focus)
        };
        let c = crate::native::selection_color(self.scheme.get());
        if let Ok(rec) = self.rec.try_borrow() {
            rec.set_text_selection(range.0, Some((range.1, range.2, c)));
        }
    }

    /// `copy:` — copies the selected text (`.textSelection(.enabled)`).
    pub(crate) fn copy_selection(&self) -> bool {
        let text = match &*self.selection.borrow() {
            Some(s) => s.layout.substring_utf16(s.anchor.min(s.focus), s.anchor.max(s.focus)),
            None => return false,
        };
        if text.is_empty() {
            return false;
        }
        crate::native::copy_to_pasteboard(&text);
        true
    }

    fn mouse_down(&self, v: &HostView, e: &NSEvent) {
        let p = local_point(v, e);
        self.clear_selection();
        if e.modifierFlags().contains(NSEventModifierFlags::Control) {
            self.context_menu(v, e);
            return;
        }
        let Some((chain, rects, _)) = self.hit_chain(p) else { return };
        let mut button_key = None;
        let mut button_rect = None;
        for (i, it) in chain.iter().enumerate().rev() {
            if it.button.is_some() && it.enabled {
                button_key = Some(rects[i].0);
                button_rect = Some(rects[i].1);
                break;
            }
            if it.is_pointer_target() {
                break;
            }
        }
        if let Some(k) = button_key {
            set_pressed(Some(k));
        } else if !chain.iter().any(|i| i.is_pointer_target() && i.enabled)
            && let Some((key, layout, origin)) = self.selectable_text_at(p) {
                let idx = layout.index_at(Point::new(p.x - origin.x, p.y - origin.y));
                *self.selection.borrow_mut() = Some(TextSelection { key, layout, origin, anchor: idx, focus: idx });
                // Only a key window's first responder changes (never pull focus from another app).
                if let Some(w) = v.window()
                    && w.isKeyWindow()
                {
                    w.makeFirstResponder(Some(v));
                }
            }
        *self.drag.borrow_mut() = Some(DragState { start: p, chain, button_key, button_rect, dragging: false, window_drag: false });
    }

    fn mouse_dragged(&self, v: &HostView, e: &NSEvent) {
        let p = local_point(v, e);
        if self.selection.borrow().is_some() {
            self.update_selection(p);
            return;
        }
        enum Step {
            Changed(Rc<crate::events::DragGesture>, DragValue),
            Press(Option<u64>),
            MoveWindow,
        }
        // Decide under the borrow, act after releasing it (callbacks / AppKit's drag loop).
        let step = {
            let mut st = self.drag.borrow_mut();
            let Some(d) = st.as_mut() else { return };
            if let Some(it) = d.chain.iter().rev().find(|i| i.drag.is_some() && i.enabled) {
                let g = it.drag.clone().unwrap();
                let dist = ((p.x - d.start.x).powi(2) + (p.y - d.start.y).powi(2)).sqrt();
                if !d.dragging && dist < g.min_distance {
                    return;
                }
                d.dragging = true;
                let o = it.drag_space_origin;
                Step::Changed(g, DragValue {
                    location: Point::new(p.x - o.x, p.y - o.y),
                    start_location: Point::new(d.start.x - o.x, d.start.y - o.y),
                    translation: Size::new(p.x - d.start.x, p.y - d.start.y),
                })
            } else if let (Some(k), Some(r)) = (d.button_key, d.button_rect) {
                Step::Press(if r.contains(p) { Some(k) } else { None })
            } else if self.movable_by_background.get() && !d.window_drag {
                d.window_drag = true;
                Step::MoveWindow
            } else {
                return;
            }
        };
        match step {
            Step::Changed(g, val) => {
                if let Some(f) = &g.on_changed {
                    f(val);
                }
            }
            Step::Press(k) => set_pressed(k),
            Step::MoveWindow => {
                if let Some(w) = v.window() {
                    w.performWindowDragWithEvent(e);
                }
            }
        }
    }

    fn mouse_up(&self, v: &HostView, e: &NSEvent) {
        let p = local_point(v, e);
        let Some(d) = self.drag.borrow_mut().take() else { return };
        set_pressed(None);
        if d.dragging {
            if let Some(it) = d.chain.iter().rev().find(|i| i.drag.is_some() && i.enabled) {
                let g = it.drag.as_ref().unwrap();
                let o = it.drag_space_origin;
                let val = DragValue {
                    location: Point::new(p.x - o.x, p.y - o.y),
                    start_location: Point::new(d.start.x - o.x, d.start.y - o.y),
                    translation: Size::new(p.x - d.start.x, p.y - d.start.y),
                };
                if let Some(f) = &g.on_ended {
                    f(val);
                }
            }
            return;
        }
        if d.window_drag {
            return;
        }
        if let (Some(_), Some(r)) = (d.button_key, d.button_rect) {
            if r.contains(p)
                && let Some(it) = d.chain.iter().rev().find(|i| i.button.is_some())
                    && let Some(a) = &it.button {
                        a();
                    }
            return;
        }
        let clicks = e.clickCount().max(1) as usize;
        for it in d.chain.iter().rev() {
            if !it.enabled {
                if it.is_pointer_target() {
                    return;
                }
                continue;
            }
            if let Some((_, f)) = it.taps.iter().find(|(c, _)| *c == clicks || (*c == 1 && clicks > 1 && !it.taps.iter().any(|(cc, _)| *cc == clicks)))
                && (*it.taps.iter().map(|(c, _)| c).max().unwrap() == clicks || clicks == 1) {
                    f();
                    return;
                }
            if !it.taps.is_empty() {
                return;
            }
        }
    }

    fn context_menu(&self, v: &HostView, e: &NSEvent) {
        let p = local_point(v, e);
        let Some((chain, _, _)) = self.hit_chain(p) else { return };
        if let Some(it) = chain.iter().rev().find(|i| i.context_menu.is_some()) {
            let items = (it.context_menu.as_ref().unwrap())();
            let menu: Retained<NSMenu> = build_menu(&items);
            NSMenu::popUpContextMenu_withEvent_forView(&menu, e, v);
        }
    }

    fn update_hover(&self, p: Option<Point>) {
        let now: Vec<(u64, Rc<Interaction>)> = match p.and_then(|p| self.hit_chain(p)) {
            Some((chain, rects, _)) => chain.into_iter().zip(rects).filter(|(i, _)| !i.hover.is_empty() || i.cursor.is_some()).map(|(i, (k, _))| (k, i)).collect(),
            None => Vec::new(),
        };
        let now_keys: HashSet<u64> = now.iter().map(|(k, _)| *k).collect();
        let entered: Vec<Rc<Interaction>> = {
            let prev = self.hovered.borrow();
            let prev_keys: HashSet<u64> = prev.iter().map(|(k, _)| *k).collect();
            now.iter().filter(|(k, _)| !prev_keys.contains(k)).map(|(_, it)| it.clone()).collect()
        };
        // Publish the new hover state first, then run cursor changes and handlers with no borrow
        // held (handlers may re-enter through a synchronous render).
        let prev = self.hovered.replace(now);
        for (k, it) in prev.iter().rev() {
            if !now_keys.contains(k) {
                for f in &it.hover {
                    f(false);
                }
                if it.cursor.is_some() {
                    crate::view::Cursor::pop();
                }
            }
        }
        for it in entered {
            if let Some(c) = it.cursor {
                c.push();
            }
            for f in &it.hover {
                f(true);
            }
        }
    }

    /// Hover state survives re-renders: refresh handlers for still-hovered keys and fire exits for
    /// nodes that vanished (SwiftUI `onDisappear` of hovered views pops the cursor). Runs inside a
    /// render, so the exit handlers are queued to run after it.
    fn reconcile_hover(&self) {
        let tree = self.tree.borrow().clone();
        let Some(t) = tree else { return };
        let mut live: HashMap<u64, Rc<Interaction>> = HashMap::new();
        collect_interactions(&t, &mut live);
        let prev = self.hovered.take();
        let mut keep = Vec::new();
        let mut gone = Vec::new();
        for (k, it) in prev {
            match live.get(&k) {
                Some(n) => keep.push((k, n.clone())),
                None => gone.push(it),
            }
        }
        drop(self.hovered.replace(keep));
        for it in gone {
            if it.cursor.is_some() {
                crate::view::Cursor::pop();
            }
            for f in &it.hover {
                let f = f.clone();
                after_render(move || f(false));
            }
        }
    }
}


/// Hit-test result: interactions from the hit leaf up, (key, absolute frame) of the chain, hit leaf.
type HitChain = (Vec<Rc<Interaction>>, Vec<(u64, Rect)>, Option<u64>);
type IdealSizeCallback = Rc<dyn Fn(Size, Option<Animation>)>;
type ShortcutEntry = (crate::events::KeyEquivalent, crate::events::Modifiers, Rc<dyn Fn()>);
type GeometryCall = (Rc<dyn Fn(Size)>, Size);

struct SurfaceSink<'a> {
    s: &'a Surface,
}

impl Sink for SurfaceSink<'_> {
    fn begin(&mut self) {
        self.s.order.borrow_mut().clear();
        self.s.seen_natives.borrow_mut().clear();
        self.s.windowless_updates.borrow_mut().clear();
    }
    fn plane_root(&mut self, index: u32) -> Retained<CALayer> {
        self.s.plane(index)
    }
    fn native(&mut self, key: u64, spec: &Rc<dyn NativeSpec>, node: &RNode, abs: Rect, plane: u32, alpha: f64, anim: Option<Animation>) -> bool {
        self.s.mount_native(key, spec, node, abs, plane, alpha, anim)
    }
    fn end(&mut self, planes: u32) {
        self.s.arrange(planes);
    }
    fn scale(&self) -> f64 {
        self.s.view.window().map(|w| w.backingScaleFactor()).unwrap_or(crate::metrics::DEFAULT_SCALE)
    }
}

fn animate_view_frame(view: &NSView, frame: NSRect, a: &Animation) {
    animate_view(view, a, move |v| v.setFrame(frame));
}

/// Runs `change` on `view` inside an `NSAnimationContext` group with `a`'s duration and curve.
fn animate_view(view: &NSView, a: &Animation, change: impl Fn(&NSView) + 'static) {
    let v = view.clone_retained();
    let dur = a.duration();
    let curve = a.curve;
    let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
        contain("ember-ui animate_view", || {
            let ctx = unsafe { ctx.as_ref() };
            ctx.setDuration(dur);
            if let Curve::Timing { c, .. } = curve {
                ctx.setTimingFunction(Some(&crate::animation::timing_function(c)));
            }
            ctx.setAllowsImplicitAnimation(true);
            change(&v);
        });
    });
    NSAnimationContext::runAnimationGroup_completionHandler(&block, None);
}

trait CloneRetained {
    fn clone_retained(&self) -> Retained<NSView>;
}

impl CloneRetained for NSView {
    fn clone_retained(&self) -> Retained<NSView> {
        unsafe { Retained::retain(self as *const NSView as *mut NSView).unwrap() }
    }
}

fn collect_tooltips(n: &RNode, frames: &HashMap<u64, Rect>, out: &mut Vec<(Rect, Rc<str>)>) {
    if let Some(it) = &n.interaction
        && let (Some(h), Some(r)) = (&it.help, frames.get(&n.key)) {
            out.push((*r, h.clone()));
        }
    for c in &n.children {
        collect_tooltips(c, frames, out);
    }
}

fn collect_interactions(n: &RNode, out: &mut HashMap<u64, Rc<Interaction>>) {
    if let Some(it) = &n.interaction {
        out.insert(n.key, it.clone());
    }
    for c in &n.children {
        collect_interactions(c, out);
    }
}

fn shape_contains(shape: &crate::shape::Shape, r: Rect, p: Point) -> bool {
    use crate::shape::Simple;
    match shape.simple(r) {
        Some(Simple::RoundRect { rect, radius, .. }) => {
            if !rect.contains(p) {
                return false;
            }
            let cx = p.x.clamp(rect.min_x() + radius, rect.max_x() - radius);
            let cy = p.y.clamp(rect.min_y() + radius, rect.max_y() - radius);
            (p.x - cx).powi(2) + (p.y - cy).powi(2) <= radius * radius + 1e-9
        }
        Some(Simple::Ellipse(e)) => {
            let rx = e.width() / 2.0;
            let ry = e.height() / 2.0;
            if rx <= 0.0 || ry <= 0.0 {
                return false;
            }
            ((p.x - e.mid_x()) / rx).powi(2) + ((p.y - e.mid_y()) / ry).powi(2) <= 1.0
        }
        None => {
            let path = shape.path_in(r).cg_path();
            unsafe { objc2_core_graphics::CGPath::contains_point(Some(&path), std::ptr::null(), CGPoint { x: p.x, y: p.y }, false) }
        }
    }
}

/// Whether `p` lies on the stroke of `path` drawn with `st` (dashes ignored: the whole ring).
fn stroke_contains(path: &crate::shape::PathData, st: &crate::shape::StrokeStyle, p: Point) -> bool {
    use crate::shape::{LineCap, LineJoin};
    use objc2_core_graphics::{CGLineCap, CGLineJoin, CGPath};
    if st.line_width <= 0.0 {
        return false;
    }
    let cap = match st.line_cap {
        LineCap::Butt => CGLineCap::Butt,
        LineCap::Round => CGLineCap::Round,
        LineCap::Square => CGLineCap::Square,
    };
    let join = match st.line_join {
        LineJoin::Miter => CGLineJoin::Miter,
        LineJoin::Round => CGLineJoin::Round,
        LineJoin::Bevel => CGLineJoin::Bevel,
    };
    let cg = path.cg_path();
    // SAFETY: valid path, null transform.
    let Some(ring) = (unsafe { CGPath::new_copy_by_stroking_path(Some(&cg), std::ptr::null(), st.line_width, cap, join, st.miter_limit) }) else {
        return false;
    };
    unsafe { CGPath::contains_point(Some(&ring), std::ptr::null(), CGPoint { x: p.x, y: p.y }, false) }
}

/// Reverse paint-order walk; records the chain of the topmost hit.
fn hit_walk<'a>(n: &'a RNode, origin: Point, p: Point, chain: &mut Vec<(&'a RNode, Point)>, result: &mut Option<HitChain>, culled: &HashSet<u64>) -> bool {
    if !n.hit_testing || n.opacity <= 0.0 || culled.contains(&n.key) {
        return false;
    }
    let abs = Point::new(origin.x + n.frame.origin.x, origin.y + n.frame.origin.y);
    let rect = Rect::from_origin_size(abs, n.frame.size);
    if let Some(clip) = &n.clip
        && !shape_contains(clip, rect, p) {
            return false;
        }
    chain.push((n, abs));
    for c in n.children.iter().rev() {
        if hit_walk(c, abs, p, chain, result, culled) {
            chain.pop();
            return true;
        }
    }
    let local = Point::new(p.x - abs.x, p.y - abs.y);
    let lr = Rect::from_origin_size(Point::ZERO, n.frame.size);
    let mut native = None;
    let own_hit = match &n.kind {
        RKind::Text { .. } | RKind::Image { .. } | RKind::Canvas { .. } => rect.contains(p),
        RKind::Native { .. } | RKind::Scroll(_) => {
            if rect.contains(p) {
                native = Some(n.key);
                true
            } else {
                false
            }
        }
        RKind::Shape { shape, draw, fg, .. } => {
            use crate::shape::ShapeDraw;
            let paint = match draw {
                ShapeDraw::Fill(pp) | ShapeDraw::Stroke(pp, _) | ShapeDraw::StrokeBorder(pp, _) => pp.resolved(fg),
            };
            let clear = paint.as_color().map(|c| c.is_clear()).unwrap_or(false);
            // SwiftUI: a stroked shape hit-tests on its stroke only — a `.overlay(RoundedRectangle
            // .strokeBorder(..))` card border never swallows clicks meant for the card's content.
            !clear
                && match draw {
                    ShapeDraw::Fill(_) => shape_contains(shape, lr, local),
                    ShapeDraw::Stroke(_, st) => stroke_contains(&shape.path_in(lr), st, local),
                    ShapeDraw::StrokeBorder(_, st) => stroke_contains(&shape.inset_path_in(lr, st.line_width / 2.0), st, local),
                }
        }
        RKind::Group => false,
    } || n.interaction.as_ref().and_then(|i| i.content_shape.as_ref()).map(|s| shape_contains(s, lr, local)).unwrap_or(false);
    if own_hit {
        let inter: Vec<Rc<Interaction>> = chain.iter().filter_map(|(c, _)| c.interaction.clone()).collect();
        let rects: Vec<(u64, Rect)> = chain.iter().filter(|(c, _)| c.interaction.is_some()).map(|(c, a)| (c.key, Rect::from_origin_size(*a, c.frame.size))).collect();
        *result = Some((inter, rects, native));
        chain.pop();
        return true;
    }
    chain.pop();
    false
}

// ---------------------------------------------------------------- scroll mounts

pub(crate) struct ScrollMount {
    pub scroll: Retained<NSScrollView>,
    doc: Rc<Surface>,
    observer: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>,
    axis: crate::geometry::Axis,
    /// Document rect the last layout built lazy rows for.
    window: Cell<Rect>,
    /// `.id`s of lazy rows that were not built, with their document rects (`ScrollProxy`).
    lazy_ids: RefCell<Vec<(u64, Rect)>>,
}

impl ScrollMount {
    fn new(axis: crate::geometry::Axis, shows: bool) -> Rc<ScrollMount> {
        let sv = crate::native::scroll::make_scroll_view(axis, shows);
        let doc = Surface::new();
        sv.setDocumentView(Some(&doc.view));
        let sm = Rc::new(ScrollMount {
            scroll: sv.clone(),
            doc,
            observer: RefCell::new(None),
            axis,
            window: Cell::new(Rect::new(-1e9, -1e9, 2e9, 2e9)),
            lazy_ids: RefCell::new(Vec::new()),
        });
        let weak = Rc::downgrade(&sm);
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            contain("ember-ui scroll bounds change", || {
                if let Some(sm) = weak.upgrade() {
                    sm.refresh_visible();
                    sm.doc.recull();
                    sm.relayout_if_needed();
                }
            });
        });
        let clip = sv.contentView();
        let obs = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(objc2_app_kit::NSViewBoundsDidChangeNotification),
                Some(&clip),
                None,
                &block,
            )
        };
        *sm.observer.borrow_mut() = Some(obs);
        sm
    }

    fn refresh_visible(&self) {
        let r = self.scroll.documentVisibleRect();
        self.doc.visible.set(Some(Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)));
    }

    /// Lazy rows are built for the visible rect ± one viewport: once scrolling brings the visible
    /// rect within half a viewport of that window's edge, lay out again (next run-loop turn, before
    /// the frame is committed) so rows exist before they show.
    fn relayout_if_needed(&self) {
        let v = self.scroll.documentVisibleRect();
        let w = self.window.get();
        let (lead, trail) = match self.axis {
            crate::geometry::Axis::Vertical => (v.origin.y - v.size.height / 2.0 < w.min_y(), v.origin.y + v.size.height * 1.5 > w.max_y()),
            crate::geometry::Axis::Horizontal => (v.origin.x - v.size.width / 2.0 < w.min_x(), v.origin.x + v.size.width * 1.5 > w.max_x()),
        };
        let doc = self.doc.size();
        let at_start = match self.axis {
            crate::geometry::Axis::Vertical => w.min_y() <= 0.0,
            crate::geometry::Axis::Horizontal => w.min_x() <= 0.0,
        };
        let at_end = match self.axis {
            crate::geometry::Axis::Vertical => w.max_y() >= doc.height,
            crate::geometry::Axis::Horizontal => w.max_x() >= doc.width,
        };
        if (lead && !at_start) || (trail && !at_end) {
            invalidate();
        }
    }

    fn update(self: &Rc<Self>, s: &crate::rtree::RScroll, scheme: ColorScheme, anim: Option<Animation>) {
        configure_scroll_view(&self.scroll, s.axis, s.shows_indicators);
        let sz = NSSize::new(s.content_size.width, s.content_size.height);
        if self.doc.view.frame().size != sz {
            self.doc.view.setFrameSize(sz);
        }
        self.doc.scheme.set(scheme);
        self.refresh_visible();
        self.window.set(s.window);
        drop(self.lazy_ids.replace(s.lazy_ids.clone()));
        // Timed as part of the parent's reconcile phase.
        self.doc.update(s.content.clone(), anim, &mut RenderStats::default());
        if let Some(p) = &s.proxy {
            // Weak: the proxy never keeps a removed scroll view (and its document surface) alive;
            // the natives map owns the mount.
            let target: Rc<dyn ScrollTarget> = self.clone();
            p.0.borrow_mut().target = Some(Rc::downgrade(&target));
            let p2 = p.clone();
            after_render(move || p2.apply_pending());
        }
    }
}

impl ScrollTarget for ScrollMount {
    fn scroll_to(&self, id: u64, anchor: Option<UnitPoint>, anim: Option<Animation>) -> bool {
        let tree = self.doc.tree.borrow().clone();
        let Some(t) = tree else { return false };
        // A lazy row that was not built still has its slot in the document.
        let lazy = || self.lazy_ids.borrow().iter().find(|(i, _)| *i == id).map(|(_, r)| *r);
        let Some(r) = t.find_id(id, Point::ZERO).or_else(lazy) else { return false };
        let vis = self.scroll.documentVisibleRect();
        let doc = self.doc.size();
        let (target_x, target_y) = match self.axis {
            crate::geometry::Axis::Vertical => {
                let y = match anchor {
                    Some(a) => r.min_y() + a.y * r.height() - a.y * vis.size.height,
                    None => {
                        if r.min_y() < vis.origin.y {
                            r.min_y()
                        } else if r.max_y() > vis.origin.y + vis.size.height {
                            r.max_y() - vis.size.height
                        } else {
                            vis.origin.y
                        }
                    }
                };
                (vis.origin.x, y.clamp(0.0, (doc.height - vis.size.height).max(0.0)))
            }
            crate::geometry::Axis::Horizontal => {
                let x = match anchor {
                    Some(a) => r.min_x() + a.x * r.width() - a.x * vis.size.width,
                    None => r.min_x(),
                };
                (x.clamp(0.0, (doc.width - vis.size.width).max(0.0)), vis.origin.y)
            }
        };
        let clip = self.scroll.contentView();
        let pt = NSPoint::new(target_x, target_y);
        match anim {
            Some(a) => {
                let dur = a.duration();
                let curve = a.curve;
                let c2 = clip.clone();
                let sv = self.scroll.clone();
                let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
                    contain("ember-ui scroll_to animation", || {
                        let ctx = unsafe { ctx.as_ref() };
                        ctx.setDuration(dur);
                        if let Curve::Timing { c, .. } = curve {
                            ctx.setTimingFunction(Some(&crate::animation::timing_function(c)));
                        }
                        let anim_clip: Retained<objc2_app_kit::NSClipView> = unsafe { msg_send![&*c2, animator] };
                        anim_clip.setBoundsOrigin(pt);
                        let _ = &sv;
                    });
                });
                let sv2 = self.scroll.clone();
                let c3 = clip.clone();
                let done = RcBlock::new(move || sv2.reflectScrolledClipView(&c3));
                NSAnimationContext::runAnimationGroup_completionHandler(&block, Some(&done));
            }
            None => {
                clip.scrollToPoint(pt);
                self.scroll.reflectScrolledClipView(&clip);
            }
        }
        true
    }
}

impl Drop for ScrollMount {
    fn drop(&mut self) {
        if let Some(o) = self.observer.borrow_mut().take() {
            unsafe { NSNotificationCenter::defaultCenter().removeObserver(AsRef::<AnyObject>::as_ref(&*o)) };
        }
    }
}

// ---------------------------------------------------------------- Host

#[derive(Default)]
struct LifecycleState {
    appeared: HashSet<(u64, usize)>,
    disappear: HashMap<(u64, usize), Rc<dyn Fn()>>,
    changes: HashMap<(u64, usize), u64>,
    tasks: HashMap<(u64, usize), u64>,
    geometry: HashMap<(u64, usize), Size>,
}

pub(crate) struct HostInner {
    root: Box<dyn Fn() -> View>,
    surface: Rc<Surface>,
    scopes: RefCell<ScopeStore>,
    prev_anim: RefCell<HashMap<u64, u64>>,
    life: RefCell<LifecycleState>,
    shortcuts: RefCell<Vec<Shortcut>>,
    ideal_cb: RefCell<Option<IdealSizeCallback>>,
    popovers: RefCell<HashMap<u64, PopoverMount>>,
    last_ideal: Cell<Size>,
    scheme_override: Cell<Option<ColorScheme>>,
    monitor: RefCell<Option<KeyMonitor>>,
    alive: Cell<bool>,
    rendering: Cell<bool>,
    /// A render was requested while this host was rendering.
    rerender: Cell<bool>,
    /// Bounds of the last layout (`setFrameSize:` with an unchanged size does not re-render).
    laid_out_bounds: Cell<Size>,
    /// `LazyVStack` row sizes across renders (only rows near the visible window are measured).
    lazy_rows: RefCell<crate::layout::LazyRows>,
}

/// A root ember-ui view hosted in an `NSView` (window content, panel, popover).
#[derive(Clone)]
pub struct Host {
    inner: Rc<HostInner>,
}

impl Host {
    /// Creates a host rendering `root()` on every update. Must be called on the main thread.
    pub fn new(root: impl Fn() -> View + 'static) -> Host {
        let surface = Surface::new();
        let inner = Rc::new(HostInner {
            root: Box::new(root),
            surface,
            scopes: RefCell::new(ScopeStore::default()),
            prev_anim: RefCell::new(HashMap::new()),
            life: RefCell::new(LifecycleState::default()),
            shortcuts: RefCell::new(Vec::new()),
            ideal_cb: RefCell::new(None),
            popovers: RefCell::new(HashMap::new()),
            last_ideal: Cell::new(Size::new(-1.0, -1.0)),
            scheme_override: Cell::new(None),
            monitor: RefCell::new(None),
            alive: Cell::new(true),
            rendering: Cell::new(false),
            rerender: Cell::new(false),
            laid_out_bounds: Cell::new(Size::new(-1.0, -1.0)),
            lazy_rows: RefCell::new(crate::layout::LazyRows::default()),
        });
        let weak = Rc::downgrade(&inner);
        *inner.surface.on_resize.borrow_mut() = Some(Rc::new(move || {
            // Size changes lay out and commit synchronously (live resize follows the window
            // frame); one arriving mid-render re-renders right after that render.
            if let Some(h) = weak.upgrade()
                && h.laid_out_bounds.get() != h.surface.size()
            {
                h.render(None);
            }
        }));
        // Shortcut dispatch (⌘R, Esc/Return default/cancel actions) for this host's key window.
        let weak = Rc::downgrade(&inner);
        let mon = KeyMonitor::local_key_down(move |ev: &KeyEvent| {
            let Some(h) = weak.upgrade() else { return false };
            h.handle_shortcut(ev)
        });
        *inner.monitor.borrow_mut() = Some(mon);
        let r: Rc<dyn Renderable> = inner.clone();
        register_host(Rc::downgrade(&r));
        Host { inner }
    }

    /// The `NSView` to install as window/panel/popover content.
    pub fn ns_view(&self) -> Retained<NSView> {
        self.inner.surface.ns_view()
    }

    /// Forces a colour scheme (`.preferredColorScheme`); `None` follows the view's appearance.
    pub fn set_color_scheme(&self, s: Option<ColorScheme>) {
        self.inner.scheme_override.set(s);
        invalidate();
    }

    /// Called after every render whose ideal (unconstrained) root size changed, with the
    /// animation of that update (overlay panel / popover sizing).
    pub fn on_ideal_size(&self, f: impl Fn(Size, Option<Animation>) + 'static) {
        *self.inner.ideal_cb.borrow_mut() = Some(Rc::new(f));
    }

    /// Lets drags on non-interactive content move the window (`isMovableByWindowBackground`).
    pub fn set_movable_by_background(&self, b: bool) {
        self.inner.surface.movable_by_background.set(b);
    }

    /// Absolute frame (host view coordinates) of a node identified by `.id(x)`.
    pub fn frame_of_id(&self, id: impl std::hash::Hash) -> Option<Rect> {
        let t = self.inner.surface.tree.borrow().clone()?;
        t.find_id(crate::view::hash_of(&id), Point::ZERO)
    }

    /// Absolute frame (host view coordinates) of the first `Text` showing exactly `text` (scroll
    /// documents at their current scroll offset) — UI tests locate click targets with it.
    pub fn frame_of_text(&self, text: &str) -> Option<Rect> {
        self.frames_of_text(text).into_iter().next()
    }

    /// Frames of every `Text` showing exactly `text`, in paint order (see [`Host::frame_of_text`]).
    pub fn frames_of_text(&self, text: &str) -> Vec<Rect> {
        let mut out = Vec::new();
        self.inner.surface.walk_abs(&mut |n, r| {
            if matches!(&n.kind, RKind::Text { layout, .. } if layout.string == text) {
                out.push(r);
            }
        });
        out
    }

    /// Frames of every enabled `Button`, in paint order (scroll documents at their current
    /// offset) — UI tests click icon-only buttons (toggles, record/stop) with it.
    pub fn button_frames(&self) -> Vec<Rect> {
        let mut out = Vec::new();
        self.inner.surface.walk_abs(&mut |n, r| {
            if n.interaction.as_ref().is_some_and(|i| i.enabled && i.button.is_some()) {
                out.push(r);
            }
        });
        out
    }

    /// Every `Text` string with its absolute frame (same walk as [`Host::frames_of_text`]) — dev
    /// live-QA assertions (`assert-text` by pattern, timer sampling).
    pub fn texts(&self) -> Vec<(String, Rect)> {
        let mut out = Vec::new();
        self.inner.surface.walk_abs(&mut |n, r| {
            if let RKind::Text { layout, .. } = &n.kind {
                out.push((layout.string.clone(), r));
            }
        });
        out
    }

    /// Test support: every reconciler-mounted layer of the window content and of each scroll
    /// document (`surface` = 0 for the content, the scroll view's node key for a document).
    #[doc(hidden)]
    pub fn layer_identities(&self) -> Vec<crate::testing::LayerIdentity> {
        let mut out = Vec::new();
        self.inner.surface.layer_identities(0, &mut out);
        out
    }

    /// Frame of the last reconciled root node (host view coordinates) — dev live-QA asserts it
    /// tracks the window bounds during live resize.
    pub fn root_frame(&self) -> Option<Rect> {
        self.inner.surface.tree.borrow().as_ref().map(|t| t.frame)
    }

    /// What a click at `p` (host view coordinates) reaches, from the same hit chain the mouse
    /// handlers use (scroll documents included, at their current offset): `"native:<NSView
    /// class>"`, `"button"`, `"tap"` (any other enabled pointer target), or `None` when nothing
    /// interactive is hit — dev live-QA `assert-hit`.
    pub fn hit_target_at(&self, p: Point) -> Option<String> {
        self.inner.surface.hit_target(p)
    }

    /// The context menu a right-click at `p` (host view coordinates) would pop up, built but never
    /// shown — dev live-QA performs its items without a menu-tracking session.
    pub fn context_menu_at(&self, p: Point) -> Option<Retained<NSMenu>> {
        self.inner.surface.context_menu_items(p).map(|items| build_menu(&items))
    }

    pub fn ideal_size(&self) -> Size {
        self.inner.last_ideal.get()
    }

    /// Synchronous render (no animation).
    pub fn render_now(&self) {
        self.inner.render(None);
    }

    /// Stops rendering (window closed).
    pub fn close(&self) {
        self.inner.alive.set(false);
        self.inner.monitor.borrow_mut().take();
    }
}

/// A shown `.popover`: `NSPopover` + its own ember-ui host.
struct PopoverMount {
    handle: Rc<crate::appkit::PopoverHandle>,
    host: Host,
    content: Rc<RefCell<Rc<dyn Fn() -> View>>>,
}

impl HostInner {
    /// `.popover(isPresented:arrowEdge:)`: shows/updates/closes `NSPopover`s after each render.
    fn sync_popovers(&self, reqs: Vec<crate::rtree::PopoverReq>) {
        let mut live: HashSet<u64> = HashSet::new();
        for req in reqs {
            if !req.presented.get() {
                continue;
            }
            live.insert(req.key);
            let existing = self.popovers.borrow().get(&req.key).map(|m| m.content.clone());
            match existing {
                Some(content) => *content.borrow_mut() = req.content.clone(),
                None => {
                    // Inside a scroll view the anchor rect is in document coordinates: present
                    // relative to that document view (it scrolls with it). NSPopover silently
                    // refuses while the anchor's window is not on screen: skip, a later render
                    // presents it.
                    let anchor: Retained<NSView> = match req.scroll {
                        Some(k) => match self.surface.document_view(k) {
                            Some(v) => v,
                            None => continue,
                        },
                        None => self.surface.ns_view(),
                    };
                    if !anchor.window().is_some_and(|w| w.isVisible()) {
                        continue;
                    }
                    let content: Rc<RefCell<Rc<dyn Fn() -> View>>> = Rc::new(RefCell::new(req.content.clone()));
                    let c2 = content.clone();
                    let host = Host::new(move || {
                        let content = c2.borrow().clone();
                        content()
                    });
                    host.set_color_scheme(Some(req.scheme));
                    host.inner.render(None);
                    let size = host.ideal_size();
                    let presented = req.presented.clone();
                    let handle = Rc::new(crate::appkit::present_popover(&anchor, req.anchor, req.edge, host.ns_view(), size, Rc::new(move || {
                        if presented.get() {
                            presented.set(false);
                        }
                    })));
                    let pk = req.key;
                    host.on_ideal_size(move |s, _| {
                        POPOVER_RESIZE.with(|r| r.borrow_mut().push((pk, s)));
                        invalidate();
                    });
                    host.inner.surface.view.setFrameSize(NSSize::new(size.width, size.height));
                    self.popovers.borrow_mut().insert(req.key, PopoverMount { handle, host, content });
                }
            }
        }
        // Size changes reported by popover content hosts.
        let resizes: Vec<(u64, Size)> = POPOVER_RESIZE.with(|r| std::mem::take(&mut *r.borrow_mut()));
        for (k, s) in resizes {
            let handle = self.popovers.borrow().get(&k).map(|m| m.handle.clone());
            if let Some(h) = handle {
                h.set_content_size(s);
            }
        }
        let gone: Vec<u64> = self.popovers.borrow().keys().filter(|k| !live.contains(k)).copied().collect();
        for k in gone {
            let removed = self.popovers.borrow_mut().remove(&k);
            if let Some(m) = removed {
                if m.handle.is_shown() {
                    m.handle.close();
                }
                m.host.close();
            }
        }
    }

    fn scheme(&self) -> ColorScheme {
        self.scheme_override.get().unwrap_or_else(|| self.surface.effective_scheme())
    }

    fn handle_shortcut(&self, ev: &KeyEvent) -> bool {
        let Some(w) = self.surface.view.window() else { return false };
        if !w.isKeyWindow() {
            return false;
        }
        let sc: Vec<ShortcutEntry> =
            self.shortcuts.borrow().iter().map(|s| (s.key, s.modifiers, s.action.clone())).collect();
        for (k, m, a) in sc {
            if k.matches(ev, m) {
                a();
                return true;
            }
        }
        false
    }

    fn run_lifecycle(&self, entries: Vec<(u64, Lifecycle)>) {
        let cbs = lifecycle_callbacks(&mut self.life.borrow_mut(), entries);
        for cb in cbs {
            after_render(cb);
        }
    }
}

/// Diffs this frame's lifecycle hooks against the previous frame and returns the callbacks to run
/// (onDisappear, onAppear, onChange/task, geometry changes - in that order).
fn lifecycle_callbacks(life: &mut LifecycleState, entries: Vec<(u64, Lifecycle)>) -> Vec<Box<dyn FnOnce()>> {
    let mut seen: HashSet<(u64, usize)> = HashSet::new();
    let mut counter: HashMap<u64, usize> = HashMap::new();
    let mut appear = Vec::new();
    let mut calls: Vec<Rc<dyn Fn()>> = Vec::new();
    let mut geo: Vec<GeometryCall> = Vec::new();
    let mut disappear_live: HashMap<(u64, usize), Rc<dyn Fn()>> = HashMap::new();
    for (key, l) in entries {
        let c = counter.entry(key).or_insert(0);
        let id = (key, *c);
        *c += 1;
        seen.insert(id);
        match l {
            Lifecycle::Appear(f) => {
                if !life.appeared.contains(&id) {
                    appear.push(f);
                }
            }
            Lifecycle::Disappear(f) => {
                disappear_live.insert(id, f);
            }
            Lifecycle::Change(h, f) => {
                if let Some(old) = life.changes.insert(id, h)
                    && old != h {
                        calls.push(f);
                    }
            }
            Lifecycle::Task(h, f) => {
                if life.tasks.insert(id, h) != Some(h) {
                    calls.push(f);
                }
            }
            Lifecycle::Geometry(s, f) => {
                if life.geometry.insert(id, s) != Some(s) {
                    geo.push((f, s));
                }
            }
        }
    }
    let gone: Vec<Rc<dyn Fn()>> = life.disappear.iter().filter(|(k, _)| !disappear_live.contains_key(k)).map(|(_, f)| f.clone()).collect();
    life.disappear = disappear_live;
    life.appeared = seen.clone();
    life.changes.retain(|k, _| seen.contains(k));
    life.tasks.retain(|k, _| seen.contains(k));
    life.geometry.retain(|k, _| seen.contains(k));
    let mut out: Vec<Box<dyn FnOnce()>> = Vec::new();
    for f in gone {
        out.push(Box::new(move || f()));
    }
    for f in appear.into_iter().chain(calls) {
        out.push(Box::new(move || f()));
    }
    for (f, s) in geo {
        out.push(Box::new(move || f(s)));
    }
    out
}


impl Renderable for HostInner {
    fn is_alive(&self) -> bool {
        self.alive.get()
    }

    fn is_rendering(&self) -> bool {
        self.rendering.get()
    }

    fn render(&self, anim: Option<Animation>) {
        if self.rendering.replace(true) {
            // Requested from inside this host's own render (a nested run loop or a synchronous
            // render request): the flush consumed `dirty`, so re-render once this pass is done.
            self.rerender.set(true);
            return;
        }
        self.render_pass(anim);
        if self.rerender.take() {
            invalidate();
        }
    }
}

impl HostInner {
    fn render_pass(&self, anim: Option<Animation>) {
        let _rendering = ClearOnDrop(&self.rendering);
        let t0 = Instant::now();
        let mut stats = RenderStats { animated: anim.is_some(), ..RenderStats::default() };
        let scheme = self.scheme();
        self.surface.scheme.set(scheme);
        let mut env = Env::new(scheme);
        if let Some(w) = self.surface.view.window() {
            env.display_scale = w.backingScaleFactor();
        }
        let env = Rc::new(env);
        let view = (self.root)();
        let bounds = self.surface.size();
        self.laid_out_bounds.set(bounds);
        let mut scroll_windows = HashMap::new();
        self.surface.scroll_windows(&mut scroll_windows);
        let t1 = Instant::now();
        let (frame, values) = {
            let mut scopes = self.scopes.borrow_mut();
            let mut lazy = self.lazy_rows.borrow_mut();
            scopes.begin_frame();
            lazy.begin();
            let prev = self.prev_anim.borrow();
            let mut cx = LayoutCx::new(&mut scopes, &prev, pressed_key(), env.display_scale);
            cx.scroll_windows = scroll_windows;
            cx.lazy_rows = Some(&mut lazy);
            let r = cx.run(&view, env.clone(), bounds, anim);
            scopes.end_frame();
            lazy.end();
            r
        };
        drop(self.prev_anim.replace(values));
        drop(self.shortcuts.replace(frame.shortcuts));
        stats.build = t1 - t0;
        stats.layout = t1.elapsed();
        let root = Rc::new(frame.root);
        self.surface.update(root, anim, &mut stats);
        let t2 = Instant::now();
        self.surface.reconcile_hover();
        self.run_lifecycle(frame.lifecycle);
        self.sync_popovers(frame.popovers);
        if frame.ideal_size != self.last_ideal.get() {
            self.last_ideal.set(frame.ideal_size);
            let cb = self.ideal_cb.borrow().clone();
            if let Some(cb) = cb {
                let s = frame.ideal_size;
                after_render(move || cb(s, anim));
            }
        }
        stats.finish += t2.elapsed();
        stats.total = t0.elapsed();
        record_render(stats, bounds, anim);
    }
}

/// Main-thread time of one host render by phase (benchmarks: [`record_render_stats`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderStats {
    /// Root closure: building the view tree.
    pub build: Duration,
    /// Layout incl. text measurement, `stateful` bodies and lifecycle collection.
    pub layout: Duration,
    /// Reconcile: diff + layer/native property application (scroll documents included).
    pub reconcile: Duration,
    /// `CATransaction` commit (display pass: text/canvas rasterization when top-level).
    pub commit: Duration,
    /// Hover/lifecycle bookkeeping, popovers, tooltips.
    pub finish: Duration,
    /// Accessibility tree refresh (only while an assistive client is attached).
    pub accessibility: Duration,
    pub total: Duration,
    pub animated: bool,
}

thread_local! {
    static RENDER_LOG: RefCell<Option<Vec<RenderStats>>> = const { RefCell::new(None) };
    static TRACE_RENDERS: bool = std::env::var_os("EMBER_UI_TRACE_RENDER").is_some();
}

/// Starts (`true`, clearing the log) or stops recording [`RenderStats`] of every host render.
pub fn record_render_stats(on: bool) {
    RENDER_LOG.with(|l| *l.borrow_mut() = on.then(Vec::new));
}

/// The renders recorded since the last call (recording stays on).
pub fn take_render_stats() -> Vec<RenderStats> {
    RENDER_LOG.with(|l| l.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default())
}

fn record_render(stats: RenderStats, bounds: Size, anim: Option<Animation>) {
    RENDER_LOG.with(|l| {
        if let Some(log) = l.borrow_mut().as_mut() {
            log.push(stats);
        }
    });
    // `EMBER_UI_TRACE_RENDER=1`: one stderr line per render (live diagnosis of stray animations).
    if TRACE_RENDERS.with(|t| *t) {
        eprintln!("ember-ui render {:.0}×{:.0} anim={anim:?} {stats:?}", bounds.width, bounds.height);
    }
}

/// An explicit `CATransaction` (actions disabled) committed when the guard drops — after the
/// borrows of the scope that opened it, and on unwind too (an unbalanced begin would swallow
/// every later commit).
struct Transaction;

impl Transaction {
    fn begin() -> Transaction {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        Transaction
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        CATransaction::commit();
    }
}

/// Clears a re-entrancy flag when its scope ends, unwinding included.
struct ClearOnDrop<'a>(&'a Cell<bool>);

impl Drop for ClearOnDrop<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

// ---------------------------------------------------------------- offscreen

/// Layout + reconcile `view` into a standalone layer tree (snapshots). Returns the root layer
/// (geometry flipped, origin top-left) and the laid-out size.
pub(crate) fn snapshot_tree(view: View, proposal: Option<Size>, scale: f64, scheme: ColorScheme) -> Result<(Retained<CALayer>, Size), String> {
    if MainThreadMarker::new().is_none() {
        return Err("snapshot_tree must run on the main thread".into());
    }
    let mut env = Env::new_snapshot(scheme);
    env.display_scale = scale;
    let env = Rc::new(env);
    let mut scopes = ScopeStore::default();
    // Settle like ImageRenderer/NSHostingView: run onAppear / geometry / change callbacks and
    // re-layout until state and size stop changing (max 6 passes).
    let mut life = LifecycleState::default();
    let mut prev_anim = HashMap::new();
    let mut frame_root = None;
    let mut bounds = proposal.unwrap_or(Size::ZERO);
    for pass in 0..6 {
        crate::state::take_dirty();
        if proposal.is_none() {
            // Measuring touches scopes without starting a frame, so no state is collected here.
            let mut cx = LayoutCx::new(&mut scopes, &prev_anim, None, scale);
            bounds = cx.size(&view, 1, &env, crate::geometry::Proposal::UNSPECIFIED);
        }
        let (f, values) = {
            scopes.begin_frame();
            let cx = LayoutCx::new(&mut scopes, &prev_anim, None, scale);
            let r = cx.run(&view, env.clone(), bounds, None);
            scopes.end_frame();
            r
        };
        prev_anim = values;
        let cbs = lifecycle_callbacks(&mut life, f.lifecycle);
        let had = !cbs.is_empty();
        for cb in cbs {
            cb();
        }
        frame_root = Some(f.root);
        if pass > 0 && (!had || !crate::state::take_dirty()) {
            break;
        }
    }
    let frame_root = frame_root.expect("frame");
    let root = CALayer::new();
    configure_new_layer(&root);
    root.setGeometryFlipped(true);
    root.setAnchorPoint(CGPoint { x: 0.0, y: 0.0 });
    root.setBounds(CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: bounds.width, height: bounds.height } });
    root.setPosition(CGPoint { x: 0.0, y: 0.0 });
    if std::env::var("EMBER_UI_DUMP").is_ok() {
        dump(&frame_root, 0);
    }
    let mut rec = Reconciler::new(scheme);
    let mut sink = SingleSink { root: root.clone(), scale };
    {
        let _tx = Transaction::begin();
        rec.update(&frame_root, &mut sink, None, None);
    }
    Ok((root, bounds))
}


fn dump(n: &RNode, depth: usize) {
    let kind = match &n.kind {
        RKind::Group => "group".to_string(),
        RKind::Text { layout, .. } => format!("text {:?}", layout.string),
        RKind::Shape { shape, draw, .. } => format!("shape {shape:?} {draw:?}"),
        RKind::Image { .. } => "image".into(),
        RKind::Canvas { .. } => "canvas".into(),
        RKind::Native { .. } => "native".into(),
        RKind::Scroll(_) => "scroll".into(),
    };
    eprintln!("{}{:x} {:?} op={} {}", "  ".repeat(depth), n.key & 0xffff, n.frame, n.opacity, kind);
    for c in &n.children {
        dump(c, depth + 1);
    }
}

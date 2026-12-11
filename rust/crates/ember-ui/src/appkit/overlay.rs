//! `OverlayPanel` — 1:1 port of LiveOverlay.swift's `OverlayPanel` (NSPanel subclass).
//!
//! Borderless + non-activating, floating at `.statusBar` level on every Space (including other
//! apps' full-screen Spaces), never key/main, excluded from screen capture. The panel is pinned
//! by its TOP-RIGHT corner: content-driven size changes recompute the origin synchronously inside
//! `setFrame:display:` (an async observer lagged a frame and the card shot past the screen edge
//! while blooming), and the rect is clamped 8 pt inside the pin screen's visible frame.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSAnimationContext, NSAppearanceCustomization, NSBackingStoreType, NSColor, NSPanel, NSScreen, NSStatusWindowLevel,
    NSView, NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowDelegate, NSWindowSharingType,
    NSWindowStyleMask,
};
use objc2_foundation::{NSRunLoopCommonModes, NSNotification, NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSSize, NSTimer};

use super::app::{mtm, ns_appearance};
use crate::animation::Animation;
use crate::color::ColorScheme;
use crate::guard::contain;
use crate::host::Host;

/// Distance kept from the visible-frame edges (`OverlayPanel.clamped`).
pub const OVERLAY_SCREEN_INSET: f64 = 8.0;
/// Initial pin inset from the screen's top-right corner (`OverlayController.show`).
pub const OVERLAY_PIN_INSET: f64 = 16.0;
/// `hide()` fade duration.
pub const OVERLAY_FADE_OUT: f64 = 0.18;

/// Origin that puts a `size` rect's top-right corner on `pin` (screen coordinates, y up).
pub fn pinned_origin(pin: NSPoint, size: NSSize) -> NSPoint {
    NSPoint::new(pin.x - size.width, pin.y - size.height)
}

/// `OverlayPanel.clamped` against a known visible frame: keeps the whole rect
/// [`OVERLAY_SCREEN_INSET`] inside `vis` (min edge wins when the rect is larger than the screen).
pub fn clamp_to_visible(rect: NSRect, vis: NSRect) -> NSRect {
    let i = OVERLAY_SCREEN_INSET;
    let (min_x, max_x) = (vis.origin.x, vis.origin.x + vis.size.width);
    let (min_y, max_y) = (vis.origin.y, vis.origin.y + vis.size.height);
    let mut r = rect;
    r.origin.x = r.origin.x.max(min_x + i).min((min_x + i).max(max_x - r.size.width - i));
    r.origin.y = r.origin.y.max(min_y + i).min((min_y + i).max(max_y - r.size.height - i));
    r
}

fn rect_contains(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x && p.x < r.origin.x + r.size.width && p.y >= r.origin.y && p.y < r.origin.y + r.size.height
}

/// Visible frame of the screen containing `p` (`?? NSScreen.main ?? screens.first`).
pub fn visible_frame_for(p: NSPoint) -> Option<NSRect> {
    let mtm = mtm();
    let screens = NSScreen::screens(mtm);
    let screen = screens
        .iter()
        .find(|s| rect_contains(s.frame(), p))
        .or_else(|| NSScreen::mainScreen(mtm))
        .or_else(|| screens.firstObject())?;
    Some(screen.visibleFrame())
}

/// Clamps `rect` onto the screen holding `pin` (`OverlayPanel.clamped(_:pin:)`).
pub fn clamped(rect: NSRect, pin: NSPoint) -> NSRect {
    match visible_frame_for(pin) {
        Some(vis) => clamp_to_visible(rect, vis),
        None => rect,
    }
}

/// Default pin: 16 pt inside the top-right of the main screen's visible frame.
pub fn default_pin() -> Option<NSPoint> {
    let mtm = mtm();
    let screen = NSScreen::mainScreen(mtm).or_else(|| NSScreen::screens(mtm).firstObject())?;
    let f = screen.visibleFrame();
    Some(NSPoint::new(f.origin.x + f.size.width - OVERLAY_PIN_INSET, f.origin.y + f.size.height - OVERLAY_PIN_INSET))
}

/// Window size `t` seconds into `anim` from `from` to `to` (springs may overshoot, like the
/// content they track); `done` once the animation has settled.
pub fn animated_size(from: NSSize, to: NSSize, anim: &Animation, t: f64) -> (NSSize, bool) {
    let t = t - anim.delay;
    if t <= 0.0 {
        return (from, false);
    }
    if t >= anim.duration() {
        return (to, true);
    }
    let p = anim.progress(t);
    (NSSize::new(from.width + (to.width - from.width) * p, from.height + (to.height - from.height) * p), false)
}

/// Which corner the bloom grows from: `(trailing, top)` by the pin's screen quadrant.
pub fn bloom_corner(corner: NSPoint, vis: NSRect) -> (bool, bool) {
    let mid_x = vis.origin.x + vis.size.width / 2.0;
    let mid_y = vis.origin.y + vis.size.height / 2.0;
    (corner.x >= mid_x, corner.y >= mid_y)
}

type MoveFn = Rc<dyn Fn(NSPoint)>;

pub struct PanelIvars {
    pin: Cell<Option<NSPoint>>,
    on_move: RefCell<Option<MoveFn>>,
}

define_class!(
    #[unsafe(super(NSPanel, NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIOverlayPanel"]
    #[ivars = PanelIvars]
    pub struct OverlayPanelView;

    impl OverlayPanelView {
        /// No text input inside — never take key focus from the call app.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            false
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }

        /// Only SIZE changes are re-pinned; plain moves (user drags) pass through.
        #[unsafe(method(setFrame:display:))]
        fn set_frame_display(&self, frame: NSRect, display: bool) {
            // Fallback after a contained panic: AppKit's frame unchanged.
            let r = contain("OverlayPanel.setFrame:display:", || self.repinned(frame)).unwrap_or(frame);
            // SAFETY: forwarding to NSWindow's implementation.
            let _: () = unsafe { msg_send![super(self), setFrame: r, display: display] };
        }
    }

    unsafe impl NSObjectProtocol for OverlayPanelView {}

    unsafe impl NSWindowDelegate for OverlayPanelView {
        /// User drags (and programmatic repins) report the new top-right corner.
        #[unsafe(method(windowDidMove:))]
        fn did_move(&self, _n: &NSNotification) {
            let f = self.frame();
            let corner = NSPoint::new(f.origin.x + f.size.width, f.origin.y + f.size.height);
            // Re-entrant move during `on_move` → skip; never hold the borrow across the callback.
            let cb = self.ivars().on_move.try_borrow().ok().and_then(|c| c.clone());
            if let Some(cb) = cb {
                contain("OverlayPanel.windowDidMove", || cb(corner));
            }
        }
    }
);

impl OverlayPanelView {
    fn repinned(&self, frame: NSRect) -> NSRect {
        let cur = self.frame();
        let resized = (frame.size.width - cur.size.width).abs() > 0.5 || (frame.size.height - cur.size.height).abs() > 0.5;
        match self.ivars().pin.get() {
            Some(pin) if resized => clamped(NSRect::new(pinned_origin(pin, frame.size), frame.size), pin),
            _ => frame,
        }
    }
}

fn set_size(panel: &OverlayPanelView, size: NSSize) {
    let f = panel.frame();
    if (f.size.width - size.width).abs() <= 0.01 && (f.size.height - size.height).abs() <= 0.01 {
        return;
    }
    panel.setFrame_display(NSRect::new(f.origin, size), true);
}

/// Owner handle of the overlay panel.
pub struct OverlayPanel {
    panel: Retained<OverlayPanelView>,
}

impl OverlayPanel {
    /// Creates the panel (120×40 like LiveOverlay) hosting the engine `content` view.
    pub fn new(content: &NSView) -> OverlayPanel {
        let mtm = mtm();
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(120.0, 40.0));
        let this = OverlayPanelView::alloc(mtm).set_ivars(PanelIvars { pin: Cell::new(None), on_move: RefCell::new(None) });
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        // SAFETY: NSPanel designated initializer.
        let p: Retained<OverlayPanelView> = unsafe {
            msg_send![super(this), initWithContentRect: rect, styleMask: style,
                      backing: NSBackingStoreType::Buffered, defer: false]
        };
        // SAFETY: we own the panel through `Retained`.
        unsafe { p.setReleasedWhenClosed(false) };
        p.setFloatingPanel(true);
        p.setBecomesKeyOnlyIfNeeded(true);
        p.setHidesOnDeactivate(false);
        // Not hidden with the app (⌘H / `open -j`): ordering a hideable window front in a hidden
        // app makes AppKit unhide = activate it and key the main window — a focus steal mid-call.
        p.setCanHide(false);
        p.setMovableByWindowBackground(true);
        p.setLevel(NSStatusWindowLevel);
        p.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        p.setOpaque(false);
        p.setBackgroundColor(Some(&NSColor::clearColor()));
        p.setHasShadow(true);
        p.setSharingType(NSWindowSharingType::None);
        p.setAnimationBehavior(NSWindowAnimationBehavior::UtilityWindow);
        p.setContentView(Some(content));
        p.setDelegate(Some(ProtocolObject::from_ref(&*p)));
        OverlayPanel { panel: p }
    }

    /// The logical top-right anchor; `None` = free.
    pub fn set_pin(&self, pin: Option<NSPoint>) {
        self.panel.ivars().pin.set(pin);
    }

    pub fn pin(&self) -> Option<NSPoint> {
        self.panel.ivars().pin.get()
    }

    /// `windowDidMove` with the new top-right corner (user drag re-learns the pin).
    pub fn on_move(&self, f: impl Fn(NSPoint) + 'static) {
        *self.panel.ivars().on_move.borrow_mut() = Some(Rc::new(f));
    }

    /// `repin()`: moves the current size so its top-right sits on the pin (clamped).
    pub fn repin(&self) {
        let Some(pin) = self.pin() else { return };
        let size = self.panel.frame().size;
        let r = clamped(NSRect::new(pinned_origin(pin, size), size), pin);
        self.panel.setFrameOrigin(r.origin);
    }

    /// Frame-animation hook: the engine calls this from every layout/animation tick with the
    /// content's ideal size (SwiftUI `sizingOptions = .preferredContentSize`). The resize is
    /// applied synchronously in the same tick as the content frame, re-pinned to the anchor,
    /// so window and content animate in lockstep.
    pub fn set_content_size(&self, size: NSSize) {
        set_size(&self.panel, size);
    }

    /// Makes the panel follow `host`'s ideal size (`NSHostingView.sizingOptions =
    /// .preferredContentSize`). Un-animated updates resize at once; animated ones are sampled
    /// every display frame along the SAME curve the engine gives the content, starting in the
    /// render that changed it, so window and content bloom/fold in lockstep. Each step goes
    /// through the pinned `setFrame:display:`.
    pub fn follow_host(&self, host: &Host) {
        let weak = Weak::from_retained(&self.panel);
        let running: Rc<RefCell<Option<Retained<NSTimer>>>> = Rc::new(RefCell::new(None));
        host.on_ideal_size(move |size, anim| {
            let Some(panel) = weak.load() else { return };
            let previous = running.borrow_mut().take();
            if let Some(t) = previous {
                t.invalidate();
            }
            let to = NSSize::new(size.width, size.height);
            let anim = match anim {
                Some(a) if a.duration() > 0.0 && !a.is_repeating() => a,
                _ => return set_size(&panel, to),
            };
            let from = panel.frame().size;
            let start = Instant::now();
            let weak = Weak::from_retained(&panel);
            let block = block2::RcBlock::new(move |timer: std::ptr::NonNull<NSTimer>| {
                // A contained panic stops the animation (`None` → invalidate).
                let keep = contain("OverlayPanel.follow_host timer", || {
                    let (size, done) = animated_size(from, to, &anim, start.elapsed().as_secs_f64());
                    let p = weak.load()?;
                    set_size(&p, size);
                    (!done).then_some(())
                });
                if keep.flatten().is_none() {
                    // SAFETY: AppKit passes the firing timer.
                    unsafe { timer.as_ref() }.invalidate();
                }
            });
            // SAFETY: block signature matches NSTimer's; the timer is added to the main run loop.
            let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(1.0 / 120.0, true, &block) };
            let rl = NSRunLoop::mainRunLoop();
            // SAFETY: Foundation run-loop mode constant (default + event tracking).
            unsafe { rl.addTimer_forMode(&timer, NSRunLoopCommonModes) };
            *running.borrow_mut() = Some(timer);
        });
    }

    pub fn frame(&self) -> NSRect {
        self.panel.frame()
    }

    pub fn set_frame_origin(&self, origin: NSPoint) {
        self.panel.setFrameOrigin(origin);
    }

    pub fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }

    pub fn order_front_regardless(&self) {
        self.panel.orderFrontRegardless();
    }

    /// `show()` for a hidden panel: alpha 0 → orderFrontRegardless → animator alpha 1
    /// (implicit NSAnimationContext duration, 0.25 s).
    pub fn fade_in(&self) {
        self.panel.setAlphaValue(0.0);
        self.panel.orderFrontRegardless();
        // SAFETY: `animator` returns a proxy of the same class.
        let proxy: Retained<NSWindow> = unsafe { msg_send![&*self.panel, animator] };
        proxy.setAlphaValue(1.0);
    }

    /// `hide()`: 0.18 s alpha fade, then orderOut and alpha reset; `done` runs afterwards.
    pub fn fade_out(&self, done: impl Fn() + 'static) {
        if !self.panel.isVisible() {
            return;
        }
        let p = self.panel.clone();
        let changes = RcBlock::new({
            let p = p.clone();
            move |ctx: std::ptr::NonNull<NSAnimationContext>| {
                contain("OverlayPanel.fade_out changes", || {
                    // SAFETY: AppKit passes a valid context.
                    unsafe { ctx.as_ref() }.setDuration(OVERLAY_FADE_OUT);
                    // SAFETY: `animator` returns a proxy of the same class.
                    let proxy: Retained<NSWindow> = unsafe { msg_send![&*p, animator] };
                    proxy.setAlphaValue(0.0);
                });
            }
        });
        let completion = RcBlock::new(move || {
            contain("OverlayPanel.fade_out completion", || {
                p.orderOut(None);
                p.setAlphaValue(1.0);
                done();
            });
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&changes, Some(&completion));
    }

    pub fn order_out(&self) {
        self.panel.orderOut(None);
    }

    /// The overlay follows the APP theme, not the system.
    pub fn set_appearance(&self, scheme: Option<ColorScheme>) {
        self.panel.setAppearance(ns_appearance(scheme).as_deref());
    }

    pub fn ns_panel(&self) -> &NSPanel {
        &self.panel
    }
}

impl Drop for OverlayPanel {
    fn drop(&mut self) {
        self.panel.setDelegate(None);
        self.panel.orderOut(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn pinned_origin_hangs_from_top_right() {
        let o = pinned_origin(NSPoint::new(1000.0, 800.0), NSSize::new(120.0, 40.0));
        assert_eq!((o.x, o.y), (880.0, 760.0));
    }

    #[test]
    fn clamp_keeps_8pt_inside_visible_frame() {
        let vis = r(0.0, 25.0, 1440.0, 850.0);
        let c = clamp_to_visible(r(1400.0, 860.0, 360.0, 300.0), vis);
        assert_eq!((c.origin.x, c.origin.y), (1440.0 - 360.0 - 8.0, 875.0 - 300.0 - 8.0));
        let c = clamp_to_visible(r(-50.0, 0.0, 120.0, 40.0), vis);
        assert_eq!((c.origin.x, c.origin.y), (8.0, 33.0));
        // Larger than the screen: the min edge wins (Swift's max(min, …) outer clamp).
        let c = clamp_to_visible(r(500.0, 500.0, 2000.0, 2000.0), vis);
        assert_eq!((c.origin.x, c.origin.y), (8.0, 33.0));
    }

    #[test]
    fn animated_size_tracks_curve_and_settles() {
        let a = Animation::ease_in_out(0.3);
        let (from, to) = (NSSize::new(120.0, 40.0), NSSize::new(360.0, 300.0));
        let (s, done) = animated_size(from, to, &a, 0.15);
        assert!(!done);
        assert!((s.width - 240.0).abs() < 1e-6 && (s.height - 170.0).abs() < 1e-6);
        let (s, done) = animated_size(from, to, &a, 0.31);
        assert!(done && s.width == 360.0);
        let (s, _) = animated_size(from, to, &a.delay(0.1), 0.05);
        assert_eq!(s.width, 120.0);
    }

    #[test]
    fn bloom_corner_by_quadrant() {
        let vis = r(0.0, 0.0, 1000.0, 800.0);
        assert_eq!(bloom_corner(NSPoint::new(984.0, 784.0), vis), (true, true));
        assert_eq!(bloom_corner(NSPoint::new(100.0, 100.0), vis), (false, false));
    }
}

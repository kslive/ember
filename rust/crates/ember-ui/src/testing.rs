//! UI test driver: hosts a [`Host`] in an offscreen, never-shown borderless window and delivers
//! synthesized `NSEvent`s the way `NSWindow.sendEvent:` routes them — `hitTest:` on the content
//! view, then the hit view's `mouseDown:` / `mouseDragged:` / `mouseUp:` (drags and the up go to
//! the view that took the down). `sendEvent:` itself drops mouse events for windows that are not
//! on screen, and nothing here is ordered on screen or activated: the process's activation
//! policy is set to `Prohibited`.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSAutoresizingMaskOptions, NSBackingStoreType, NSEvent, NSEventModifierFlags,
    NSEventType, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{kCFRunLoopDefaultMode, CFRunLoop};
use objc2_foundation::{NSNotificationCenter, NSPoint, NSProcessInfo, NSRect, NSSize};
use objc2::runtime::AnyObject;
use objc2_quartz_core::{CALayer, CAMediaTiming};

use crate::geometry::{Point, Size};
use crate::host::Host;

define_class!(
    /// The test window: `isKeyWindow` answers a test-controlled flag (never really key — no
    /// `makeKeyWindow`, no activation) and it refuses to become key.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUITestWindow"]
    #[ivars = Cell<bool>]
    struct KeyOverrideWindow;

    impl KeyOverrideWindow {
        #[unsafe(method(isKeyWindow))]
        fn is_key_window(&self) -> bool {
            self.ivars().get()
        }

        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            false
        }
    }
);

/// An offscreen window hosting one [`Host`].
pub struct TestWindow {
    window: Retained<NSWindow>,
    key: Retained<KeyOverrideWindow>,
    host: Host,
    /// The view that took the last mouse down (receives drags and the up).
    tracking: RefCell<Option<Retained<NSView>>>,
}

impl TestWindow {
    /// Installs `host` as the content of a borderless window of `size` far off screen (never
    /// ordered in) and renders it.
    pub fn new(host: &Host, size: Size) -> TestWindow {
        let mtm = MainThreadMarker::new().expect("ember-ui tests must run on the main thread");
        NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        let rect = NSRect::new(NSPoint::new(-30000.0, -30000.0), NSSize::new(size.width, size.height));
        let this = KeyOverrideWindow::alloc(mtm).set_ivars(Cell::new(false));
        // SAFETY: NSWindow's designated initializer with valid arguments.
        let key: Retained<KeyOverrideWindow> = unsafe {
            msg_send![super(this), initWithContentRect: rect, styleMask: NSWindowStyleMask::Borderless, backing: NSBackingStoreType::Buffered, defer: false]
        };
        let window: Retained<NSWindow> = Retained::into_super(key.clone());
        // SAFETY: we keep our own strong reference.
        unsafe { window.setReleasedWhenClosed(false) };
        let view = host.ns_view();
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        window.setContentView(Some(&view));
        host.render_now();
        TestWindow { window, key, host: host.clone(), tracking: RefCell::new(None) }
    }

    pub fn window(&self) -> &NSWindow {
        &self.window
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Test-only key state: `isKeyWindow` answers `key` and the window posts
    /// `NSWindowDidBecomeKey`/`DidResignKey` like AppKit would — the app is never activated and
    /// no other app loses focus.
    pub fn set_key_for_test(&self, key: bool) {
        self.key.ivars().set(key);
        // SAFETY: AppKit notification names.
        let name = unsafe { if key { objc2_app_kit::NSWindowDidBecomeKeyNotification } else { objc2_app_kit::NSWindowDidResignKeyNotification } };
        unsafe { NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(&self.window)) };
    }

    /// Delivers one synthesized mouse event of `kind` at `p` (host view coordinates, origin
    /// top-left): left down/dragged/up and mouse moved only. Right clicks are refused, and so is
    /// any event whose hit view is not an ember-ui host view (an `NSPopUpButton`/menu control):
    /// those would start a real, system-wide menu-tracking session that grabs the keyboard.
    pub fn mouse(&self, kind: NSEventType, p: Point) {
        assert!(
            matches!(kind, NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged | NSEventType::LeftMouseUp | NSEventType::MouseMoved),
            "TestWindow delivers left-button and move events only ({kind:?} could open a context menu)"
        );
        let view = self.host.ns_view();
        let loc = view.convertPoint_toView(NSPoint::new(p.x, p.y), None);
        let time = NSProcessInfo::processInfo().systemUptime();
        let pressure = if kind == NSEventType::LeftMouseDown || kind == NSEventType::LeftMouseDragged { 1.0 } else { 0.0 };
        let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            loc,
            NSEventModifierFlags::empty(),
            time,
            self.window.windowNumber(),
            None,
            0,
            1,
            pressure,
        )
        .expect("NSEvent mouseEventWithType");
        let hit = || -> Option<Retained<NSView>> {
            let content = self.window.contentView()?;
            let sup = unsafe { content.superview() };
            let local = sup.as_ref().map(|s| s.convertPoint_fromView(loc, None)).unwrap_or(loc);
            let v = content.hitTest(local)?;
            let class = v.class().name().to_string_lossy().into_owned();
            assert!(class == "EmberUIHostView", "TestWindow refuses to click a native control ({class}): it could open a real menu");
            Some(v)
        };
        match kind {
            NSEventType::LeftMouseDown => {
                let target = hit();
                *self.tracking.borrow_mut() = target.clone();
                if let Some(t) = target {
                    t.mouseDown(&e);
                }
            }
            NSEventType::LeftMouseDragged => {
                let target = self.tracking.borrow().clone();
                if let Some(t) = target {
                    t.mouseDragged(&e);
                }
            }
            NSEventType::LeftMouseUp => {
                let target = self.tracking.borrow_mut().take();
                if let Some(t) = target {
                    t.mouseUp(&e);
                }
            }
            _ => {
                if let Some(t) = hit() {
                    t.mouseMoved(&e);
                }
            }
        }
    }

    /// Left click (mouse down + up) at `p` (host view coordinates).
    pub fn click(&self, p: Point) {
        self.mouse(NSEventType::LeftMouseDown, p);
        self.mouse(NSEventType::LeftMouseUp, p);
    }

    /// Clicks the centre of the first `Text` showing exactly `text`; `false` when there is none.
    pub fn click_text(&self, text: &str) -> bool {
        match self.host.frame_of_text(text) {
            Some(r) => {
                self.click(Point::new(r.mid_x(), r.mid_y()));
                true
            }
            None => false,
        }
    }

    /// Runs the main run loop for `seconds` (coalesced renders, timers, after-render callbacks).
    pub fn pump(&self, seconds: f64) {
        pump(seconds);
    }

    /// A live resize: `viewWillStartLiveResize`, then one `setFrame:display:` per size (the
    /// host lays out synchronously; `each` runs after every step), then `viewDidEndLiveResize`.
    pub fn live_resize(&self, sizes: impl IntoIterator<Item = Size>, mut each: impl FnMut(Size)) {
        let view = self.host.ns_view();
        // SAFETY: plain NSView notifications without arguments.
        let _: () = unsafe { msg_send![&*view, viewWillStartLiveResize] };
        for size in sizes {
            let origin = self.window.frame().origin;
            self.window.setFrame_display(NSRect::new(origin, NSSize::new(size.width, size.height)), true);
            each(size);
        }
        let _: () = unsafe { msg_send![&*view, viewDidEndLiveResize] };
    }
}

/// Identity of one reconciler-mounted layer ([`Host::layer_identities`]): pointers of the node's
/// container layer, content layer and `.mask` root, comparable across renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerIdentity {
    /// 0 for the window content, the scroll view's node key for a scroll document.
    pub surface: u64,
    pub key: u64,
    pub plane: u32,
    pub layer: usize,
    pub content: Option<usize>,
    pub mask: Option<usize>,
}

/// Every layer under `view`'s layer — sublayers (planes, natives, scroll documents) and masks.
pub fn layer_tree(view: &NSView) -> Vec<Retained<CALayer>> {
    fn walk(l: &CALayer, out: &mut Vec<Retained<CALayer>>) {
        out.push(l.retain());
        if let Some(m) = l.mask() {
            walk(&m, out);
        }
        // SAFETY: plain getter.
        if let Some(subs) = unsafe { l.sublayers() } {
            for s in subs.iter() {
                walk(&s, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(l) = view.layer() {
        walk(&l, &mut out);
    }
    out
}

/// Runs the display pass (`displayIfNeeded`) of every layer under `view` outside ember-ui's
/// transactions, as the window's commit does: content redrawn there (text after a resize) must
/// not pick up implicit actions either.
pub fn display_layers(view: &NSView) {
    for l in layer_tree(view) {
        l.displayIfNeeded();
    }
}

/// Layers under `view` with attached animations, as `Class[keys] bounds` descriptions. Skipped:
/// animations repeating forever (explicit `repeat_forever` animations, spinners — not caused by
/// an update) and AppKit's scroller layers (overlay scrollers fade themselves in and out).
pub fn animated_layers(view: &NSView) -> Vec<String> {
    layer_tree(view)
        .iter()
        .filter_map(|l| {
            if let Some(d) = l.delegate() {
                // SAFETY: a layer delegate is an Objective-C object.
                let d: &AnyObject = unsafe { &*(Retained::as_ptr(&d) as *const AnyObject) };
                if d.class().name().to_string_lossy().contains("Scroller") {
                    return None;
                }
            }
            let keys: Vec<String> = l
                .animationKeys()?
                .iter()
                // SAFETY: plain getter with a key the layer just reported.
                .filter(|k| unsafe { l.animationForKey(k) }.is_some_and(|a| !a.repeatCount().is_infinite() && !a.repeatDuration().is_infinite()))
                .map(|k| k.to_string())
                .collect();
            (!keys.is_empty()).then(|| format!("{}{keys:?} bounds {:?}", l.class().name().to_string_lossy(), l.bounds().size))
        })
        .collect()
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.window.setContentView(None);
        self.window.close();
    }
}

/// Runs the main run loop (default mode) for `seconds`.
pub fn pump(seconds: f64) {
    // SAFETY: the default mode constant is valid for the process lifetime.
    let mode = unsafe { kCFRunLoopDefaultMode };
    CFRunLoop::run_in_mode(mode, seconds, false);
}

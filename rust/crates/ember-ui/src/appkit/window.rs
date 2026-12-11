//! The main window, configured exactly like SwiftUI's `Window("Ember", id: "main")` with
//! `.windowStyle(.hiddenTitleBar)`, `.windowResizability(.contentMinSize)` and AppShell's
//! `WindowConfigurator` (values dumped from a SwiftUI probe on macOS 26, see API.md §7a).

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSAppearanceCustomization, NSAutoresizingMaskOptions, NSUserInterfaceItemIdentification, NSBackingStoreType, NSColor, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask, NSWindowTabbingMode, NSWindowTitleVisibility,
};
use objc2_foundation::{NSNotification, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use super::app::{activate, mtm, ns_appearance, retain_with};
use crate::color::ColorScheme;
use crate::guard::contain;

#[derive(Clone, Debug)]
pub struct WindowConfig {
    pub title: String,
    /// `NSUserInterfaceItemIdentifier` (SwiftUI uses the scene id).
    pub identifier: Option<String>,
    /// Initial content size when no autosaved frame exists.
    pub content_size: NSSize,
    /// Minimum size of the *SwiftUI content* (`.frame(minWidth:minHeight:)`); the window adds
    /// the titlebar safe-area inset on top like `.windowResizability(.contentMinSize)` does.
    pub min_content_size: NSSize,
    pub title_hidden: bool,
    pub titlebar_transparent: bool,
    pub full_size_content: bool,
    /// `NSWindow Frame <name>` in UserDefaults. SwiftUI's `Window(id: "main")` uses `"main"`.
    pub autosave_name: Option<String>,
    pub background: Option<Retained<NSColor>>,
    pub released_when_closed: bool,
}

impl WindowConfig {
    /// Ember's main window: `Window("Ember", id: "main")`, hidden titlebar, full-size content,
    /// min content 920×600, autosave `main`, kept alive on close so menu-bar "Show" can reopen it.
    pub fn main_hidden_titlebar(title: &str, content_size: NSSize, min: NSSize) -> WindowConfig {
        WindowConfig {
            title: title.into(),
            identifier: Some("main".into()),
            content_size,
            min_content_size: min,
            title_hidden: true,
            titlebar_transparent: true,
            full_size_content: true,
            autosave_name: Some("main".into()),
            background: None,
            released_when_closed: false,
        }
    }
}

/// The SwiftUI window style mask: titled | closable | miniaturizable | resizable (+ fullSizeContentView).
pub fn style_mask(full_size_content: bool) -> NSWindowStyleMask {
    let mut m = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    if full_size_content {
        m |= NSWindowStyleMask::FullSizeContentView;
    }
    m
}

type ResizeFn = Rc<dyn Fn(NSSize)>;

pub struct WindowIvars {
    on_close: RefCell<Option<Rc<dyn Fn()>>>,
    on_resize: RefCell<Option<ResizeFn>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIWindowDelegate"]
    #[ivars = WindowIvars]
    struct WindowObserver;

    unsafe impl NSObjectProtocol for WindowObserver {}

    unsafe impl NSWindowDelegate for WindowObserver {
        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _n: &NSNotification) {
            // Clone out: no borrow across the callback (it may re-register or close again).
            let f = self.ivars().on_close.try_borrow().ok().and_then(|f| f.clone());
            if let Some(f) = f {
                contain("WindowObserver.windowWillClose", || f());
            }
        }

        /// Pending `.focused` requests (gated on key in text_field.rs) apply on the next render.
        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, _n: &NSNotification) {
            contain("WindowObserver.windowDidBecomeKey", crate::invalidate);
        }

        #[unsafe(method(windowDidResize:))]
        fn did_resize(&self, n: &NSNotification) {
            contain("WindowObserver.windowDidResize", || {
                let Some(obj) = n.object() else { return };
                let Ok(w) = obj.downcast::<NSWindow>() else { return };
                let size = w.contentLayoutRect().size;
                // Re-entrant during live resize/layout → try_borrow; never held across `f`.
                let f = self.ivars().on_resize.try_borrow().ok().and_then(|f| f.clone());
                if let Some(f) = f {
                    f(size);
                }
            });
        }
    }
);

/// A titled app window hosting one engine content view.
pub struct MainWindow {
    window: Retained<NSWindow>,
    observer: Retained<WindowObserver>,
}

impl MainWindow {
    /// Creates the window (not shown). `content` is the engine host view; it fills the whole
    /// frame (full-size content) and is autoresized.
    pub fn new(cfg: &WindowConfig, content: &NSView) -> MainWindow {
        let mtm = mtm();
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), cfg.content_size);
        // SAFETY: designated initializer with valid arguments.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                style_mask(cfg.full_size_content),
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: we keep our own strong reference; AppKit must not over-release on close.
        unsafe { window.setReleasedWhenClosed(cfg.released_when_closed) };
        window.setTitle(&NSString::from_str(&cfg.title));
        if let Some(id) = &cfg.identifier {
            window.setIdentifier(Some(&NSString::from_str(id)));
        }
        window.setTitleVisibility(if cfg.title_hidden { NSWindowTitleVisibility::Hidden } else { NSWindowTitleVisibility::Visible });
        window.setTitlebarAppearsTransparent(cfg.titlebar_transparent);
        window.setTabbingMode(NSWindowTabbingMode::Disallowed);
        window.setCollectionBehavior(NSWindowCollectionBehavior::Primary | NSWindowCollectionBehavior::FullScreenNone);
        window.setRestorable(true);
        // SwiftUI lists its `Window` scene via its own Window-menu item (see `default_main_menu`).
        window.setExcludedFromWindowsMenu(true);
        if let Some(bg) = &cfg.background {
            window.setBackgroundColor(Some(bg));
        }
        content.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        window.setContentView(Some(content));
        // `.contentMinSize`: SwiftUI's min content + the titlebar safe-area inset (32 pt on
        // macOS 26 → 920×632 for Ember, matching the frames already saved under `main`).
        let inset = titlebar_inset(&window);
        let min = NSSize::new(cfg.min_content_size.width, cfg.min_content_size.height + inset);
        window.setContentMinSize(min);
        window.setContentSize(NSSize::new(cfg.content_size.width.max(min.width), cfg.content_size.height.max(min.height) + inset));
        window.center();
        if let Some(name) = &cfg.autosave_name {
            // Restores `NSWindow Frame <name>` if present, then keeps it updated.
            window.setFrameAutosaveName(&NSString::from_str(name));
        }
        let observer = WindowObserver::alloc(mtm)
            .set_ivars(WindowIvars { on_close: RefCell::new(None), on_resize: RefCell::new(None) });
        // SAFETY: NSObject's designated initializer.
        let observer: Retained<WindowObserver> = unsafe { msg_send![super(observer), init] };
        window.setDelegate(Some(ProtocolObject::from_ref(&*observer)));
        static KEY: u8 = 0;
        retain_with(&window, &KEY, &observer);
        MainWindow { window, observer }
    }

    /// Menu-bar "Show"/"Start": `openWindow(id: "main")` + `NSApp.activate(ignoringOtherApps:)`.
    /// The window survives the red-X close, so reopening is `makeKeyAndOrderFront`.
    pub fn show(&self, activate_app: bool) {
        self.window.makeKeyAndOrderFront(None);
        if activate_app {
            activate();
        }
    }

    /// Shows the window behind all others without activating (tests, background launch).
    pub fn order_back(&self) {
        self.window.orderBack(None);
    }

    pub fn order_out(&self) {
        self.window.orderOut(None);
    }

    /// `performClose`-free close (no button flash); fires `on_close`.
    pub fn close(&self) {
        self.window.close();
    }

    pub fn is_visible(&self) -> bool {
        self.window.isVisible()
    }

    pub fn on_close(&self, f: impl Fn() + 'static) {
        *self.observer.ivars().on_close.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with the new content size after every live resize step.
    pub fn on_resize(&self, f: impl Fn(NSSize) + 'static) {
        *self.observer.ivars().on_resize.borrow_mut() = Some(Rc::new(f));
    }

    /// `.preferredColorScheme` for this window (`None` = follow the app / system).
    pub fn set_appearance(&self, scheme: Option<ColorScheme>) {
        self.window.setAppearance(ns_appearance(scheme).as_deref());
    }

    pub fn content_size(&self) -> NSSize {
        self.window.contentLayoutRect().size
    }

    /// Titlebar safe-area inset at the top of the full-size content view.
    pub fn titlebar_inset(&self) -> f64 {
        titlebar_inset(&self.window)
    }

    pub fn ns_window(&self) -> &NSWindow {
        &self.window
    }
}

fn titlebar_inset(w: &NSWindow) -> f64 {
    let frame_h = w.contentRectForFrameRect(w.frame()).size.height;
    (frame_h - w.contentLayoutRect().size.height).max(0.0)
}

/// UserDefaults key AppKit uses for a frame autosave name.
pub fn autosave_defaults_key(name: &str) -> String {
    format!("NSWindow Frame {name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autosave_key_matches_swiftui() {
        assert_eq!(autosave_defaults_key("main"), "NSWindow Frame main");
    }

    #[test]
    fn style_mask_matches_swiftui_probe() {
        // SwiftUI probe: styleMask.rawValue == 32783.
        assert_eq!(style_mask(true).0, 32783);
        assert_eq!(style_mask(false).0, 15);
    }
}

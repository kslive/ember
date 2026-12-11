//! `EmberApp` (App/Sources/EmberApp.swift): NSApplication + delegate wired to the model
//! lifecycle, the main window (`Window("Ember", id: "main")`), the menu-bar extra, the default
//! main menu and the LIVE overlay controller. Dev-flavor test hooks live in `dev.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ember_app::lifecycle::{self, AppContext};
use ember_app::ui::menubar::MenuBar;
use ember_app::ui::overlay::OverlayController;
use ember_app::ui::root::{RootCtx, root_view};
use ember_design::prelude::{EmberColor, EmberFonts};
use ember_ui::appkit::app::{self as nsapp, ActivationPolicy, AppCallbacks, TerminateReply, scheme_of};
use ember_ui::appkit::{MainWindow, WindowConfig};
use ember_ui::prelude::*;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAppearance, NSApplication, NSColor};
use objc2_foundation::NSSize;

/// `NSColor(name: nil, dynamicProvider:)` for an ember-ui dynamic colour (resolved per appearance).
fn dynamic_ns_color(c: Color) -> Retained<NSColor> {
    let (light, dark) = (c.ns(ColorScheme::Light), c.ns(ColorScheme::Dark));
    let provider = block2::RcBlock::new(move |a: std::ptr::NonNull<NSAppearance>| {
        // SAFETY: AppKit passes a valid appearance; both colours live as long as the block.
        let color = match scheme_of(unsafe { a.as_ref() }) {
            ColorScheme::Light => &light,
            ColorScheme::Dark => &dark,
        };
        std::ptr::NonNull::from(&**color)
    });
    // SAFETY: the provider returns a valid (block-owned) NSColor for every appearance.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &provider) }
}

#[cfg(not(feature = "prod"))]
use crate::dev;

/// Default content size of a fresh window: the 920×600 minimum (SwiftUI's ideal = min).
pub const MAIN_CONTENT: (f64, f64) = (920.0, 600.0);

struct App {
    ctx: Rc<AppContext>,
    window: Rc<MainWindow>,
    _root: Host,
    _menu_bar: MenuBar,
    _overlay: OverlayController,
    _autoquit: Option<Timer>,
    /// The app was hidden at launch: the window is ordered in on the first activation.
    launch_pending: Cell<bool>,
}

/// How the main window appears at launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaunchOrder {
    /// `orderFront(nil)`: visible, not key; it becomes key when LaunchServices activates the
    /// app (like a SwiftUI `Window` scene) — the app never makes itself key or active.
    Front,
    /// Launched hidden (`open -j`, login item): nothing is ordered until the app is activated.
    Deferred,
}

fn launch_order(app_hidden: bool) -> LaunchOrder {
    if app_hidden { LaunchOrder::Deferred } else { LaunchOrder::Front }
}

/// Orders the main window in without making it key (launch / deferred launch).
fn order_in_main_window(a: &App) {
    a.launch_pending.set(false);
    a.window.ns_window().orderFront(None);
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn app() -> Option<Rc<App>> {
    APP.with(|a| a.borrow().clone())
}

/// Lifecycle step log (dev `EMBER_AUTOQUIT_AFTER` runs only).
fn trace(_step: &str) {
    #[cfg(not(feature = "prod"))]
    dev::trace(_step);
}

/// `openWindow(id: "main")` + `NSApp.activate(ignoringOtherApps: true)`.
fn activate_app() {
    if let Some(a) = app() {
        // Dev test-hook runs (QA, benches) never steal focus or appear: no activation, no show.
        #[cfg(not(feature = "prod"))]
        if crate::qa::intercept_activate() {
            return;
        }
        a.window.show(true);
    }
}

pub fn run() -> ! {
    let mtm = MainThreadMarker::new().expect("main thread");
    // `EmberApp.init`: `EmberFonts.register()` (setenv happens in `lifecycle::launch`).
    let _ = EmberFonts::register();
    #[cfg(not(feature = "prod"))]
    {
        dev::require_test_home();
        dev::smoke_if_requested(mtm);
    }
    #[cfg(not(feature = "prod"))]
    let ctx = Rc::new(dev::launch(mtm));
    #[cfg(feature = "prod")]
    let ctx = Rc::new(lifecycle::launch(mtm));
    trace("launch: state objects created");
    let callbacks = AppCallbacks {
        should_terminate: Some(Box::new(|| match app() {
            Some(a) => {
                let reply = a.ctx.should_terminate(|ok| {
                    trace("applicationShouldTerminate: quit drain finished, replying");
                    nsapp::reply_to_terminate(ok)
                });
                match reply {
                    lifecycle::TerminateReply::Now => {
                        trace("applicationShouldTerminate: terminateNow");
                        TerminateReply::Now
                    }
                    lifecycle::TerminateReply::Later => {
                        trace("applicationShouldTerminate: terminateLater (draining)");
                        TerminateReply::Later
                    }
                }
            }
            None => TerminateReply::Now,
        })),
        will_terminate: Some(Box::new(|| {
            if let Some(a) = app() {
                trace("applicationWillTerminate: purge recordings + apply pending update");
                a.ctx.will_terminate();
                trace("applicationWillTerminate: done");
            }
        })),
        // Dock click with the window closed reopens the `Window` scene.
        should_handle_reopen: Some(Box::new(|has_visible| {
            if !has_visible && let Some(a) = app() {
                a.launch_pending.set(false);
                a.window.show(false);
            }
            true
        })),
        did_become_active: Some(Box::new(|| {
            if let Some(a) = app() {
                if a.launch_pending.get() {
                    order_in_main_window(&a);
                }
                a.ctx.did_become_active();
            }
        })),
        did_resign_active: None,
    };
    nsapp::run(move || did_finish_launching(ctx), callbacks)
}

fn did_finish_launching(ctx: Rc<AppContext>) {
    // Dev test-hook runs (QA, benches) stay invisible: no Dock icon (Accessory), hidden status item.
    #[cfg(not(feature = "prod"))]
    let invisible = dev::test_hook_active();
    #[cfg(feature = "prod")]
    let invisible = false;
    nsapp::set_activation_policy(if invisible { ActivationPolicy::Accessory } else { ActivationPolicy::Regular });
    // Window ▸ "Ember" = the main window's title (both flavors), reopens it like `openWindow`.
    nsapp::set_main_menu(nsapp::default_main_menu(ember_platform::flavor::identity().app_name, "Ember", activate_app));
    ctx.did_finish_launching();

    let overlay = OverlayController::new(&ctx.model);
    ctx.model.set_overlay(Box::new(overlay.clone()));

    let rc = RootCtx::new(&ctx);
    let window_cell: Rc<RefCell<Option<Rc<MainWindow>>>> = Rc::new(RefCell::new(None));
    let applied: Rc<Cell<Option<Option<ColorScheme>>>> = Rc::new(Cell::new(None));
    let root = {
        let (rc, window_cell, applied) = (rc.clone(), window_cell.clone(), applied.clone());
        Host::new(move || {
            // `.preferredColorScheme(theme.theme.colorScheme)` on the window.
            let scheme = rc.preferred_color_scheme();
            if applied.get() != Some(scheme)
                && let Some(w) = &*window_cell.borrow()
            {
                w.set_appearance(scheme);
                applied.set(Some(scheme));
            }
            root_view(&rc)
        })
    };
    let mut cfg = WindowConfig::main_hidden_titlebar(
        "Ember",
        NSSize::new(MAIN_CONTENT.0, MAIN_CONTENT.1),
        NSSize::new(MAIN_CONTENT.0, MAIN_CONTENT.1),
    );
    // The window itself paints `EmberColor.bg`, so a live-resize gap never shows AppKit's
    // lighter default window background.
    cfg.background = Some(dynamic_ns_color(EmberColor::BG));
    // Test-hook runs must not move the user's saved window frame: `NSWindow Frame main` lives in
    // the standard defaults domain, which a temp home does not redirect.
    #[cfg(not(feature = "prod"))]
    if dev::test_hook_active() {
        cfg.autosave_name = None;
    }
    let window = Rc::new(MainWindow::new(&cfg, &root.ns_view()));
    let scheme = rc.preferred_color_scheme();
    window.set_appearance(scheme);
    applied.set(Some(scheme));
    *window_cell.borrow_mut() = Some(window.clone());
    root.render_now();

    let menu_bar = MenuBar::new(&ctx, Rc::new(activate_app));
    if invisible {
        // Its menu is still built and driven programmatically (`menu:status/…`). Removed, not
        // `isVisible = false`: that persists `NSStatusItem VisibleCC Item-0 = 0` into the shared
        // `com.kslff.ember.rs` domain (cfprefsd ignores the temp home) and hides the user's icon.
        menu_bar.status_item().remove_from_menu_bar();
    }
    #[cfg(not(feature = "prod"))]
    let autoquit = dev::autoquit_after().map(|secs| {
        Timer::once(secs, || {
            trace("autoquit: NSApp.terminate(nil)");
            nsapp::terminate();
        })
    });
    #[cfg(feature = "prod")]
    let autoquit = None;
    APP.with(|a| {
        *a.borrow_mut() = Some(Rc::new(App {
            ctx,
            window: window.clone(),
            _root: root,
            _menu_bar: menu_bar,
            _overlay: overlay,
            _autoquit: autoquit,
            launch_pending: Cell::new(false),
        }))
    });
    // The scene's window appears at launch without being made key; activation (and with it the
    // key window) is LaunchServices' business — `open -g` keeps the app in the background.
    if let Some(a) = app() {
        #[cfg(not(feature = "prod"))]
        let launch_hidden = NSApplication::sharedApplication(mtm()).isHidden() || dev::test_hook_active();
        #[cfg(feature = "prod")]
        let launch_hidden = NSApplication::sharedApplication(mtm()).isHidden();
        match launch_order(launch_hidden) {
            LaunchOrder::Front => order_in_main_window(&a),
            LaunchOrder::Deferred => a.launch_pending.set(true),
        }
    }
    trace("applicationDidFinishLaunching: main window, menu bar, overlay ready");
    #[cfg(not(feature = "prod"))]
    if let Some(a) = app() {
        dev::start_actions(dev::Targets {
            ctx: a.ctx.clone(),
            window: a.window.clone(),
            host: a._root.clone(),
            overlay: a._overlay.clone(),
            status_menu: Box::new(|| app().map(|a| a._menu_bar.status_item().rebuild_now())),
        });
    }
}

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_never_orders_a_hidden_app() {
        assert_eq!(launch_order(false), LaunchOrder::Front);
        assert_eq!(launch_order(true), LaunchOrder::Deferred);
    }
}

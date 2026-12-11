//! `EmberApp` (App/Sources/EmberApp.swift): NSApplication + delegate wired to the model
//! lifecycle, the main window (`Window("Ember", id: "main")`), the menu-bar extra, the default
//! main menu and the LIVE overlay controller. Dev-flavor test hooks live in `dev.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ember_app::lifecycle::{self, AppContext};
use ember_app::ui::menubar::MenuBar;
use ember_app::ui::overlay::OverlayController;
use ember_app::ui::root::{RootCtx, root_view};
use ember_design::prelude::EmberFonts;
use ember_ui::appkit::app::{self as nsapp, ActivationPolicy, AppCallbacks, TerminateReply};
use ember_ui::appkit::{MainWindow, WindowConfig};
use ember_ui::prelude::*;
use objc2::MainThreadMarker;
use objc2_foundation::NSSize;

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
        a.window.show(true);
    }
}

pub fn run() -> ! {
    let mtm = MainThreadMarker::new().expect("main thread");
    // `EmberApp.init`: `EmberFonts.register()` (setenv happens in `lifecycle::launch`).
    let _ = EmberFonts::register();
    #[cfg(not(feature = "prod"))]
    dev::smoke_if_requested(mtm);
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
                a.window.show(false);
            }
            true
        })),
        did_become_active: Some(Box::new(|| {
            if let Some(a) = app() {
                a.ctx.did_become_active();
            }
        })),
        did_resign_active: None,
    };
    nsapp::run(move || did_finish_launching(ctx), callbacks)
}

fn did_finish_launching(ctx: Rc<AppContext>) {
    nsapp::set_activation_policy(ActivationPolicy::Regular);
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
    let cfg = WindowConfig::main_hidden_titlebar(
        "Ember",
        NSSize::new(MAIN_CONTENT.0, MAIN_CONTENT.1),
        NSSize::new(MAIN_CONTENT.0, MAIN_CONTENT.1),
    );
    let window = Rc::new(MainWindow::new(&cfg, &root.ns_view()));
    let scheme = rc.preferred_color_scheme();
    window.set_appearance(scheme);
    applied.set(Some(scheme));
    *window_cell.borrow_mut() = Some(window.clone());
    root.render_now();

    let menu_bar = MenuBar::new(&ctx, Rc::new(activate_app));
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
        }))
    });
    // The scene's window appears at launch; activation is LaunchServices' business (`open -g`
    // keeps the app in the background), the app never activates itself here.
    window.show(false);
    trace("applicationDidFinishLaunching: main window, menu bar, overlay ready");
}

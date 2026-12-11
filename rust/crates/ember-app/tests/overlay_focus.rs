//! LIVE overlay never steals focus (LiveOverlay.swift: borderless non-activating panel). In-process,
//! nothing on screen: activation policy `Prohibited`, the overlay panel parked far off screen
//! (no pin, so it is never clamped back), a never-ordered "main window" stand-in. Across show →
//! expand → collapse → hide the app must stay inactive and no window may become key or main; the
//! panel must not be hideable (`canHide = NO`), otherwise ordering it in while the app is hidden
//! (Cmd-H, auto-started call in the background) makes AppKit unhide — and activate — the app.

use std::rc::Rc;

use ember_app::ui::overlay::{OverlayUi, fixtures, live_context_overlay_view};
use ember_design::prelude::EmberFonts;
use ember_ui::appkit::OverlayPanel;
use ember_ui::prelude::*;
use ember_ui::testing::{TestWindow, pump};
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSPoint, NSSize};

fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let _ = EmberFonts::register();
    // The main window stand-in (also sets the `Prohibited` activation policy).
    let main_host = Host::new(|| Text::new("main").into_view());
    let main = TestWindow::new(&main_host, Size::new(400.0, 300.0));
    let app = NSApplication::sharedApplication(mtm);

    let ui = OverlayUi::new();
    let (_, _, feed) = fixtures::states().into_iter().find(|(n, _, _)| *n == "active").expect("active fixture");
    let host = {
        let ui = ui.clone();
        Host::new(move || live_context_overlay_view(&ui, feed.clone(), Rc::new(|| {})))
    };
    let panel = OverlayPanel::new(&host.ns_view());
    panel.set_pin(None);
    panel.set_frame_origin(NSPoint::new(-20000.0, -20000.0));
    {
        let p = panel.ns_panel().retain();
        host.on_ideal_size(move |s, _| {
            let f = p.frame();
            p.setFrame_display(objc2_foundation::NSRect::new(f.origin, NSSize::new(s.width, s.height)), true);
        });
    }

    assert!(!panel.ns_panel().canHide(), "overlay panel must not hide with the app (canHide = NO)");
    println!("test panel_cannot_hide ... ok");
    let mut passed = 1;
    let mut check = |step: &str| {
        assert!(!app.isActive(), "{step}: the app became active");
        assert!(app.keyWindow().is_none(), "{step}: a window became key");
        assert!(app.mainWindow().is_none(), "{step}: a window became main");
        assert!(!panel.ns_panel().isKeyWindow() && !panel.ns_panel().isMainWindow(), "{step}: overlay panel key/main");
        assert!(!main.window().isKeyWindow(), "{step}: main window became key");
        println!("test {step} ... ok");
        passed += 1;
    };

    panel.fade_in();
    pump(0.4);
    assert!(panel.is_visible(), "overlay shown");
    check("show");

    with_animation(Animation::spring(0.34, 0.82), || ui.collapsed.set(false));
    pump(0.6);
    check("expand");

    with_animation(Animation::ease_in(0.16), || ui.collapsed.set(true));
    pump(0.4);
    check("collapse");

    panel.fade_out(|| {});
    pump(0.4);
    assert!(!panel.is_visible(), "overlay hidden");
    check("hide");

    println!("\ntest result: ok. {passed} passed; 0 failed");
}

//! QA window parking (`ember_app::qa_park`, behind `offscreen:on|off`): a parked titled window must
//! never reach a display — whatever ordering, frame or alpha change follows — stay click-through,
//! never become key or main, and get its frame, alpha and mouse handling back when unparked.
//! In-process on the main thread; the app is `Accessory` (no Dock icon) and never activated.

use ember_app::qa_park::{self, PARK_ORIGIN};
use ember_ui::testing::pump;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};

fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    // A titled window like the main window, created on a display but never ordered in.
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable;
    // SAFETY: designated initializer with valid arguments.
    let w = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(200.0, 200.0), NSSize::new(920.0, 664.0)),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: the test keeps its own strong reference.
    unsafe { w.setReleasedWhenClosed(false) };
    let home = w.frame();

    qa_park::park(&w).expect("park");
    assert!(qa_park::park(&w).is_err(), "a second park must fail");
    let mut passed = 0;
    let mut check = |step: &str| {
        pump(0.05);
        let f = w.frame();
        assert_eq!((f.origin.x, f.origin.y), (PARK_ORIGIN.x, PARK_ORIGIN.y), "{step}: frame moved to {f:?}");
        assert_eq!(w.alphaValue(), 0.0, "{step}: alpha");
        assert!(w.ignoresMouseEvents(), "{step}: not click-through");
        assert!(!w.isKeyWindow() && !w.isMainWindow(), "{step}: key/main");
        assert!(!app.isActive(), "{step}: the app became active");
        if let Some(ws) = qa_park::ws_window(w.windowNumber()) {
            assert!(!ws.on_a_display(), "{step}: the window server shows it on a display: {ws:?}");
        }
        println!("test {step} ... ok");
        passed += 1;
    };
    check("park");
    w.orderBack(None);
    check("orderBack");
    w.orderFront(None);
    check("orderFront");
    w.orderFrontRegardless();
    check("orderFrontRegardless");
    w.makeKeyAndOrderFront(None);
    check("makeKeyAndOrderFront");
    w.setAlphaValue(1.0);
    check("setAlphaValue(1)");
    w.setIgnoresMouseEvents(false);
    check("setIgnoresMouseEvents(false)");
    w.setFrameOrigin(NSPoint::new(100.0, 100.0));
    check("setFrameOrigin on a display");
    w.setFrame_display(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1000.0, 700.0)), true);
    check("setFrame:display: on a display");
    w.center();
    check("center");

    // The app's last alpha / mouse handling win back; the frame is the pre-park one.
    w.setFrame_display(home, false);
    qa_park::unpark(&w).expect("unpark");
    let f = w.frame();
    assert_eq!((f.origin.x, f.origin.y), (home.origin.x, home.origin.y), "unpark: frame {f:?} != {home:?}");
    assert_eq!(w.alphaValue(), 1.0, "unpark: alpha");
    assert!(!w.ignoresMouseEvents(), "unpark: still click-through");
    assert!(!w.isVisible(), "unpark: still ordered in");
    assert!(qa_park::unpark(&w).is_err(), "a second unpark must fail");
    println!("test unpark ... ok");
    passed += 1;
    w.close();
    println!("\ntest result: ok. {passed} passed; 0 failed");
}

//! Host re-entrancy and panic containment, driven through real AppKit dispatch (`NSWindow
//! sendEvent:` with synthesized `NSEvent`s) in an offscreen, never-shown window. Runs on the main
//! thread (harness = false).
//!
//! Regression for the Settings/Record crash: the reconciler committed its `CATransaction` while
//! the host's reconciler was mutably borrowed; the commit's display-cycle flush updated the cursor,
//! AppKit re-entered the host's `hitTest:`, the borrow panicked and the process aborted.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use block2::RcBlock;
use ember_ui::geometry::Proposal;
use ember_ui::prelude::*;
use ember_ui::guard::contained_panics;
use ember_ui::testing::TestWindow;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CATransaction;

const SIZE: Size = Size { width: 400.0, height: 300.0 };

/// A native view whose `update` — called mid-reconcile once it is in the window, with the host's
/// reconciler borrowed — does what AppKit does from a display-cycle flush: hit-tests the window
/// and commits a transaction whose completion hit-tests again.
struct Probe {
    hits: Rc<Cell<usize>>,
    completion_hits: Rc<Cell<usize>>,
    panic_on_update: Rc<Cell<bool>>,
}

impl NativeSpec for Probe {
    fn kind(&self) -> &'static str {
        "reentrancy-probe"
    }
    fn make(&self, _cx: &NativeCx) -> Retained<NSView> {
        let mtm = MainThreadMarker::new().unwrap();
        NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)))
    }
    fn update(&self, view: &NSView, _cx: &NativeCx) {
        if self.panic_on_update.get() {
            panic!("expected test panic: native update mid-reconcile");
        }
        let Some(content) = view.window().and_then(|w| w.contentView()) else { return };
        // At the probe's centre (the host resolves it through its hit-test snapshot to this native
        // view); `hitTest:` takes the point in the receiver's superview space.
        let f = view.frame();
        let win = content.convertPoint_toView(NSPoint::new(f.origin.x + f.size.width / 2.0, f.origin.y + f.size.height / 2.0), None);
        let local = match unsafe { content.superview() } {
            Some(s) => s.convertPoint_fromView(win, None),
            None => win,
        };
        if content.hitTest(local).is_some() {
            self.hits.set(self.hits.get() + 1);
        }
        let hits = self.completion_hits.clone();
        let c2 = content.clone();
        let done = RcBlock::new(move || {
            if c2.hitTest(local).is_some() {
                hits.set(hits.get() + 1);
            }
        });
        CATransaction::begin();
        // SAFETY: CA copies the block.
        unsafe { CATransaction::setCompletionBlock(Some(&done)) };
        CATransaction::commit();
        CATransaction::flush();
    }
    fn size_that_fits(&self, _p: Proposal, _env: &Env) -> Size {
        Size::new(40.0, 20.0)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Screen {
    Home,
    Settings(u8),
    Recording,
}

struct Rig {
    screen: State<Screen>,
    probe_hits: Rc<Cell<usize>>,
    probe_completion_hits: Rc<Cell<usize>>,
    panic_on_update: Rc<Cell<bool>>,
    panic_in_layout: Rc<Cell<bool>>,
    host: Host,
}

/// Navigation shaped like the app shell: actions animate state changes, render synchronously from
/// inside the click (`render_now`), start timers and remove the clicked button from the tree.
fn rig() -> Rig {
    let screen = State::new(Screen::Home);
    let probe_hits = Rc::new(Cell::new(0));
    let probe_completion_hits = Rc::new(Cell::new(0));
    let panic_on_update = Rc::new(Cell::new(false));
    let panic_in_layout = Rc::new(Cell::new(false));
    let timer: Rc<RefCell<Option<Timer>>> = Rc::new(RefCell::new(None));
    let probe: Rc<dyn NativeSpec> =
        Rc::new(Probe { hits: probe_hits.clone(), completion_hits: probe_completion_hits.clone(), panic_on_update: panic_on_update.clone() });
    let (s, pl) = (screen.clone(), panic_in_layout.clone());
    let host = Host::new(move || {
        if pl.get() {
            panic!("expected test panic: layout");
        }
        let go = |target: Screen, label: &str| {
            let s = s.clone();
            Button::new(
                move || {
                    with_animation(Animation::ease_in_out(0.2), || s.set(target));
                    render_now();
                },
                Text::new(label.to_string()),
            )
        };
        let nav = HStack::new(views![go(Screen::Home, "Home"), go(Screen::Settings(0), "Settings")]);
        let body: View = match s.get() {
            Screen::Home => {
                let (s2, t2) = (s.clone(), timer.clone());
                VStack::new(views![
                    Text::new("Home screen"),
                    Button::new(
                        move || {
                            s2.set(Screen::Recording);
                            render_now();
                            let s3 = s2.clone();
                            *t2.borrow_mut() = Some(Timer::once(0.05, move || s3.update(|_| {})));
                        },
                        Text::new("Record"),
                    ),
                ])
                .into_view()
            }
            Screen::Settings(tab) => {
                let tabs: Vec<View> = (0..5u8)
                    .map(|i| {
                        let s = s.clone();
                        Button::new(move || with_animation(Animation::spring(0.35, 0.85), || s.set(Screen::Settings(i))), Text::new(format!("Tab {i}")))
                    })
                    .collect();
                VStack::new(views![Text::new(format!("Settings tab {tab}")), HStack::new(tabs)]).into_view()
            }
            Screen::Recording => {
                let s2 = s.clone();
                VStack::new(views![Text::new("Recording screen"), Button::new(move || s2.set(Screen::Home), Text::new("Stop"))]).into_view()
            }
        };
        VStack::new(views![nav, body, NativeView::new(probe.clone())])
            .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
    });
    Rig { screen, probe_hits, probe_completion_hits, panic_on_update, panic_in_layout, host }
}

fn settle(w: &TestWindow) {
    w.pump(0.1);
    render_now();
}

fn shows(w: &TestWindow, text: &str) -> bool {
    w.host().frame_of_text(text).is_some()
}

/// AppKit hit-tests the host while it reconciles and a transaction commits mid-render.
fn hit_test_during_reconcile() {
    let panics = contained_panics();
    let r = rig();
    let w = TestWindow::new(&r.host, SIZE);
    let view = r.host.ns_view();
    view.updateTrackingAreas();
    assert!(!view.trackingAreas().is_empty(), "host view installs its tracking area");
    r.screen.set(Screen::Settings(0));
    settle(&w);
    assert!(r.probe_hits.get() > 0, "the probe hit-tested the host mid-reconcile");
    w.pump(0.1);
    assert!(r.probe_completion_hits.get() > 0, "a transaction completion hit-tested the host");
    assert_eq!(contained_panics(), panics, "no entry point panicked");
}

/// Settings nav, every tab, back Home, Record, Stop — real mouse down/up events.
fn click_through() {
    let panics = contained_panics();
    let r = rig();
    let w = TestWindow::new(&r.host, SIZE);
    settle(&w);
    assert!(shows(&w, "Home screen"));
    assert!(w.click_text("Settings"));
    settle(&w);
    assert_eq!(r.screen.get(), Screen::Settings(0));
    assert!(shows(&w, "Settings tab 0"));
    for i in 0..5u8 {
        assert!(w.click_text(&format!("Tab {i}")), "tab {i} visible");
        settle(&w);
        assert!(shows(&w, &format!("Settings tab {i}")), "tab {i} shown");
    }
    assert!(w.click_text("Home"));
    settle(&w);
    assert!(shows(&w, "Home screen"));
    assert!(w.click_text("Record"));
    settle(&w);
    assert_eq!(r.screen.get(), Screen::Recording);
    assert!(shows(&w, "Recording screen"));
    w.pump(0.1); // the timer started from the click fires
    assert!(w.click_text("Stop"));
    settle(&w);
    assert!(shows(&w, "Home screen"));
    assert_eq!(contained_panics(), panics, "no entry point panicked");
}

/// A panicking native update, layout or button action is logged and contained; hosts keep
/// rendering and dispatching.
fn panics_are_contained() {
    let panics = contained_panics();
    let r = rig();
    let w = TestWindow::new(&r.host, SIZE);
    settle(&w);
    eprintln!("(three expected test panics follow)");
    // Native update panics mid-reconcile (transaction open, reconciler borrowed).
    r.panic_on_update.set(true);
    r.screen.set(Screen::Settings(1));
    settle(&w);
    r.panic_on_update.set(false);
    // Layout panics inside a flush.
    r.panic_in_layout.set(true);
    invalidate();
    settle(&w);
    r.panic_in_layout.set(false);
    // An action panics inside mouseUp.
    let boom = Host::new(|| {
        Button::new(|| panic!("expected test panic: button action"), Text::new("Boom"))
    });
    let w2 = TestWindow::new(&boom, SIZE);
    assert!(w2.click_text("Boom"));
    settle(&w2);
    assert!(w.click_text("Settings"));
    settle(&w);
    assert!(shows(&w, "Settings tab 0"), "host renders after contained panics");
    assert!(w.click_text("Home"));
    settle(&w);
    assert!(shows(&w, "Home screen"));
    assert!(contained_panics() >= panics + 3, "the three panics were contained");
}

fn main() {
    let cases: [(&str, fn()); 3] =
        [("hit_test_during_reconcile", hit_test_during_reconcile), ("click_through", click_through), ("panics_are_contained", panics_are_contained)];
    let filter: Option<String> = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let mut ran = 0;
    for (name, case) in cases {
        if filter.as_deref().is_some_and(|f| !name.contains(f)) {
            continue;
        }
        print!("test {name} ... ");
        case();
        println!("ok");
        ran += 1;
    }
    println!("\ntest result: ok. {ran} passed");
}

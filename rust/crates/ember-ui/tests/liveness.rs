//! Render liveness: every state change — from a timer, a GCD main-queue hop off a background
//! thread, a mouse action, a Core Animation commit handler — reaches the host's tree and its
//! committed layers within one run-loop turn, for hundreds of iterations; new content (dialogs,
//! scroll content) takes clicks right after it appears; non-animated updates and window resizes
//! add no implicit layer animations. Offscreen, never-shown window; main thread (harness = false).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use ember_ui::guard::contained_panics;
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;
use objc2::Message;
use objc2_app_kit::NSView;
use objc2_core_foundation::{kCFRunLoopDefaultMode, CFRunLoop};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};

const SIZE: Size = Size { width: 420.0, height: 320.0 };

thread_local! {
    /// The value cell, reachable from `Send` closures that hop back to the main queue.
    static VALUE: RefCell<Option<State<u64>>> = const { RefCell::new(None) };
}

/// Runs the main run loop until `cond` or `timeout` (one turn = the first source handled).
fn turn_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        // SAFETY: valid mode constant.
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.005, true);
    }
}

struct Live {
    value: State<u64>,
    /// Equalizer level: the bars animate (`.animation(linear 0.12, eq)`) only when it changes.
    eq: State<u64>,
    dialog: State<bool>,
    toggled: State<bool>,
    actions: Rc<Cell<u64>>,
    host: Host,
}

/// A text showing the value, equalizer-like bars animated per level, a button bumping the value,
/// a dialog overlay shown by a click and closed by its buttons, and a toggle inside a scroll view.
fn live() -> Live {
    let value = State::new(0u64);
    let eq = State::new(0u64);
    let dialog = State::new(false);
    let toggled = State::new(false);
    let actions = Rc::new(Cell::new(0));
    VALUE.with(|v| *v.borrow_mut() = Some(value.clone()));
    let (v, e, d, tg, a) = (value.clone(), eq.clone(), dialog.clone(), toggled.clone(), actions.clone());
    let host = Host::new(move || {
        let n = v.get();
        let level = e.get();
        let bars: Vec<View> = (0..6u64)
            .map(|i| Rectangle::new().fill(Color::WHITE).frame(FrameSpec::fixed(4.0, 4.0 + ((level + i) % 7) as f64 * 3.0)))
            .collect();
        let (v2, d2) = (v.clone(), d.clone());
        let main = VStack::new(views![
            Text::new(format!("value {n}")),
            HStack::new(bars).spacing(2.0).animation(Animation::linear(0.12), level),
            Button::new(move || v2.set(v2.get() + 1), Text::new("Bump")),
            Button::new(move || d2.set(true), Text::new("Delete…")),
            ScrollView::vertical(VStack::new(views![
                Text::new(if tg.get() { "toggle on" } else { "toggle off" }),
                {
                    let tg2 = tg.clone();
                    Button::new(move || tg2.set(!tg2.get()), Text::new("Toggle"))
                },
            ]))
            .frame(FrameSpec::fixed(200.0, 80.0)),
        ])
        .spacing(6.0);
        let overlay: View = if d.get() {
            let (c1, c2, a1, a2) = (d.clone(), d.clone(), a.clone(), a.clone());
            VStack::new(views![
                Text::new("Delete meeting?"),
                HStack::new(views![
                    Button::new(move || { a1.set(a1.get() + 1); c1.set(false) }, Text::new("Cancel")),
                    Button::new(move || { a2.set(a2.get() + 1); c2.set(false) }, Text::new("Delete")),
                ]),
            ])
            .padding(20.0)
            .background(Color::BLACK)
            .transition(Transition::opacity().combined(Transition::scale(0.97)))
        } else {
            EmptyView::new()
        };
        ZStack::new(views![main, overlay]).frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
    });
    Live { value, eq, dialog, toggled, actions, host }
}

fn shows(h: &Host, text: &str) -> bool {
    h.frame_of_text(text).is_some()
}

/// Every layer under the host view (planes and natives' layers).
fn layers(view: &NSView, out: &mut Vec<objc2::rc::Retained<CALayer>>) {
    fn walk(l: &CALayer, out: &mut Vec<objc2::rc::Retained<CALayer>>) {
        out.push(l.retain());
        if let Some(subs) = unsafe { l.sublayers() } {
            for s in subs.iter() {
                walk(&s, out);
            }
        }
    }
    if let Some(l) = view.layer() {
        walk(&l, out);
    }
    for v in view.subviews().iter() {
        layers(&v, out);
    }
}

fn animated_layers(h: &Host) -> usize {
    let mut all = Vec::new();
    layers(&h.ns_view(), &mut all);
    let animated: Vec<String> = all
        .iter()
        .filter_map(|l| {
            let keys = l.animationKeys().filter(|k| !k.is_empty())?;
            Some(format!("{}{:?} bounds {:?}", l.class().name().to_string_lossy(), keys.iter().map(|s| s.to_string()).collect::<Vec<_>>(), l.bounds().size))
        })
        .collect();
    if !animated.is_empty() && std::env::var_os("LIVENESS_DEBUG").is_some() {
        eprintln!("animated: {animated:?}");
    }
    animated.len()
}

fn expect_value(l: &Live, n: u64, how: &str) {
    assert!(
        turn_until(Duration::from_millis(250), || shows(&l.host, &format!("value {n}"))),
        "{how}: value {n} never rendered (state {})",
        l.value.get()
    );
}

const N: u64 = 200;

fn set_from_timer() {
    let l = live();
    let _w = TestWindow::new(&l.host, SIZE);
    for i in 1..=N {
        let v = l.value.clone();
        let _t = Timer::once(0.0, move || v.set(i));
        expect_value(&l, i, "Timer");
    }
}

fn set_from_background_thread() {
    let l = live();
    let _w = TestWindow::new(&l.host, SIZE);
    for i in 1..=N {
        std::thread::spawn(move || {
            DispatchQueue::main().exec_async(move || VALUE.with(|v| v.borrow().as_ref().unwrap().set(i)));
        });
        expect_value(&l, i, "run_on_main");
    }
}

fn set_from_mouse_action() {
    let l = live();
    let w = TestWindow::new(&l.host, SIZE);
    w.pump(0.05);
    for i in 1..=N {
        assert!(w.click_text("Bump"), "Bump button present");
        expect_value(&l, i, "mouse action");
    }
}

fn set_from_commit_handler() {
    let l = live();
    let _w = TestWindow::new(&l.host, SIZE);
    for i in 1..=N {
        let v = l.value.clone();
        let done = RcBlock::new(move || v.set(i));
        CATransaction::begin();
        // SAFETY: CA copies the block.
        unsafe { CATransaction::setCompletionBlock(Some(&done)) };
        l.host.ns_view().layer().unwrap().setOpacity(1.0);
        CATransaction::commit();
        expect_value(&l, i, "CA commit handler");
    }
}

fn repeating_timer_and_animated_bars() {
    let l = live();
    let _w = TestWindow::new(&l.host, SIZE);
    let v = l.value.clone();
    let _tick = Timer::repeating(0.2, move || v.set(v.get() + 1));
    let e = l.eq.clone();
    // Equalizer-like animated updates every 0.12 s.
    let _eq = Timer::repeating(0.12, move || with_animation(Animation::linear(0.12), || e.set(e.get() + 1)));
    let start = Instant::now();
    let mut stale_turns = 0;
    while start.elapsed() < Duration::from_secs(10) {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.25, false);
        if !shows(&l.host, &format!("value {}", l.value.get())) {
            stale_turns += 1;
        }
    }
    assert!(l.value.get() >= 45, "the 0.2 s timer kept firing ({})", l.value.get());
    assert!(stale_turns <= 1, "rendered text lagged the state in {stale_turns} samples");
}

/// A dialog shown by a state change takes clicks after one turn; so does content inside a scroll
/// view after it re-renders.
fn new_content_takes_clicks() {
    let l = live();
    let w = TestWindow::new(&l.host, SIZE);
    w.pump(0.05);
    for round in 0..20 {
        assert!(w.click_text("Delete…"));
        assert!(turn_until(Duration::from_millis(250), || shows(&l.host, "Cancel")), "dialog shown ({round})");
        let before = l.actions.get();
        assert!(w.click_text(if round % 2 == 0 { "Cancel" } else { "Delete" }));
        assert_eq!(l.actions.get(), before + 1, "dialog button fired ({round})");
        assert!(turn_until(Duration::from_millis(250), || !shows(&l.host, "Cancel")), "dialog closed ({round})");
        assert!(!l.dialog.get());
        let on = l.toggled.get();
        assert!(w.click_text("Toggle"), "toggle in scroll content");
        assert_eq!(l.toggled.get(), !on, "toggle fired ({round})");
        let label = if l.toggled.get() { "toggle on" } else { "toggle off" };
        assert!(turn_until(Duration::from_millis(250), || shows(&l.host, label)), "toggle label updated ({round})");
    }
}

/// Non-animated updates and window resizes add no implicit layer animations.
fn no_implicit_animations() {
    let l = live();
    let w = TestWindow::new(&l.host, SIZE);
    w.pump(0.3);
    for i in 1..=20 {
        l.value.set(100 + i);
        expect_value(&l, 100 + i, "plain set");
        // Only the bars' explicit `.animation(linear 0.12, value)` may animate; let it finish.
        assert!(turn_until(Duration::from_millis(400), || animated_layers(&l.host) == 0), "stray animations after update {i}");
    }
    l.dialog.set(true);
    assert!(turn_until(Duration::from_millis(250), || shows(&l.host, "Cancel")));
    w.pump(0.4);
    for i in 0..20 {
        let h = 320.0 + (i % 5) as f64 * 17.0;
        let wd = 420.0 + (i % 3) as f64 * 23.0;
        w.window().setFrame_display(NSRect::new(NSPoint::new(-30000.0, -30000.0), NSSize::new(wd, h)), true);
        assert_eq!(animated_layers(&l.host), 0, "resize step {i} added animations");
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.01, false);
        assert_eq!(animated_layers(&l.host), 0, "re-render after resize step {i} added animations");
    }
}

/// SwiftUI hit-tests a stroked shape on its stroke only: a card border drawn as
/// `.overlay(RoundedRectangle.strokeBorder)` over buttons (Settings cards, dialogs) passes the
/// click to the button underneath; the ring itself still takes taps.
fn stroked_overlay_passes_clicks() {
    let fired = Rc::new(Cell::new(0));
    let ring_taps = Rc::new(Cell::new(0));
    let (f, rt) = (fired.clone(), ring_taps.clone());
    let host = Host::new(move || {
        let f = f.clone();
        let rt = rt.clone();
        VStack::new(views![
            VStack::new(views![Button::new(move || f.set(f.get() + 1), Text::new("Card button").padding(8.0)).button_style(ButtonStyle::Plain)])
                .padding(20.0)
                .overlay(RoundedRectangle::new(14.0).stroke_border(Color::BLACK, 1.0)),
            RoundedRectangle::new(10.0)
                .stroke_border(Color::BLACK, 4.0)
                .frame(FrameSpec::fixed(120.0, 60.0))
                .on_tap(move || rt.set(rt.get() + 1)),
        ])
        .spacing(20.0)
        .into_view()
    });
    let w = TestWindow::new(&host, SIZE);
    w.pump(0.05);
    let b = host.frame_of_text("Card button").expect("button label");
    assert_eq!(host.hit_target_at(Point::new(b.mid_x(), b.mid_y())).as_deref(), Some("button"));
    assert!(w.click_text("Card button"));
    assert_eq!(fired.get(), 1, "click passed through the stroked card border");
    // The ring below the card (card = button + 8 pt label padding + 20 pt padding; spacing 20):
    // its interior is transparent to hits, its 4 pt border takes the tap.
    let button = host.button_frames().pop().expect("card button frame");
    let ring_top = button.max_y() + 20.0 + 20.0;
    let ring_mid_x = button.mid_x();
    w.click(Point::new(ring_mid_x, ring_top + 30.0));
    assert_eq!(ring_taps.get(), 0, "a stroked shape's interior takes no tap");
    w.click(Point::new(ring_mid_x, ring_top + 2.0));
    assert_eq!(ring_taps.get(), 1, "the stroke ring takes the tap");
}

/// A dialog whose `TextField` is `.focused` mounting in a background (non-key) window changes
/// nothing about focus: the app is not activated, the window does not become key, its first
/// responder stays put. Once the window becomes key, the field gets focus (SwiftUI).
fn focus_only_in_key_window() {
    let mtm = objc2::MainThreadMarker::new().unwrap();
    let show = State::new(false);
    let focused = State::new(true);
    let text = State::new(String::new());
    let (s, f, t) = (show.clone(), focused.clone(), text.clone());
    let host = Host::new(move || {
        let field: View = if s.get() { TextField::new("Title", t.binding()).focused(f.binding()).frame(FrameSpec::fixed(200.0, 24.0)) } else { EmptyView::new().into_view() };
        VStack::new(views![Text::new("Dialog host"), field]).into_view()
    });
    let w = TestWindow::new(&host, SIZE);
    w.pump(0.05);
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    let before = w.window().firstResponder().map(|r| objc2::rc::Retained::as_ptr(&r) as usize);
    show.set(true);
    w.pump(0.2);
    assert!(!app.isActive(), "a dialog mount must not activate the app");
    assert!(!w.window().isKeyWindow(), "nor make its window key");
    let after = w.window().firstResponder().map(|r| objc2::rc::Retained::as_ptr(&r) as usize);
    assert_eq!(after, before, "no first-responder change in a background window");
    // The user brings the window forward (test-only key flag + the AppKit notification).
    w.set_key_for_test(true);
    w.pump(0.2);
    let responder = w.window().firstResponder().expect("first responder");
    use objc2::runtime::NSObjectProtocol;
    use objc2::ClassType;
    let is_text = responder.isKindOfClass(objc2_app_kit::NSText::class()) || responder.isKindOfClass(objc2_app_kit::NSTextField::class());
    w.set_key_for_test(false);
    assert!(is_text, "the pending .focused field took focus once the window became key");
    assert!(!app.isActive());
}

/// `ForEach::lazy` in a scrolled `LazyVStack`: only the rows near the visible window are built
/// (content closure calls), re-renders build no more than that, and scrolling builds the rows
/// that come into view.
fn lazy_for_each_builds_visible_rows() {
    let built = Rc::new(RefCell::new(std::collections::HashSet::<usize>::new()));
    let calls = Rc::new(Cell::new(0usize));
    let items: Rc<[usize]> = (0..2000).collect::<Vec<_>>().into();
    let (b, c) = (built.clone(), calls.clone());
    let host = Host::new(move || {
        let (b, c) = (b.clone(), c.clone());
        ScrollView::vertical(
            LazyVStack::new(views![ForEach::lazy(items.clone(), |i: &usize| *i, move |i: &usize| {
                b.borrow_mut().insert(*i);
                c.set(c.get() + 1);
                Text::new(format!("row {i}")).frame(FrameSpec::new().height(20.0))
            })])
            .spacing(0.0),
        )
        .into_view()
    });
    let w = TestWindow::new(&host, SIZE);
    w.pump(0.1);
    let first = built.borrow().len();
    assert!((16..200).contains(&first), "rows near the window are built, not all 2000 ({first})");
    assert!(shows(&host, "row 0") && !shows(&host, "row 1500"));
    calls.set(0);
    invalidate();
    w.pump(0.05);
    assert!(calls.get() <= first, "a re-render builds at most the window's rows ({} > {first})", calls.get());
    // Scroll down 300 rows in 150-pt steps: the rows coming into view are built; the rest of the
    // 2000 never are. (Rows above the window stay measured exactly, so a far jump measures the rows
    // it skips; a step only adds the rows entering the window.)
    let sv = host.ns_view().subviews().iter().find_map(|v| v.downcast::<objc2_app_kit::NSScrollView>().ok()).expect("scroll view");
    let clip = sv.contentView();
    for step in 1..=40 {
        clip.scrollToPoint(NSPoint::new(0.0, step as f64 * 150.0));
        sv.reflectScrolledClipView(&clip);
        w.pump(0.01);
    }
    assert!(turn_until(Duration::from_millis(500), || built.borrow().contains(&310)), "rows scrolled into view are built");
    assert!(shows(&host, "row 310"));
    assert!(built.borrow().len() < 450, "scrolling builds only the rows it passes near ({})", built.borrow().len());
}

fn main() {
    let cases: [(&str, fn()); 10] = [
        ("set_from_timer", set_from_timer),
        ("set_from_background_thread", set_from_background_thread),
        ("set_from_mouse_action", set_from_mouse_action),
        ("set_from_commit_handler", set_from_commit_handler),
        ("repeating_timer_and_animated_bars", repeating_timer_and_animated_bars),
        ("new_content_takes_clicks", new_content_takes_clicks),
        ("no_implicit_animations", no_implicit_animations),
        ("stroked_overlay_passes_clicks", stroked_overlay_passes_clicks),
        ("focus_only_in_key_window", focus_only_in_key_window),
        ("lazy_for_each_builds_visible_rows", lazy_for_each_builds_visible_rows),
    ];
    let filter: Option<String> = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let panics = contained_panics();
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
    assert_eq!(contained_panics(), panics, "no entry point panicked");
    println!("\ntest result: ok. {ran} passed");
}

//! Accessibility bridge vs SwiftUI's NSHostingView rules (ground truth: PORTING_NOTES.md
//! "Accessibility"). Runs on the main thread (`harness = false`): real `Host`s in a borderless window
//! parked off-screen at (-20000, -20000), ordered back, never activated; AX is queried in-process.

use std::cell::Cell;
use std::rc::Rc;

use ember_ui::prelude::*;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};

struct El {
    obj: Retained<AnyObject>,
    role: String,
    label: Option<String>,
    value: Option<String>,
    help: Option<String>,
    enabled: bool,
    frame: NSRect,
}

fn responds(o: &AnyObject, s: Sel) -> bool {
    let o: &NSObject = unsafe { &*(o as *const AnyObject as *const NSObject) };
    o.respondsToSelector(s)
}

fn text(o: &AnyObject, s: Sel) -> Option<String> {
    if !responds(o, s) {
        return None;
    }
    let v: Option<Retained<AnyObject>> = unsafe { msg_send![o, performSelector: s] };
    let v = v?;
    let d: Retained<NSString> = unsafe { msg_send![&*v, description] };
    Some(d.to_string()).filter(|s| !s.is_empty())
}

/// Unignored accessibility descendants, depth-first (what an AX client sees), with their depth.
fn walk(o: &AnyObject, depth: usize, out: &mut Vec<(usize, El)>) {
    if !responds(o, sel!(accessibilityChildren)) {
        return;
    }
    let kids: Option<Retained<NSArray>> = unsafe { msg_send![o, accessibilityChildren] };
    for k in kids.iter().flat_map(|a| a.to_vec()) {
        let is_el: bool = unsafe { msg_send![&*k, isAccessibilityElement] };
        if !is_el {
            walk(&k, depth, out);
            continue;
        }
        let enabled: bool = unsafe { msg_send![&*k, isAccessibilityEnabled] };
        let frame: NSRect = unsafe { msg_send![&*k, accessibilityFrame] };
        let el = El {
            role: text(&k, sel!(accessibilityRole)).unwrap_or_default(),
            label: text(&k, sel!(accessibilityLabel)),
            value: text(&k, sel!(accessibilityValue)),
            help: text(&k, sel!(accessibilityHelp)),
            enabled,
            frame,
            obj: k.clone(),
        };
        out.push((depth, el));
        walk(&k, depth + 1, out);
    }
}

fn summary(els: &[(usize, El)]) -> Vec<String> {
    els.iter()
        .map(|(d, e)| format!("{}{} {}", "  ".repeat(*d), e.role, e.label.clone().or(e.value.clone()).unwrap_or_default()))
        .collect()
}

struct Fixture {
    host: Host,
    win: Retained<NSWindow>,
}

fn host_in_window(mtm: MainThreadMarker, w: f64, h: f64, root: impl Fn() -> View + 'static) -> Fixture {
    let host = Host::new(move || root().frame(FrameSpec::fixed(w, h).alignment(Alignment::TOP_LEADING)));
    host.set_color_scheme(Some(ColorScheme::Dark));
    let rect = NSRect::new(NSPoint::new(-20000.0, -20000.0), NSSize::new(w, h));
    let win = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false) };
    unsafe { win.setReleasedWhenClosed(false) };
    win.setContentView(Some(&host.ns_view()));
    win.orderBack(None);
    host.render_now();
    Fixture { host, win }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.host.close();
        self.win.orderOut(None);
        self.win.close();
    }
}

fn dump(f: &Fixture) -> Vec<(usize, El)> {
    let mut out = Vec::new();
    walk(&f.host.ns_view(), 0, &mut out);
    out
}

fn find<'a>(els: &'a [(usize, El)], role: &str, text: &str) -> &'a El {
    els.iter()
        .map(|(_, e)| e)
        .find(|e| e.role == role && (e.label.as_deref() == Some(text) || e.value.as_deref() == Some(text)))
        .unwrap_or_else(|| panic!("no {role} {text:?} in {:#?}", summary(els)))
}

fn press(e: &El) -> bool {
    unsafe { msg_send![&*e.obj, accessibilityPerformPress] }
}

fn check(name: &str, ok: bool, detail: impl FnOnce() -> String, fails: &mut Vec<String>) {
    if !ok {
        fails.push(format!("{name}: {}", detail()));
    }
}

fn elements_and_actions(mtm: MainThreadMarker, fails: &mut Vec<String>) {
    let count = Rc::new(Cell::new(0));
    let c = count.clone();
    let f = host_in_window(mtm, 400.0, 300.0, move || {
        let c1 = c.clone();
        VStack::new(vec![
            "Title".into_view(),
            HStack::new(vec![
                Button::new(move || c1.set(c1.get() + 1), HStack::new(vec![Image::system("mic.fill").into_view(), "Start".into_view()]).into_view()),
                Button::new(|| {}, Circle::new().fill(Color::hex("#FF0000")).size(10.0, 10.0)).disabled(true),
                Button::new(|| {}, VStack::new(vec!["Two".into_view(), "Lines".into_view()]).into_view()),
            ])
            .into_view(),
            "Hidden".into_view().accessibility_hidden(true),
            "Zero".into_view().opacity(0.0),
            Image::system("xmark").into_view().accessibility_label("Close"),
            "tip".into_view().help("Help!"),
            Rectangle::new().fill(Color::hex("#00FF00")).size(20.0, 20.0),
            Text::verbatim(format!("Count {}", c.get())).into_view(),
        ])
        .alignment(HAlign::Leading)
        .into_view()
    });
    let els = dump(&f);
    let got = summary(&els);
    let want = ["AXStaticText Title", "AXButton Start", "AXButton ", "AXButton Two, Lines", "AXImage Close", "AXStaticText tip", "AXStaticText Count 0"];
    check("sequence", got == want, || format!("got {got:#?}"), fails);
    let title = find(&els, "AXStaticText", "Title");
    let wf = f.win.frame();
    // Top-left element: its screen frame starts at the window's top-left (Cocoa screen coordinates).
    check(
        "frame in screen coordinates",
        (title.frame.origin.x - wf.origin.x).abs() < 0.01 && ((title.frame.origin.y + title.frame.size.height) - (wf.origin.y + wf.size.height)).abs() < 0.01,
        || format!("title {:?} window {:?}", title.frame, wf),
        fails,
    );
    check("help", find(&els, "AXStaticText", "tip").help.as_deref() == Some("Help!"), || "tip has no AXHelp".into(), fails);
    let disabled = els.iter().map(|(_, e)| e).find(|e| e.role == "AXButton" && e.label.is_none()).unwrap();
    check("disabled button", !disabled.enabled && !press(disabled), || "disabled button enabled or pressable".into(), fails);
    let start = find(&els, "AXButton", "Start");
    let title_ptr = Retained::as_ptr(&title.obj);
    check("press runs the action", start.enabled && press(start) && count.get() == 1, || format!("count {}", count.get()), fails);
    f.host.render_now();
    let els2 = dump(&f);
    check("value updates", els2.iter().any(|(_, e)| e.value.as_deref() == Some("Count 1")), || format!("{:#?}", summary(&els2)), fails);
    check(
        "stable identity",
        Retained::as_ptr(&find(&els2, "AXStaticText", "Title").obj) == title_ptr,
        || "Title element was recreated".into(),
        fails,
    );
    // accessibilityHitTest: (screen point) finds the element under it.
    let t = find(&els2, "AXStaticText", "Title");
    let centre = NSPoint::new(t.frame.origin.x + t.frame.size.width / 2.0, t.frame.origin.y + t.frame.size.height / 2.0);
    let hit: Option<Retained<AnyObject>> = unsafe { msg_send![&*f.host.ns_view(), accessibilityHitTest: centre] };
    check("hit test", hit.as_ref().map(Retained::as_ptr) == Some(Retained::as_ptr(&t.obj)), || format!("hit {hit:?}"), fails);
    let tip_selector_ok: bool = unsafe { msg_send![&*find(&els2, "AXStaticText", "tip").obj, isAccessibilitySelectorAllowed: sel!(accessibilityPerformPress)] };
    check("static text has no AXPress", !tip_selector_ok, || "AXPress allowed on text".into(), fails);
}

fn geometric_order(mtm: MainThreadMarker, fails: &mut Vec<String>) {
    // SwiftUI: HStack(alignment: .top) { VStack { L1.padding(.top, 50); L2 }; VStack { R1; R2 } } → R1 R2 L1 L2.
    let f = host_in_window(mtm, 300.0, 200.0, || {
        HStack::new(vec![
            VStack::new(vec!["L1".into_view().padding_edges(Edges::TOP, 50.0), "L2".into_view()]).into_view(),
            VStack::new(vec!["R1".into_view(), "R2".into_view()]).into_view(),
        ])
        .alignment(VAlign::Top)
        .into_view()
    });
    let got = summary(&dump(&f));
    let want = ["AXStaticText R1", "AXStaticText R2", "AXStaticText L1", "AXStaticText L2"];
    check("geometric order", got == want, || format!("got {got:#?}"), fails);
}

fn natives_interleaved(mtm: MainThreadMarker, fails: &mut Vec<String>) {
    let f = host_in_window(mtm, 300.0, 200.0, || {
        VStack::new(vec![
            "Above".into_view(),
            ScrollView::vertical(VStack::new(vec!["In scroll".into_view(), Button::new(|| {}, "Row")]).into_view())
                .into_view()
                .size(200.0, 100.0)
                .accessibility_label("List"),
            "Below".into_view(),
        ])
        .into_view()
    });
    let got = summary(&dump(&f));
    let want = ["AXStaticText Above", "AXScrollArea List", "  AXStaticText In scroll", "  AXButton Row", "AXStaticText Below"];
    check("native scroll view interleaved", got == want, || format!("got {got:#?}"), fails);
}

fn main() {
    let mtm = MainThreadMarker::new().expect("run with harness = false (main thread)");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    register_ember_fonts().expect("fonts");
    let mut fails = Vec::new();
    elements_and_actions(mtm, &mut fails);
    geometric_order(mtm, &mut fails);
    natives_interleaved(mtm, &mut fails);
    if !fails.is_empty() {
        eprintln!("accessibility: {} failure(s)\n{}", fails.len(), fails.join("\n"));
        std::process::exit(1);
    }
    println!("accessibility: all checks passed");
}

//! Reconciler identity and animation hygiene (SwiftUI semantics): a live resize re-lays out the
//! same tree onto the same layers (every container, content and mask layer object kept), adds no
//! animation to any layer — not even when the display pass redraws re-wrapped text — and keeps the
//! plane root layers at the view's bounds; a non-animated `State::set` adds no animation; a
//! `with_animation` change animates only the geometry that changed, without cross-fading text
//! that was merely re-laid out. Offscreen, never-shown window; main thread (harness = false).

use std::collections::HashMap;
use std::rc::Rc;

use ember_ui::guard::contained_panics;
use ember_ui::prelude::*;
use ember_ui::testing::{animated_layers, display_layers, layer_tree, LayerIdentity, TestWindow};
use objc2::MainThreadMarker;
use objc2_app_kit::NSView;
use objc2_core_foundation::CGRect;
use objc2_quartz_core::CATransaction;

const SIZE: Size = Size { width: 900.0, height: 600.0 };

/// A plain AppKit view standing in for a native control (a switch): natives start new layer
/// planes, so the content after them is mirrored.
fn switch() -> View {
    NativeView::new(Rc::new(ClosureNative {
        kind: "test.switch",
        make: Box::new(|_| NSView::new(MainThreadMarker::new().expect("main thread"))),
        update: Box::new(|_, _| {}),
        size: Box::new(|_, _| Size::new(38.0, 22.0)),
    }))
}

/// Sidebar of meeting rows + a settings column of cards (gradient backgrounds, clips, a mask,
/// dashed strokes, wrapping text, natives), both in scroll views.
fn settings_like() -> View {
    let rows: Vec<View> = (0..30)
        .map(|i| {
            HStack::new(views![
                Circle::new().fill(Color::rgb8(200, 80 + i as u8 * 4, 60)).frame(FrameSpec::fixed(8.0, 8.0)),
                Text::new(format!("Meeting {i} — weekly product sync with the whole team")).line_limit(Some(1)),
                Spacer::new(),
                Text::new(format!("10:{i:02}")),
            ])
            .spacing(6.0)
            .padding(6.0)
            .background(RoundedRectangle::new(6.0).fill(Color::white(1.0, 0.06)))
        })
        .collect();
    let sidebar = ScrollView::vertical(VStack::new(rows).alignment(HAlign::Leading).spacing(2.0).padding(8.0)).frame(FrameSpec::new().width(240.0).max_height(f64::INFINITY));
    let cards: Vec<View> = (0..6)
        .map(|i| {
            let gradient = LinearGradient::new(Gradient::colors(vec![Color::rgb8(40, 40, 60), Color::rgb8(30, 30, 40)]), UnitPoint::TOP_LEADING, UnitPoint { x: 1.0, y: 1.0 });
            HStack::new(views![
                VStack::new(views![
                    Text::new(format!("Setting {i}")),
                    Text::new("A long description of what this setting does, wrapping onto several lines when the window gets narrow enough to need it."),
                ])
                .alignment(HAlign::Leading)
                .spacing(4.0),
                Spacer::new(),
                switch(),
            ])
            .padding(12.0)
            .background(RoundedRectangle::new(10.0).fill(gradient))
            .overlay(RoundedRectangle::new(10.0).stroke(Color::white(1.0, 0.2), StrokeStyle::width(1.0).dash(vec![4.0, 2.0])))
            .clip_shape(RoundedRectangle::new(10.0))
        })
        .collect();
    let extras = HStack::new(views![
        Rectangle::new().fill(Color::rgb8(90, 120, 200)).frame(FrameSpec::new().height(24.0).max_width(f64::INFINITY)).mask(Capsule::new().fill(Color::WHITE)),
        Rectangle::new().fill(Color::rgb8(200, 120, 90)).frame(FrameSpec::fixed(40.0, 30.0)).clip_shape(Ellipse::new()),
    ]);
    let mut column = cards;
    column.push(extras.into_view());
    let detail = ScrollView::vertical(VStack::new(column).alignment(HAlign::Leading).spacing(10.0).padding(16.0)).frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY));
    HStack::new(views![sidebar, detail]).spacing(0.0).frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
}

type Ids = HashMap<(u64, u64, u32), LayerIdentity>;

fn identities(h: &Host) -> Ids {
    h.layer_identities().into_iter().map(|i| ((i.surface, i.key, i.plane), i)).collect()
}

/// Plane root layers (and the host view's own layer) cover the view's bounds.
fn assert_roots_track_bounds(view: &NSView, step: &str) {
    let b = view.bounds();
    let layer = view.layer().expect("host view is layer-backed");
    assert_eq!(layer.bounds().size, b.size, "{step}: host layer bounds != view bounds");
    for sub in view.subviews().iter() {
        if sub.class().name().to_string_lossy() != "EmberUIPlaneView" {
            continue;
        }
        let root = sub.layer().expect("plane root layer");
        assert_eq!(sub.frame(), b, "{step}: plane view frame != host bounds");
        assert_eq!(root.frame(), CGRect { origin: b.origin, size: b.size }, "{step}: plane root layer frame != host bounds");
    }
}

fn assert_no_animations(view: &NSView, what: &str) {
    display_layers(view);
    let animated = animated_layers(view);
    assert!(animated.is_empty(), "{what}: animations on {animated:?}");
}

/// Re-laying out the same tree at 30 window sizes keeps every layer and animates nothing.
fn live_resize_keeps_layers() {
    let host = Host::new(settings_like);
    let w = TestWindow::new(&host, SIZE);
    w.pump(0.2);
    let view = host.ns_view();
    assert_no_animations(&view, "first render");
    let before = identities(&host);
    assert!(before.len() > 100, "the scene mounts its layers ({} found)", before.len());
    assert!(before.keys().any(|k| k.0 != 0), "scroll documents are reconciled");
    assert!(before.values().any(|i| i.mask.is_some()), "a `.mask` root is mounted");
    let sizes: Vec<Size> = (1..=30).map(|i| Size::new(900.0 - 12.0 * i as f64, 600.0 - 6.0 * i as f64 + if i % 2 == 0 { 20.0 } else { 0.0 })).collect();
    let mut step = 0;
    w.live_resize(sizes, |size| {
        step += 1;
        let label = format!("resize step {step} to {size:?}");
        assert_eq!(host.root_frame().map(|r| r.size), Some(size), "{label}: laid out synchronously");
        assert_roots_track_bounds(&view, &label);
        assert_no_animations(&view, &label);
        let now = identities(&host);
        let mut lost: Vec<_> = before.keys().filter(|k| !now.contains_key(k)).collect();
        let mut new: Vec<_> = now.keys().filter(|k| !before.contains_key(k)).collect();
        lost.sort();
        new.sort();
        assert!(lost.is_empty() && new.is_empty(), "{label}: mounted set changed (lost {lost:?}, new {new:?})");
        for (k, b) in &before {
            assert_eq!(now[k], *b, "{label}: layer of node {k:?} re-created");
        }
    });
    CATransaction::flush();
    assert_no_animations(&view, "after the live resize");
}

/// A plain `State::set` re-renders without a single animation (geometry, colours, text).
fn plain_set_adds_no_animations() {
    let value = State::new(0u64);
    let v = value.clone();
    let host = Host::new(move || {
        let n = v.get();
        VStack::new(views![
            Text::new(format!("value {n}")),
            RoundedRectangle::new(8.0).fill(if n.is_multiple_of(2) { Color::rgb8(200, 60, 60) } else { Color::rgb8(60, 60, 200) }).frame(FrameSpec::fixed(60.0 + n as f64 * 3.0, 30.0)),
            Text::new("Fixed label below").padding(n as f64),
            switch(),
        ])
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    });
    let w = TestWindow::new(&host, Size::new(420.0, 320.0));
    w.pump(0.1);
    let view = host.ns_view();
    let before = identities(&host);
    for i in 1..=10 {
        value.set(i);
        render_now();
        assert_eq!(host.texts().iter().find(|(s, _)| s.starts_with("value")).map(|(s, _)| s.clone()), Some(format!("value {i}")));
        assert_no_animations(&view, &format!("plain set {i}"));
        assert_eq!(identities(&host), before, "plain set {i} re-created layers");
    }
}

/// `with_animation` animates only the layers whose geometry changed — position/bounds — and never
/// cross-fades a text that kept its content (re-laid out at a new width).
fn animated_change_touches_only_changed_layers() {
    let wide = State::new(false);
    let wd = wide.clone();
    let host = Host::new(move || {
        let width = if wd.get() { 320.0 } else { 160.0 };
        VStack::new(views![
            Text::new("Same label that wraps when its box is narrow")
                .padding(8.0)
                .frame(FrameSpec::new().width(width).height(60.0).alignment(Alignment::TOP_LEADING))
                .background(RoundedRectangle::new(8.0).fill(Color::rgb8(60, 60, 80))),
            Text::new("static row"),
            RoundedRectangle::new(6.0).fill(Color::rgb8(80, 160, 80)).frame(FrameSpec::fixed(100.0, 20.0)),
        ])
        .alignment(HAlign::Leading)
        .spacing(10.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    });
    let w = TestWindow::new(&host, Size::new(420.0, 320.0));
    w.pump(0.1);
    let view = host.ns_view();
    assert_no_animations(&view, "first render");
    let before = identities(&host);
    with_animation(Animation::linear(2.0), || wide.set(true));
    render_now();
    display_layers(&view);
    assert_eq!(identities(&host), before, "the animated change re-created layers");
    let host_layer = view.layer().expect("layer-backed");
    let static_row = host.frame_of_text("static row").expect("static row");
    let mut keys_seen = Vec::new();
    let mut static_layers = 0;
    for l in layer_tree(&view) {
        let f = l.convertRect_toLayer(l.bounds(), Some(&host_layer));
        let is_static = (f.origin.x - static_row.min_x()).abs() < 0.5 && (f.origin.y - static_row.min_y()).abs() < 0.5 && (f.size.height - static_row.height()).abs() < 0.5;
        static_layers += is_static as usize;
        let keys: Vec<String> = l.animationKeys().map(|ks| ks.iter().map(|k| k.to_string()).collect()).unwrap_or_default();
        if keys.is_empty() {
            continue;
        }
        let desc = format!("{}{keys:?} at {f:?}", l.class().name().to_string_lossy());
        assert!(!is_static, "unchanged content animated: {desc}");
        for k in &keys {
            assert!(k == "position" || k == "bounds", "only the changed geometry animates (no cross-fade of re-laid-out text): {desc}");
        }
        keys_seen.extend(keys);
    }
    assert!(static_layers > 0, "the static row's layers were found");
    assert!(keys_seen.iter().any(|k| k == "bounds"), "the box's size change animates ({keys_seen:?})");
}

/// A plain change (a timer tick) made in the same run-loop turn as a `with_animation` change
/// renders without that animation: its text doesn't cross-fade, only the animated box moves.
fn plain_change_does_not_ride_an_animated_one() {
    let tick = State::new(0u64);
    let wide = State::new(false);
    let (tk, wd) = (tick.clone(), wide.clone());
    let host = Host::new(move || {
        VStack::new(views![
            Text::new(format!("tick {}", tk.get())),
            Rectangle::new().fill(Color::rgb8(60, 60, 80)).frame(FrameSpec::fixed(if wd.get() { 300.0 } else { 120.0 }, 30.0)),
        ])
        .alignment(HAlign::Leading)
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    });
    let w = TestWindow::new(&host, Size::new(420.0, 320.0));
    w.pump(0.1);
    let view = host.ns_view();
    assert_no_animations(&view, "first render");
    // Plain first, then animated — and the reverse order — within one turn (no render between).
    for (i, plain_first) in [(1u64, true), (2, false)] {
        if plain_first {
            tick.set(i);
            with_animation(Animation::linear(2.0), || wide.set(i % 2 == 1));
        } else {
            with_animation(Animation::linear(2.0), || wide.set(i % 2 == 1));
            tick.set(i);
        }
        render_now();
        display_layers(&view);
        let host_layer = view.layer().expect("layer-backed");
        let tick_frame = host.frame_of_text(&format!("tick {i}")).expect("tick text");
        let mut box_animated = false;
        for l in layer_tree(&view) {
            let keys: Vec<String> = l.animationKeys().map(|ks| ks.iter().map(|k| k.to_string()).collect()).unwrap_or_default();
            if keys.is_empty() {
                continue;
            }
            let f = l.convertRect_toLayer(l.bounds(), Some(&host_layer));
            let on_tick = (f.origin.y - tick_frame.min_y()).abs() < 0.5 && (f.size.height - tick_frame.height()).abs() < 0.5;
            assert!(!on_tick, "round {i}: the plain tick change animated: {keys:?} at {f:?}");
            box_animated |= keys.iter().any(|k| k == "bounds");
        }
        assert!(box_animated, "round {i}: the animated box change still animates");
        w.pump(2.1);
    }
}

/// Under an animation, content follows the new geometry: a capsule's fill layer grows with its
/// frame (not held at the old size, then snapped), a `strokeBorder` width animates, and a
/// `matchedGeometryEffect` element moves as one layer (no fade-out/fade-in pair).
fn animations_follow_the_new_geometry() {
    let on = State::new(false);
    let o = on.clone();
    let host = Host::new(move || {
        let on = o.get();
        stateful(move |scope| {
            let ns = scope.namespace();
            let tabs: Vec<View> = (0..2usize)
                .map(|i| {
                    let ind = if (i == 1) == on { RoundedRectangle::new(6.0).fill(Color::rgb8(90, 90, 90)).matched_geometry_effect("ind", ns) } else { EmptyView::new().into_view() };
                    Text::new(["A", "Bbbbbbbb"][i]).padding(8.0).background(ind)
                })
                .collect();
            VStack::new(views![
                Capsule::new().fill(Color::rgb8(255, 128, 0)).frame(FrameSpec::fixed(if on { 30.0 } else { 8.0 }, 8.0)),
                Circle::new().stroke_border(Color::WHITE, if on { 4.0 } else { 0.0 }).frame(FrameSpec::fixed(30.0, 30.0)),
                HStack::new(tabs).spacing(2.0),
            ])
            .spacing(10.0)
            .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
        })
    });
    let w = TestWindow::new(&host, Size::new(420.0, 320.0));
    w.pump(0.1);
    let view = host.ns_view();
    with_animation(Animation::linear(1.0), || on.set(true));
    render_now();
    let mut keys = Vec::new();
    for l in layer_tree(&view) {
        keys.extend(l.animationKeys().map(|ks| ks.iter().map(|k| k.to_string()).collect::<Vec<_>>()).unwrap_or_default());
    }
    assert!(!keys.iter().any(|k| k.starts_with("removal.") || k.starts_with("transition.")), "the matched element moves as one: {keys:?}");
    w.pump(0.4);
    let mut capsule_layers = 0;
    let mut ring_layers = 0;
    for l in layer_tree(&view) {
        // SAFETY: plain getter.
        let Some(p) = (unsafe { l.presentationLayer() }) else { continue };
        if l.bounds().size.width == 30.0 && l.bounds().size.height == 8.0 {
            capsule_layers += 1;
            let pw = p.bounds().size.width;
            assert!(pw > 8.5 && pw < 29.5, "capsule layer {} mid-animation width {pw} (8 → 30)", l.class().name().to_string_lossy());
        }
        if let Some(s) = l.downcast_ref::<objc2_quartz_core::CAShapeLayer>()
            && s.lineWidth() == 4.0 {
                ring_layers += 1;
                let pl = p.downcast_ref::<objc2_quartz_core::CAShapeLayer>().map(|p| p.lineWidth()).unwrap_or(4.0);
                assert!(pl > 0.2 && pl < 3.8, "ring mid-animation line width {pl} (0 → 4)");
            }
    }
    assert!(capsule_layers >= 2, "capsule container + fill found ({capsule_layers})");
    assert!(ring_layers >= 1, "ring found");
}

fn main() {
    let cases: [(&str, fn()); 5] = [
        ("live_resize_keeps_layers", live_resize_keeps_layers),
        ("plain_set_adds_no_animations", plain_set_adds_no_animations),
        ("animated_change_touches_only_changed_layers", animated_change_touches_only_changed_layers),
        ("plain_change_does_not_ride_an_animated_one", plain_change_does_not_ride_an_animated_one),
        ("animations_follow_the_new_geometry", animations_follow_the_new_geometry),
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

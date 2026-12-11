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
use objc2_app_kit::{NSEventType, NSView};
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
/// `matchedGeometryEffect` element moving to another view is a SwiftUI fade pair: a copy of the
/// source fades out at the source's z-order and the element fades in at the destination, both
/// following the same frame animation.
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
    let host_layer = view.layer().expect("layer-backed");
    let (mut fading_out, mut fading_in) = (Vec::new(), Vec::new());
    for l in layer_tree(&view) {
        let keys: Vec<String> = l.animationKeys().map(|ks| ks.iter().map(|k| k.to_string()).collect()).unwrap_or_default();
        let moving = keys.iter().any(|k| k == "position");
        let f = l.convertRect_toLayer(l.bounds(), Some(&host_layer));
        if keys.iter().any(|k| k == "removal.opacity") {
            fading_out.push((moving, f));
        }
        if keys.iter().any(|k| k == "transition.opacity") {
            fading_in.push((moving, f));
        }
    }
    assert_eq!(fading_out.len(), 1, "one source copy fades out: {fading_out:?}");
    assert_eq!(fading_in.len(), 1, "the element fades in at the destination: {fading_in:?}");
    assert!(fading_out[0].0 && fading_in[0].0, "both copies move: {fading_out:?} {fading_in:?}");
    assert_eq!(fading_out[0].1, fading_in[0].1, "both copies head for the destination frame");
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

/// SwiftUI view lists: an `if` without `else` is an empty list while false, and modifiers applied to
/// it (`.frame`, `.animation`) produce nothing — as a stack child it takes no slot and no spacing,
/// and its own `.animation(_:value:)` never animates the branch's insertion or removal (the list
/// changes in the parent, whose transaction has no animation). Probed in SwiftUI (T27
/// `prim_conditional`): `HStack { opt.frame(width: 40).animation(.linear(1), value: on); bar }`
/// starts the bar at x = 0 and shows/hides the box instantly; the same in `.overlay {}` fades.
fn conditional_in_stack_reserves_nothing_and_never_animates() {
    let on = State::new(false);
    let o = on.clone();
    let host = Host::new(move || {
        let on = o.get();
        let boxed = if on { Rectangle::new().fill(Color::rgb8(255, 128, 0)).transition(Transition::opacity()) } else { EmptyView::new().into_view() };
        HStack::new(views![
            // An all-empty modified Group: no slot, no spacing either.
            Group::new(views![EmptyView::new()]).padding(8.0),
            boxed.frame(FrameSpec::fixed(60.0, 40.0)).animation(Animation::linear(1.0), on),
            Text::new("marker"),
        ])
        .spacing(20.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    });
    let w = TestWindow::new(&host, Size::new(420.0, 320.0));
    w.pump(0.1);
    let view = host.ns_view();
    let x = || host.frame_of_text("marker").expect("marker").min_x();
    assert!(x() < 1.0, "an empty conditional (with .frame/.padding) reserves nothing: marker at x = {}", x());
    on.set(true);
    render_now();
    assert_no_animations(&view, "inserting the branch under its own .animation (stack child)");
    assert!((x() - 80.0).abs() < 1.0, "the shown box takes its 60 pt + 20 pt spacing: marker at x = {}", x());
    on.set(false);
    render_now();
    assert_no_animations(&view, "removing the branch under its own .animation (stack child)");
    assert!(x() < 1.0, "back to no slot: marker at x = {}", x());
    w.pump(0.1);
}

/// Content emptied under a changed `.animation(_:value:)` (a dialog closing) runs its removal
/// transition with that animation, though the modifier sits inside the parent — and stays in its
/// own plane, above a native view painted before it. The dialog is `.overlay` content like
/// AppShell's: as a stack child, an emptied `if` and its modifiers leave the list at once (SwiftUI
/// view-list semantics, `conditional_in_stack_reserves_nothing_and_never_animates`).
fn removal_under_animation_modifier_animates() {
    let show = State::new(true);
    let s = show.clone();
    let host = Host::new(move || {
        let on = s.get();
        let dialog = if on {
            Text::new("dialog").padding(20.0).background(Color::rgb8(40, 40, 40)).transition(Transition::opacity())
        } else {
            EmptyView::new().into_view()
        };
        ZStack::new(views![Text::new("base"), switch()])
            .overlay(dialog.animation(Animation::linear(1.0), on))
            .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
    });
    let w = TestWindow::new(&host, Size::new(420.0, 320.0));
    w.pump(0.1);
    let view = host.ns_view();
    show.set(false);
    render_now();
    let keys: Vec<String> = layer_tree(&view).iter().flat_map(|l| l.animationKeys().map(|ks| ks.iter().map(|k| k.to_string()).collect::<Vec<_>>()).unwrap_or_default()).collect();
    assert!(keys.iter().any(|k| k == "removal.opacity"), "the dialog fades out with the modifier's animation: {keys:?}");
    let planes: Vec<_> = view.subviews().iter().filter(|v| v.class().name().to_string_lossy() == "EmberUIPlaneView").filter_map(|v| v.layer()).collect();
    assert!(planes.len() >= 2, "the native starts a second plane");
    let ghost = layer_tree(&view).into_iter().find(|l| l.animationKeys().is_some_and(|ks| ks.iter().any(|k| k.to_string() == "removal.opacity"))).expect("ghost");
    let top = planes.last().unwrap();
    assert!(ghost.superlayer().is_some_and(|s| objc2::rc::Retained::as_ptr(&s) == objc2::rc::Retained::as_ptr(top)), "the closing dialog stays in the plane above the native");
    w.pump(1.2);
    assert!(host.frame_of_text("dialog").is_none());
    assert!(animated_layers(&view).is_empty(), "ghost removed after its animation");
}

/// `PlainButtonStyle` draws its label at opacity 0.75 while pressed (sizing passes, which ask
/// for the body without the style, must not hand the undimmed label to placement).
fn plain_button_dims_while_pressed() {
    let host = Host::new(|| {
        Button::new(|| {}, Circle::new().fill(Color::WHITE).frame(FrameSpec::fixed(76.0, 76.0)).content_shape(Circle::new()))
            .button_style(ButtonStyle::Plain)
            .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
    });
    let w = TestWindow::new(&host, Size::new(200.0, 200.0));
    w.pump(0.1);
    let dimmed = || layer_tree(&host.ns_view()).iter().any(|l| (l.opacity() - 0.75).abs() < 1e-6);
    assert!(!dimmed(), "not dimmed at rest");
    w.mouse(NSEventType::LeftMouseDown, Point::new(100.0, 100.0));
    w.pump(0.1);
    assert!(dimmed(), "dimmed while pressed");
    w.mouse(NSEventType::LeftMouseUp, Point::new(100.0, 100.0));
    w.pump(0.1);
    assert!(!dimmed(), "restored on release");
}

/// Every geometry animation (position/bounds) on any layer under `view`, including repeating ones
/// (which `animated_layers` skips).
fn geometry_animations(view: &NSView) -> Vec<String> {
    layer_tree(view)
        .iter()
        .flat_map(|l| {
            l.animationKeys()
                .map(|ks| ks.iter().map(|k| k.to_string()).collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .filter(|k| k == "position" || k == "bounds")
                .map(move |k| format!("{k} on layer {:?}", l.bounds().size))
        })
        .collect()
}

/// Recording screen caret (RecordingView, empty transcript): a 2×16 row of a leading-aligned
/// `LazyVStack` in a scroll view keeps its own width on every render (cached lazy rows used to
/// take the stack's width, centring the caret at x = 339), and its blink — an opacity
/// `repeatForever` started on appear — never moves it.
fn lazy_caret_row_stays_leading_and_still() {
    let tick = State::new(0u32);
    let t = tick.clone();
    let host = Host::new(move || {
        let _ = t.get();
        let caret = stateful(|scope| {
            let on = scope.state(|| false);
            let o = on.clone();
            Rectangle::new()
                .fill(Color::rgb8(249, 115, 22))
                .frame(FrameSpec::fixed(2.0, 16.0))
                .opacity(if on.get() { 1.0 } else { 0.0 })
                .animation(Animation::ease_in_out(0.5).repeat_forever(true), on.get())
                .on_appear(move || o.set(true))
        });
        ScrollView::vertical(
            LazyVStack::new(views![Text::new("TRANSCRIPT · LIVE").padding_edges(Edges::BOTTOM, 22.0), caret.id("caret")])
                .alignment(HAlign::Leading)
                .spacing(0.0)
                .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
                .padding_edges(Edges::HORIZONTAL, 40.0)
                .padding_edges(Edges::VERTICAL, 28.0),
        )
        .shows_indicators(false)
        .into_view()
    });
    let w = TestWindow::new(&host, Size::new(760.0, 480.0));
    let view = host.ns_view();
    for i in 0..6 {
        w.pump(0.12);
        tick.set(i);
        render_now();
        let host_layer = view.layer().expect("layer-backed");
        let carets: Vec<_> = layer_tree(&view)
            .iter()
            .map(|l| l.convertRect_toLayer(l.bounds(), Some(&host_layer)))
            .filter(|f| (f.size.width - 2.0).abs() < 0.01 && (f.size.height - 16.0).abs() < 0.01)
            .map(|f| f.origin.x)
            .collect();
        assert!(!carets.is_empty(), "render {i}: no 2×16 caret layer");
        assert!(carets.iter().all(|x| (x - 40.0).abs() < 0.5), "render {i}: caret layers at x {carets:?}, want 40");
        let rows: Vec<_> = layer_tree(&view)
            .iter()
            .map(|l| l.convertRect_toLayer(l.bounds(), Some(&host_layer)))
            .filter(|f| (f.size.height - 16.0).abs() < 0.01 && f.size.width > 300.0)
            .map(|f| f.size.width)
            .collect();
        assert!(rows.is_empty(), "render {i}: caret row widened to {rows:?}");
        let geo = geometry_animations(&view);
        assert!(geo.is_empty(), "render {i}: geometry animations during the blink: {geo:?}");
    }
}

/// A frame change that lands in the transaction of a repeating `.animation` applies at once: a
/// `repeatForever` blink/pulse never animates position or bounds (it would oscillate forever).
fn repeating_animation_never_drives_geometry() {
    let state = State::new((false, 0.0_f64));
    let st = state.clone();
    let host = Host::new(move || {
        let (on, x) = st.get();
        HStack::new(views![
            Color::CLEAR.frame(FrameSpec::fixed(x, 10.0)),
            Rectangle::new()
                .fill(Color::rgb8(249, 115, 22))
                .frame(FrameSpec::fixed(2.0, 16.0))
                .opacity(if on { 1.0 } else { 0.0 })
                .animation(Animation::ease_in_out(0.5).repeat_forever(true), on),
            Spacer::new(),
        ])
        .spacing(0.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    });
    let w = TestWindow::new(&host, Size::new(420.0, 120.0));
    w.pump(0.05);
    let view = host.ns_view();
    // The blink starts in the same pass as a layout change that moves the caret by 300 pt.
    state.set((true, 300.0));
    render_now();
    let geo = geometry_animations(&view);
    assert!(geo.is_empty(), "repeatForever animated geometry: {geo:?}");
    let opacity_anims = layer_tree(&view).iter().filter(|l| l.animationKeys().is_some_and(|ks| ks.iter().any(|k| k.to_string() == "opacity"))).count();
    assert!(opacity_anims >= 1, "the blink itself must still animate opacity");
}

/// SwiftUI spinner: `.rotationEffect(spin ? 360° : 0°)` under a repeating linear animation turns
/// (a matrix animation 0° → 360° is identity → identity and never moves).
fn spinner_rotation_turns() {
    let host = Host::new(|| {
        stateful(|scope| {
            let spin = scope.state(|| false);
            let s = spin.clone();
            Circle::new()
                .trim(0.0, 0.7)
                .stroke(Color::WHITE, StrokeStyle::round(2.0))
                .frame(FrameSpec::fixed(20.0, 20.0))
                .rotation_effect(Angle::degrees(if spin.get() { 360.0 } else { 0.0 }))
                .animation(Animation::linear(0.8).repeat_forever(false), spin.get())
                .on_appear(move || s.set(true))
        })
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
    });
    let w = TestWindow::new(&host, Size::new(200.0, 200.0));
    w.pump(0.2);
    let layer = layer_tree(&host.ns_view())
        .into_iter()
        .find(|l| l.animationKeys().is_some_and(|ks| ks.iter().any(|k| k.to_string() == "transform.rotation.z")))
        .expect("the spinner animates its rotation angle");
    let mut angles = Vec::new();
    for _ in 0..6 {
        w.pump(0.11);
        // SAFETY: plain getter.
        let t = unsafe { layer.presentationLayer() }.expect("presentation").transform();
        angles.push(t.m12.atan2(t.m11));
    }
    let distinct = angles.windows(2).filter(|p| (p[0] - p[1]).abs() > 0.05).count();
    assert!(distinct >= 4, "the spinner turns: presentation angles {angles:?}");
}

/// `.offset` is a render effect: a shimmer band whose offset changes under a repeating animation
/// sweeps (layout moves in such a transaction still apply at once — the caret case), and keeps
/// sweeping when later renders move it (its container settling to another width, as in the
/// meeting pane) — the sweep is re-targeted, not dropped.
fn offset_sweeps_under_repeating_animation() {
    let width = State::new(150.0_f64);
    let wd = width.clone();
    let host = Host::new(move || {
        let wv = wd.get();
        stateful(move |scope| {
            let phase = scope.state(|| 0.0_f64);
            let p = phase.clone();
            Rectangle::new()
                .fill(Color::WHITE)
                .frame(FrameSpec::fixed(wv * 0.2, 20.0))
                .offset(-wv * 0.2 + phase.get() * wv, 0.0)
                .frame(FrameSpec::fixed(wv, 20.0).alignment(Alignment::LEADING))
                .on_appear(move || with_animation(Animation::linear(1.3).repeat_forever(false), || p.set(1.0)))
        })
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
    });
    let w = TestWindow::new(&host, Size::new(240.0, 100.0));
    w.pump(0.2);
    let sweeping = |label: &str| {
        let band = layer_tree(&host.ns_view())
            .into_iter()
            .find(|l| l.animationKeys().is_some_and(|ks| ks.iter().any(|k| k.to_string() == "offset")))
            .unwrap_or_else(|| panic!("{label}: the band runs its offset sweep"));
        let mut xs = Vec::new();
        for _ in 0..6 {
            w.pump(0.11);
            // SAFETY: plain getter.
            xs.push(unsafe { band.presentationLayer() }.expect("presentation").position().x);
        }
        let moving = xs.windows(2).filter(|p| (p[0] - p[1]).abs() > 1.0).count();
        assert!(moving >= 4, "{label}: the band sweeps: presentation x {xs:?}");
    };
    sweeping("after the trigger");
    // The container settles to another width (plain render): the band moves, the sweep goes on.
    width.set(200.0);
    render_now();
    sweeping("after the band's geometry changed");
}

/// A view whose sibling below turns into a native view moves to the next layer plane: its layer
/// (and a running repeating animation) moves with it — nothing re-created, nothing left undrawn.
fn plane_change_keeps_layers_and_animations() {
    let native = State::new(false);
    let nv = native.clone();
    let host = Host::new(move || {
        let below: View = if nv.get() { switch() } else { Color::CLEAR.into_view() };
        let pulsing = stateful(|scope| {
            let on = scope.state(|| false);
            let o = on.clone();
            Rectangle::new()
                .fill(Color::rgb8(200, 100, 50))
                .frame(FrameSpec::fixed(40.0, 20.0))
                .opacity(if on.get() { 1.0 } else { 0.3 })
                .animation(Animation::ease_in_out(0.7).repeat_forever(true), on.get())
                .on_appear(move || o.set(true))
        });
        ZStack::new(views![below, pulsing]).frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
    });
    let w = TestWindow::new(&host, Size::new(200.0, 100.0));
    w.pump(0.2);
    let pulse_layer = || {
        layer_tree(&host.ns_view())
            .into_iter()
            .find(|l| l.animationKeys().is_some_and(|ks| ks.iter().any(|k| k.to_string() == "opacity")))
            .map(|l| objc2::rc::Retained::as_ptr(&l) as usize)
    };
    let before = pulse_layer().expect("the pulse runs");
    native.set(true);
    render_now();
    w.pump(0.1);
    let after = pulse_layer().expect("the pulse still runs after its sibling turned native");
    assert_eq!(before, after, "the pulsing layer moved planes instead of being re-created");
    let planes: Vec<_> = host.ns_view().subviews().iter().filter(|v| v.class().name().to_string_lossy() == "EmberUIPlaneView").filter_map(|v| v.layer()).collect();
    assert!(planes.len() >= 2, "the native starts a second plane");
    let top = planes.last().unwrap();
    let tree_of_top = {
        let mut all = Vec::new();
        fn walk(l: &objc2_quartz_core::CALayer, out: &mut Vec<usize>) {
            out.push(l as *const _ as usize);
            if let Some(subs) = unsafe { l.sublayers() } {
                for s in subs.iter() {
                    walk(&s, out);
                }
            }
        }
        walk(top, &mut all);
        all
    };
    assert!(tree_of_top.contains(&after), "the moved content is drawn in the plane above the native");
}

fn main() {
    let cases: [(&str, fn()); 13] = [
        ("live_resize_keeps_layers", live_resize_keeps_layers),
        ("plain_set_adds_no_animations", plain_set_adds_no_animations),
        ("animated_change_touches_only_changed_layers", animated_change_touches_only_changed_layers),
        ("plain_change_does_not_ride_an_animated_one", plain_change_does_not_ride_an_animated_one),
        ("animations_follow_the_new_geometry", animations_follow_the_new_geometry),
        ("removal_under_animation_modifier_animates", removal_under_animation_modifier_animates),
        ("conditional_in_stack_reserves_nothing_and_never_animates", conditional_in_stack_reserves_nothing_and_never_animates),
        ("plain_button_dims_while_pressed", plain_button_dims_while_pressed),
        ("lazy_caret_row_stays_leading_and_still", lazy_caret_row_stays_leading_and_still),
        ("repeating_animation_never_drives_geometry", repeating_animation_never_drives_geometry),
        ("spinner_rotation_turns", spinner_rotation_turns),
        ("offset_sweeps_under_repeating_animation", offset_sweeps_under_repeating_animation),
        ("plane_change_keeps_layers_and_animations", plane_change_keeps_layers_and_animations),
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

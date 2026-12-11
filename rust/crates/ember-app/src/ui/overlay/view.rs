//! `LiveContextOverlayView` (LiveOverlay.swift:213-508): the collapsed LIVE pill and the expanded
//! live-context card (header, feed of topic entries, shimmer, degraded note, resize grip).

use std::hash::{Hash, Hasher};
use std::rc::Rc;

use ember_core::{AppLanguage, LocalizedStrings, keys};
use ember_design::prelude::*;
use ember_summary::Phase;
use ember_summary::live_engine::LiveContextEntry;
use ember_ui::prelude::*;
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSCursor, NSEvent, NSPasteboard, NSPasteboardTypeString, NSView};
use objc2_foundation::{NSRect, NSString};

/// `minFeedHeight` / `maxFeedHeightCap` (:228-229).
const MIN_FEED_HEIGHT: f64 = 120.0;
const MAX_FEED_HEIGHT_CAP: f64 = 560.0;
/// `@AppStorage("ember.overlay.maxHeight") = 260`.
const DEFAULT_MAX_FEED_HEIGHT: f64 = 260.0;

/// `OverlayUIState` (:73-80), shared by the controller and the view.
#[derive(Clone)]
pub struct OverlayUi {
    pub collapsed: State<bool>,
    /// Which corner the bloom/fold grows from (follows the pin's screen quadrant).
    pub bloom_anchor: State<UnitPoint>,
}

impl OverlayUi {
    pub fn new() -> OverlayUi {
        OverlayUi {
            collapsed: State::new(true),
            bloom_anchor: State::new(UnitPoint::TOP_TRAILING),
        }
    }
}

impl Default for OverlayUi {
    fn default() -> Self {
        Self::new()
    }
}

/// What the view reads from `LiveContextEngine` (`phase`, `entries`).
#[derive(Clone)]
pub struct OverlayFeed {
    pub phase: Phase,
    pub entries: Rc<Vec<LiveContextEntry>>,
    /// `LocalizedStrings.current` resolved when the body is built (copy tooltip, degraded note).
    copy_all: String,
    unavailable: String,
}

impl OverlayFeed {
    pub fn new(phase: Phase, entries: Vec<LiveContextEntry>) -> OverlayFeed {
        OverlayFeed {
            phase,
            entries: Rc::new(entries),
            copy_all: LocalizedStrings::current("overlay.copyAll"),
            unavailable: LocalizedStrings::current("overlay2.unavailable"),
        }
    }
}

fn stored_max_height() -> f64 {
    ember_core::prefs::standard()
        .f64(keys::OVERLAY_MAX_HEIGHT)
        .unwrap_or(DEFAULT_MAX_FEED_HEIGHT)
}

/// `LiveContextOverlayView.body` (:231-251).
pub fn live_context_overlay_view(
    ui: &OverlayUi,
    feed: OverlayFeed,
    on_close: Rc<dyn Fn()>,
) -> View {
    let ui = ui.clone();
    stateful(move |scope| {
        let feed_content_height = scope.state(|| 0.0_f64);
        let live_max_height = scope.state(stored_max_height);
        let copied = scope.state(|| false);
        let pill_hovering = scope.state(|| false);
        let anchor = ui.bloom_anchor.get();
        if ui.collapsed.get() {
            Group::new(views![pill(&ui, &pill_hovering).transition(
                Transition::asymmetric(
                    Transition::opacity(),
                    Transition::scale_anchor(0.6, anchor).combined(Transition::opacity()),
                )
            )])
        } else {
            Group::new(views![
                card(
                    &ui,
                    &feed,
                    &on_close,
                    &feed_content_height,
                    &live_max_height,
                    &copied
                )
                .transition(Transition::scale_anchor(0.55, anchor).combined(Transition::opacity())),
            ])
        }
    })
}

fn rec_dot() -> View {
    Circle::new()
        .fill(EmberColor::REC)
        .frame(FrameSpec::fixed(7.0, 7.0))
        .rec_pulse()
}

fn live_label() -> View {
    Text::new("LIVE")
        .font(EmberType::mono_weight(10.0, MonoWeight::Medium))
        .tracking(1.2)
        .foreground(EmberColor::TEXT3)
        .into_view()
}

/// Collapsed LIVE pill (:255-275).
fn pill(ui: &OverlayUi, hovering: &State<bool>) -> View {
    let h = hovering.get();
    let hov = hovering.clone();
    let collapsed = ui.collapsed.clone();
    HStack::new(views![rec_dot(), live_label()])
        .spacing(7.0)
        .padding_edges(Edges::HORIZONTAL, 13.0)
        .padding_edges(Edges::VERTICAL, 9.0)
        .background(EmberColor::SURFACE2.opacity(if h { 1.0 } else { 0.94 }))
        .overlay(Capsule::new().stroke_border(
            if h {
                EmberColor::BORDER_STRONG
            } else {
                EmberColor::BORDER
            },
            1.0,
        ))
        .clip_shape(Capsule::new())
        .content_shape(Capsule::new())
        .scale_effect(if h { 1.07 } else { 1.0 })
        .animation(Animation::spring(0.28, 0.7), h)
        .padding(6.0)
        .on_hover(move |inside| hov.set(inside))
        .on_tap(move || with_animation(Animation::spring(0.34, 0.82), || collapsed.set(false)))
}

/// Expanded card (:277-299).
fn card(
    ui: &OverlayUi,
    feed: &OverlayFeed,
    on_close: &Rc<dyn Fn()>,
    content_height: &State<f64>,
    live_max_height: &State<f64>,
    copied: &State<bool>,
) -> View {
    let body = match feed.phase {
        Phase::Active => feed_view(feed, content_height, live_max_height),
        Phase::Waiting | Phase::Idle => shimmer(),
        Phase::Degraded => unavailable(&feed.unavailable),
    };
    VStack::new(views![
        header(ui, feed, on_close, copied),
        body,
        (feed.phase == Phase::Active).then(|| resize_grip(live_max_height)),
    ])
    .alignment(HAlign::Leading)
    .spacing(8.0)
    .padding_edges(Edges::HORIZONTAL, 16.0)
    .padding_edges(Edges::TOP, 13.0)
    .padding_edges(Edges::BOTTOM, 6.0)
    .frame(FrameSpec::new().width(340.0).alignment(Alignment::LEADING))
    .background(EmberColor::SURFACE2.opacity(0.94))
    .overlay(RoundedRectangle::new(EmberRadius::LG).stroke_border(EmberColor::BORDER, 1.0))
    .clip_shape(RoundedRectangle::new(EmberRadius::LG))
    .animation(Animation::ease_in_out(0.3), feed.entries.len())
}

fn header_button(icon: View, action: impl Fn() + 'static) -> View {
    Button::new(
        action,
        icon.frame(FrameSpec::fixed(20.0, 20.0))
            .content_shape(Rectangle::new()),
    )
    .button_style(ButtonStyle::Plain)
}

/// Header (:301-329).
fn header(
    ui: &OverlayUi,
    feed: &OverlayFeed,
    on_close: &Rc<dyn Fn()>,
    copied: &State<bool>,
) -> View {
    let copy = (!feed.entries.is_empty()).then(|| {
        let c = copied.get();
        let entries = feed.entries.clone();
        let copied = copied.clone();
        header_button(
            EmberIcon::with(
                if c { Glyph::Check } else { Glyph::Copy },
                12.0,
                2.0,
                if c {
                    EmberColor::GOOD
                } else {
                    EmberColor::TEXT3
                },
            )
            .into_view(),
            move || copy_all(&entries, &copied),
        )
        .help(&feed.copy_all)
    });
    let collapsed = ui.collapsed.clone();
    let close = on_close.clone();
    HStack::new(views![
        rec_dot(),
        live_label(),
        Spacer::new(),
        copy,
        header_button(
            EmberIcon::with(Glyph::Minus, 12.0, 2.0, EmberColor::TEXT3).into_view(),
            move || { with_animation(Animation::ease_in(0.16), || collapsed.set(true)) }
        ),
        header_button(
            EmberIcon::with(Glyph::Close, 12.0, 2.0, EmberColor::TEXT3).into_view(),
            move || close()
        ),
    ])
    .spacing(8.0)
    .into_view()
}

/// `copyAll()` (:333-343): the whole feed (timecodes included) as plain text.
fn copy_all(entries: &[LiveContextEntry], copied: &State<bool>) {
    let items: Vec<(f64, ember_summary::live_context::LiveContext)> =
        entries.iter().map(|e| (e.at, e.context.clone())).collect();
    let text = ember_summary::live_context::export_text(&items, AppLanguage::current());
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: AppKit constant.
    pb.setString_forType(&NSString::from_str(&text), unsafe {
        NSPasteboardTypeString
    });
    copied.set(true);
    let copied = copied.clone();
    crate::model::runtime::spawn(async move {
        crate::model::runtime::sleep(std::time::Duration::from_secs_f64(1.2)).await;
        copied.set(false);
    });
}

fn hash_u64(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// Feed (:349-384): wraps its content up to the user-set cap, then scrolls; follows the newest.
fn feed_view(
    feed: &OverlayFeed,
    content_height: &State<f64>,
    live_max_height: &State<f64>,
) -> View {
    let entries = feed.entries.clone();
    let last_id = entries.last().map(|e| e.id);
    let last_ctx = entries.last().map(|e| {
        let c = &e.context;
        hash_u64((&c.topic, &c.points, &c.question, &c.answer))
    });
    let ch = content_height.clone();
    let height = content_height.get().max(30.0).min(live_max_height.get());
    let rows = ForEach::new(
        entries.iter().cloned().enumerate().collect::<Vec<_>>(),
        |(_, e)| e.id,
        |(idx, e)| {
            let h = hash_u64((
                e.id,
                e.at.to_bits(),
                &e.context.topic,
                &e.context.points,
                &e.context.answer,
                idx > 0,
            ));
            entry_row(&e, idx > 0).equatable(h).id(e.id)
        },
    );
    stateful(move |scope| {
        let proxy = scope.scroll_proxy();
        let (p1, p2, p3) = (proxy.clone(), proxy.clone(), proxy.clone());
        let ch = ch.clone();
        ScrollView::vertical(
            VStack::new(views![rows.clone()])
                .alignment(HAlign::Leading)
                .spacing(0.0)
                .on_geometry_change(move |s| {
                    if (ch.get() - s.height).abs() > 0.01 {
                        ch.set(s.height);
                    }
                }),
        )
        .shows_indicators(false)
        .reader(&proxy)
        .height(height)
        .on_change(last_id, move || {
            if let Some(id) = last_id {
                with_animation(Animation::ease_out(0.25), || {
                    p1.scroll_to(id, Some(UnitPoint::BOTTOM))
                });
            }
        })
        .on_change(last_ctx, move || {
            if let Some(id) = last_id {
                with_animation(Animation::ease_out(0.25), || {
                    p2.scroll_to(id, Some(UnitPoint::BOTTOM))
                });
            }
        })
        .on_appear(move || {
            if let Some(id) = last_id {
                p3.scroll_to(id, Some(UnitPoint::BOTTOM));
            }
        })
    })
}

/// `EntryRow` (:421-484).
fn entry_row(entry: &LiveContextEntry, shows_divider: bool) -> View {
    let c = &entry.context;
    let mut rows: Vec<View> = vec![
        HStack::new(views![
            Text::new(ember_platform::format::timecode(entry.at))
                .font(EmberType::mono(10.0))
                .foreground(EmberColor::TEXT3),
            Text::markdown_inline(&c.topic)
                .font(EmberType::semibold(13.0))
                .foreground(EmberColor::accent_text())
                .fixed_size_axes(false, true),
        ])
        .alignment(VAlign::FirstTextBaseline)
        .spacing(8.0)
        .into_view(),
    ];
    rows.extend(c.points.iter().map(|p| bubble(p, "→")));
    if let Some(a) = &c.answer {
        rows.push(bubble(a, "?"));
    }
    VStack::new(rows)
        .alignment(HAlign::Leading)
        .spacing(6.0)
        .frame(
            FrameSpec::new()
                .max_width(f64::INFINITY)
                .alignment(Alignment::LEADING),
        )
        .padding_edges(Edges::VERTICAL, 8.0)
        .overlay_aligned(
            shows_divider.then(|| Rectangle::new().fill(EmberColor::BORDER).height(1.0)),
            Alignment::TOP,
        )
}

fn bubble(text: &str, marker: &str) -> View {
    HStack::new(views![
        Text::new(marker)
            .font(EmberType::semibold(12.0))
            .foreground(EmberColor::accent_text()),
        Text::markdown_inline(text)
            .font(EmberType::medium(12.0))
            .line_spacing(2.0)
            .foreground(EmberColor::TEXT)
            .fixed_size_axes(false, true),
    ])
    .alignment(VAlign::Top)
    .spacing(6.0)
    .padding_edges(Edges::HORIZONTAL, 9.0)
    .padding_edges(Edges::VERTICAL, 6.0)
    .frame(
        FrameSpec::new()
            .max_width(f64::INFINITY)
            .alignment(Alignment::LEADING),
    )
    .background(EmberColor::accent_weak())
    .clip_shape(RoundedRectangle::new(8.0))
}

/// Shimmer placeholder (:487-502).
fn shimmer() -> View {
    VStack::new(views![bar(180.0, 11.0), bar(280.0, 9.0), bar(230.0, 9.0)])
        .alignment(HAlign::Leading)
        .spacing(7.0)
        .shimmer_sweep()
}

fn bar(width: f64, height: f64) -> View {
    RoundedRectangle::new(4.0)
        .fill(EmberColor::TEXT.opacity(0.08))
        .frame(FrameSpec::fixed(width, height))
}

/// Degraded note (:504-508).
fn unavailable(text: &str) -> View {
    Text::new(text)
        .font(EmberType::regular(12.0))
        .line_spacing(2.0)
        .foreground(EmberColor::TEXT3)
        .fixed_size_axes(false, true)
}

// ---------------------------------------------------------------- resize grip

/// Bottom grip (:393-417): native view drag → `liveMaxHeight` (no animation), committed on mouse-up.
fn resize_grip(live_max_height: &State<f64>) -> View {
    let live = live_max_height.clone();
    let on_drag: Rc<dyn Fn(f64)> = Rc::new(move |delta| {
        without_animation(|| {
            live.set((live.get() + delta).clamp(MIN_FEED_HEIGHT, MAX_FEED_HEIGHT_CAP))
        })
    });
    let live = live_max_height.clone();
    let on_end: Rc<dyn Fn()> = Rc::new(move || {
        ember_core::prefs::standard().set_f64(keys::OVERLAY_MAX_HEIGHT, live.get())
    });
    let handlers = Rc::new(GripHandlers {
        on_drag,
        on_end,
    });
    let live = live_max_height.clone();
    NativeView::new(Rc::new(ClosureNative {
        kind: "ember.overlay.grip",
        make: Box::new(move |_| GripView::make(handlers.clone())),
        update: Box::new(|_, _| {}),
        size: Box::new(|p, _| Size::new(p.width.unwrap_or(0.0), p.height.unwrap_or(0.0))),
    }))
    .height(14.0)
    .overlay(
        Capsule::new()
            .fill(EmberColor::BORDER_STRONG)
            .frame(FrameSpec::fixed(36.0, 4.0))
            .allows_hit_testing(false),
    )
    .on_appear(move || live.set(stored_max_height()))
}

pub struct GripHandlers {
    on_drag: Rc<dyn Fn(f64)>,
    on_end: Rc<dyn Fn()>,
}

define_class!(
    /// `ResizeGrip.GripView` (:516-537): never moves the panel, ↕ cursor.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberOverlayGripView"]
    #[ivars = Rc<GripHandlers>]
    struct GripView;

    impl GripView {
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            // `NSCursor.resizeUpDown`, exactly as Swift (deprecated alias kept for parity).
            #[allow(deprecated)]
            let cursor = NSCursor::resizeUpDownCursor();
            self.addCursorRect_cursor(self.bounds(), &cursor);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _e: &NSEvent) {}

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            (self.ivars().on_drag)(e.deltaY());
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            (self.ivars().on_end)();
        }
    }
);

impl GripView {
    fn make(handlers: Rc<GripHandlers>) -> Retained<NSView> {
        let mtm = MainThreadMarker::new().expect("main thread");
        let this = GripView::alloc(mtm).set_ivars(handlers);
        // SAFETY: NSView designated initializer.
        let v: Retained<GripView> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        Retained::into_super(v)
    }
}

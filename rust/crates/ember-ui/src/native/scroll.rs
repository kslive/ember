//! `ScrollView` → `NSScrollView` (native elastic scrolling). The document is a nested ember-ui
//! surface managed by the host (`host::ScrollMount`).

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSScrollElasticity, NSScrollView, NSScrollerStyle, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::env::Env;
use crate::geometry::{Axis, Proposal, Size};
use crate::native::{NativeCx, NativeSpec};

/// Placeholder spec identifying scroll views in the native mount table.
pub(crate) struct ScrollMarker;

impl NativeSpec for ScrollMarker {
    fn kind(&self) -> &'static str {
        "ember.scroll"
    }
    fn make(&self, _cx: &NativeCx) -> Retained<NSView> {
        Retained::into_super(make_scroll_view(Axis::Vertical, true))
    }
    fn update(&self, _view: &NSView, _cx: &NativeCx) {}
    fn size_that_fits(&self, p: Proposal, _env: &Env) -> Size {
        p.replacing_unspecified(Size::new(10.0, 10.0))
    }
}

/// An `NSScrollView` configured like SwiftUI's `ScrollView` on macOS: transparent, overlay
/// scrollers (hidden when `shows_indicators == false`), elasticity only along the scroll axis.
pub(crate) fn make_scroll_view(axis: Axis, shows_indicators: bool) -> Retained<NSScrollView> {
    let mtm = MainThreadMarker::new().expect("main thread");
    let sv = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)));
    configure_scroll_view(&sv, axis, shows_indicators);
    sv
}

pub(crate) fn configure_scroll_view(sv: &NSScrollView, axis: Axis, shows_indicators: bool) {
    sv.setDrawsBackground(false);
    sv.contentView().setDrawsBackground(false);
    sv.setWantsLayer(true);
    sv.setScrollerStyle(NSScrollerStyle::Overlay);
    sv.setAutohidesScrollers(true);
    let vertical = axis == Axis::Vertical;
    sv.setHasVerticalScroller(vertical && shows_indicators);
    sv.setHasHorizontalScroller(!vertical && shows_indicators);
    sv.setVerticalScrollElasticity(if vertical { NSScrollElasticity::Allowed } else { NSScrollElasticity::None });
    sv.setHorizontalScrollElasticity(if vertical { NSScrollElasticity::None } else { NSScrollElasticity::Allowed });
    sv.contentView().setPostsBoundsChangedNotifications(true);
}

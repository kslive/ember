//! `NSPopover` host for SwiftUI `.popover(isPresented:arrowEdge:)`: the engine provides the
//! content view (its own host view) and size; dismissal is reported through `on_close`.

use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::{NSPopover, NSPopoverBehavior, NSPopoverDelegate, NSView, NSViewController};
use objc2_foundation::{NSNotification, NSRectEdge, NSObjectProtocol, NSPoint, NSRect, NSSize};

use super::app::mtm;
use crate::geometry::{Edge, Rect, Size};
use crate::guard::contain;

pub struct PopoverIvars {
    on_close: Rc<dyn Fn()>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIPopoverDelegate"]
    #[ivars = PopoverIvars]
    struct PopoverObserver;

    unsafe impl NSObjectProtocol for PopoverObserver {}

    unsafe impl NSPopoverDelegate for PopoverObserver {
        #[unsafe(method(popoverDidClose:))]
        fn did_close(&self, _n: &NSNotification) {
            let f = self.ivars().on_close.clone();
            contain("PopoverObserver.popoverDidClose", || f());
        }
    }
);

/// Maps a SwiftUI arrow edge to the `NSRectEdge` of the anchor rect in a view with the given
/// flippedness (SwiftUI `.bottom` = popover below the anchor).
pub fn rect_edge(edge: Edge, flipped: bool) -> NSRectEdge {
    match (edge, flipped) {
        (Edge::Top, true) | (Edge::Bottom, false) => NSRectEdge::MinY,
        (Edge::Top, false) | (Edge::Bottom, true) => NSRectEdge::MaxY,
        (Edge::Leading, _) => NSRectEdge::MinX,
        (Edge::Trailing, _) => NSRectEdge::MaxX,
    }
}

/// A shown popover. Dropping the handle does not close it; call [`PopoverHandle::close`].
pub struct PopoverHandle {
    popover: Retained<NSPopover>,
    _observer: Retained<PopoverObserver>,
}

/// Shows a transient popover anchored to `rect` (anchor view coordinates).
pub fn present_popover(
    anchor: &NSView,
    rect: Rect,
    edge: Edge,
    content: Retained<NSView>,
    size: Size,
    on_close: Rc<dyn Fn()>,
) -> PopoverHandle {
    let mtm = mtm();
    let popover = NSPopover::new(mtm);
    popover.setBehavior(NSPopoverBehavior::Transient);
    popover.setAnimates(true);
    let vc = NSViewController::new(mtm);
    content.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.width, size.height)));
    vc.setView(&content);
    popover.setContentViewController(Some(&vc));
    popover.setContentSize(NSSize::new(size.width, size.height));
    let observer = PopoverObserver::alloc(mtm).set_ivars(PopoverIvars { on_close });
    // SAFETY: NSObject's designated initializer.
    let observer: Retained<PopoverObserver> = unsafe { msg_send![super(observer), init] };
    popover.setDelegate(Some(ProtocolObject::from_ref(&*observer)));
    let r = NSRect::new(NSPoint::new(rect.origin.x, rect.origin.y), NSSize::new(rect.size.width, rect.size.height));
    popover.showRelativeToRect_ofView_preferredEdge(r, anchor, rect_edge(edge, anchor.isFlipped()));
    PopoverHandle { popover, _observer: observer }
}

impl PopoverHandle {
    pub fn close(&self) {
        // SAFETY: closing a popover we own.
        unsafe { self.popover.performClose(None) };
    }

    pub fn set_content_size(&self, size: Size) {
        self.popover.setContentSize(NSSize::new(size.width, size.height));
    }

    pub fn is_shown(&self) -> bool {
        self.popover.isShown()
    }

    pub fn ns_popover(&self) -> &NSPopover {
        &self.popover
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_edges_follow_flippedness() {
        assert_eq!(rect_edge(Edge::Bottom, true), NSRectEdge::MaxY);
        assert_eq!(rect_edge(Edge::Bottom, false), NSRectEdge::MinY);
        assert_eq!(rect_edge(Edge::Top, true), NSRectEdge::MinY);
        assert_eq!(rect_edge(Edge::Trailing, true), NSRectEdge::MaxX);
    }
}

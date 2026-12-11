//! SwiftUI `ProgressView()` (indeterminate, circular) → spinning `NSProgressIndicator`
//! (probe: style spinning, `.controlSize(.small)` → 16×16; regular → 32×32).

use std::rc::Rc;

use objc2::rc::Retained;
use objc2_app_kit::{NSControlSize, NSProgressIndicator, NSProgressIndicatorStyle, NSView};

use super::app::mtm;
use crate::env::{ControlSize, Env};
use crate::geometry::{Proposal, Size};
use crate::native::{NativeCx, NativeSpec, NativeView};
use crate::view::View;

fn ns_control_size(c: ControlSize) -> NSControlSize {
    match c {
        ControlSize::Mini => NSControlSize::Mini,
        ControlSize::Small => NSControlSize::Small,
        ControlSize::Regular => NSControlSize::Regular,
        ControlSize::Large => NSControlSize::Large,
    }
}

/// Side of the spinner per control size (intrinsic size of `NSProgressIndicator`).
pub fn spinner_side(c: ControlSize) -> f64 {
    match c {
        ControlSize::Mini => 10.0,
        ControlSize::Small => 16.0,
        ControlSize::Regular => 32.0,
        ControlSize::Large => 32.0,
    }
}

struct SpinnerSpec;

impl NativeSpec for SpinnerSpec {
    fn kind(&self) -> &'static str {
        "ember.progress.spinner"
    }
    fn make(&self, cx: &NativeCx) -> Retained<NSView> {
        let p = NSProgressIndicator::new(mtm());
        p.setStyle(NSProgressIndicatorStyle::Spinning);
        p.setIndeterminate(true);
        p.setDisplayedWhenStopped(false);
        let v: Retained<NSView> = Retained::into_super(p);
        self.update(&v, cx);
        v
    }
    fn update(&self, view: &NSView, cx: &NativeCx) {
        let Some(p) = view.downcast_ref::<NSProgressIndicator>() else { return };
        let size = cx.env.as_ref().map(|e| e.control_size).unwrap_or(ControlSize::Regular);
        p.setControlSize(ns_control_size(size));
        // SAFETY: plain AppKit call on the main thread.
        unsafe { p.startAnimation(None) };
    }
    fn size_that_fits(&self, _p: Proposal, env: &Env) -> Size {
        let s = spinner_side(env.control_size);
        Size::new(s, s)
    }
    fn unmount(&self, view: &NSView) {
        if let Some(p) = view.downcast_ref::<NSProgressIndicator>() {
            // SAFETY: plain AppKit call on the main thread.
            unsafe { p.stopAnimation(None) };
        }
    }
}

/// `ProgressView()`; size follows `.control_size(..)` from the environment.
pub struct ProgressView;

impl ProgressView {
    pub fn spinner() -> View {
        NativeView::new(Rc::new(SpinnerSpec))
    }
}

//! LIVE overlay (`App/Sources/LiveOverlay.swift`): `OverlayController` — the floating panel's
//! lifecycle, pinning and bloom anchor — and the SwiftUI card in [`view`].

pub mod fixtures;
pub mod view;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ember_core::{AppTheme, keys};
use ember_ui::appkit::OverlayPanel;
use ember_ui::appkit::overlay::{
    bloom_corner, clamped, default_pin, pinned_origin, visible_frame_for,
};
use ember_ui::prelude::*;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::model::{AppModel, OverlayApi};
pub use view::{OverlayFeed, OverlayUi, live_context_overlay_view};

/// App theme → ember-ui scheme (`AppTheme.colorScheme`, `nil` = follow the system).
pub fn scheme_of(theme: AppTheme) -> Option<ColorScheme> {
    theme.color_scheme().map(|s| match s {
        ember_core::ColorScheme::Light => ColorScheme::Light,
        ember_core::ColorScheme::Dark => ColorScheme::Dark,
    })
}

/// The overlay's view data read from the model's live-context mirror.
pub fn feed_of(model: &AppModel) -> OverlayFeed {
    OverlayFeed::new(model.live_phase(), model.live_entries())
}

struct Mounted {
    panel: OverlayPanel,
    host: Host,
}

struct Inner {
    model: Weak<AppModel>,
    mounted: RefCell<Option<Mounted>>,
    dismissed: Cell<bool>,
    ui: OverlayUi,
    /// The panel's TOP-RIGHT corner in screen coords; the panel is pinned to it.
    anchor: Cell<Option<NSPoint>>,
    repin_timer: RefCell<Option<Timer>>,
    /// Deferred shrink to the content size once the running transition has finished.
    shrink_timer: RefCell<Option<Timer>>,
}

/// `OverlayController` (:85-207). Installed into the model with `AppModel::set_overlay`.
#[derive(Clone)]
pub struct OverlayController {
    inner: Rc<Inner>,
}

impl OverlayController {
    pub fn new(model: &Rc<AppModel>) -> OverlayController {
        OverlayController {
            inner: Rc::new(Inner {
                model: Rc::downgrade(model),
                mounted: RefCell::new(None),
                dismissed: Cell::new(false),
                ui: OverlayUi::new(),
                anchor: Cell::new(None),
                repin_timer: RefCell::new(None),
                shrink_timer: RefCell::new(None),
            }),
        }
    }

    pub fn ui(&self) -> &OverlayUi {
        &self.inner.ui
    }

    fn mount(&self) {
        if self.inner.mounted.borrow().is_some() {
            return;
        }
        let model = self.inner.model.clone();
        let ui = self.inner.ui.clone();
        let close_model = self.inner.model.clone();
        let on_close: Rc<dyn Fn()> = Rc::new(move || {
            // ✕: dismissed for the session, hide, free the live model right away.
            if let Some(m) = close_model.upgrade() {
                m.close_live_overlay();
            }
        });
        let host = Host::new(move || match model.upgrade() {
            Some(m) => live_context_overlay_view(&ui, feed_of(&m), on_close.clone()),
            None => EmptyView::new().into_view(),
        });
        host.set_movable_by_background(true);
        let panel = OverlayPanel::new(&host.ns_view());
        let weak = Rc::downgrade(&self.inner);
        // `sizingOptions = [.preferredContentSize]`: the panel hugs the content's ideal size. During
        // an animated transition SwiftUI's container holds the UNION of the outgoing and incoming
        // views until the transition ends — growth applies at once, a shrink (the 0.16 s fold)
        // only after the animation finished, so the folding card is never clipped.
        host.on_ideal_size(move |size, anim| {
            if let Some(inner) = weak.upgrade() {
                inner.apply_content_size(NSSize::new(size.width, size.height), anim);
            }
        });
        // A user drag (didMove) re-learns the pin.
        let weak = Rc::downgrade(&self.inner);
        panel.on_move(move |corner| {
            if let Some(inner) = weak.upgrade() {
                inner.anchor.set(Some(corner));
                if let Some(m) = &*inner.mounted.borrow() {
                    m.panel.set_pin(Some(corner));
                }
                inner.update_bloom_anchor(corner);
            }
        });
        *self.inner.mounted.borrow_mut() = Some(Mounted { panel, host });
    }

    /// Renders the current card synchronously and resizes the panel (snapshots, first show).
    pub fn render_now(&self) {
        if let Some(m) = &*self.inner.mounted.borrow() {
            m.host.render_now();
            let s = m.host.ideal_size();
            if s.width > 0.0 && s.height > 0.0 {
                m.panel.set_content_size(NSSize::new(s.width, s.height));
            }
        }
    }

    /// The panel (once shown at least once).
    pub fn with_panel<R>(&self, f: impl FnOnce(&OverlayPanel) -> R) -> Option<R> {
        self.inner.mounted.borrow().as_ref().map(|m| f(&m.panel))
    }
}

impl Inner {
    /// Resizes the panel to the content's ideal `size`: immediately when nothing shrinks or the
    /// update is not animated; otherwise the union size now and `size` once `anim` is over.
    fn apply_content_size(self: &Rc<Self>, size: NSSize, anim: Option<Animation>) {
        self.shrink_timer.borrow_mut().take();
        let Some(m) = &*self.mounted.borrow() else { return };
        let cur = m.panel.frame().size;
        let shrinks = size.width < cur.width - 0.5 || size.height < cur.height - 0.5;
        let hold = anim.filter(|a| !a.is_repeating() && a.duration() > 0.0);
        match hold {
            Some(a) if shrinks => {
                let union = NSSize::new(size.width.max(cur.width), size.height.max(cur.height));
                m.panel.set_content_size(union);
                let weak = Rc::downgrade(self);
                *self.shrink_timer.borrow_mut() = Some(Timer::once(a.duration(), move || {
                    if let Some(inner) = weak.upgrade()
                        && let Some(m) = &*inner.mounted.borrow()
                    {
                        m.panel.set_content_size(size);
                    }
                }));
            }
            _ => m.panel.set_content_size(size),
        }
    }

    /// The bloom direction follows the screen quadrant of the pin.
    fn update_bloom_anchor(&self, corner: NSPoint) {
        let Some(vis) = visible_frame_for(corner) else {
            return;
        };
        let (trailing, top) = bloom_corner(corner, vis);
        let a = UnitPoint::new(
            if trailing { 1.0 } else { 0.0 },
            if top { 0.0 } else { 1.0 },
        );
        if self.ui.bloom_anchor.get() != a {
            self.ui.bloom_anchor.set(a);
        }
    }

    fn repin(&self) {
        let (Some(anchor), Some(m)) = (self.anchor.get(), &*self.mounted.borrow()) else {
            return;
        };
        m.panel.set_pin(Some(anchor));
        self.update_bloom_anchor(anchor);
        let size = m.panel.frame().size;
        let rect = clamped(NSRect::new(pinned_origin(anchor, size), size), anchor);
        m.panel.set_frame_origin(rect.origin);
    }

    /// The overlay follows the APP theme (`ember.theme`), not the system.
    fn apply_appearance(&self) {
        let raw = ember_core::prefs::standard()
            .string(keys::THEME)
            .unwrap_or_else(|| "auto".into());
        let theme = AppTheme::from_raw(&raw).unwrap_or(AppTheme::Auto);
        if let Some(m) = &*self.mounted.borrow() {
            m.panel.set_appearance(scheme_of(theme));
        }
    }
}

impl OverlayApi for OverlayController {
    fn is_visible(&self) -> bool {
        self.inner
            .mounted
            .borrow()
            .as_ref()
            .is_some_and(|m| m.panel.is_visible())
    }

    fn dismissed_for_session(&self) -> bool {
        self.inner.dismissed.get()
    }

    /// `show(engine:)` (:97-133).
    fn show(&self) {
        if self.inner.dismissed.get() {
            return;
        }
        self.mount();
        // Every session starts COLLAPSED at the top-right corner of the screen.
        without_animation(|| self.inner.ui.collapsed.set(true));
        if let Some(pin) = default_pin() {
            self.inner.anchor.set(Some(pin));
        }
        self.inner.apply_appearance();
        self.inner.repin();
        let visible = self.is_visible();
        if let Some(m) = &*self.inner.mounted.borrow() {
            if visible {
                m.panel.order_front_regardless();
                return;
            }
            // Fade in; re-pin once more after the first layout pass has sized the pill.
            m.panel.fade_in();
        }
        let weak = Rc::downgrade(&self.inner);
        *self.inner.repin_timer.borrow_mut() = Some(Timer::once(0.0, move || {
            if let Some(inner) = weak.upgrade() {
                inner.repin();
            }
        }));
    }

    /// `hide()` (:135-146): 0.18 s fade, then orderOut + alpha reset.
    fn hide(&self) {
        if let Some(m) = &*self.inner.mounted.borrow() {
            m.panel.fade_out(|| {});
        }
    }

    /// `end()`: hide and re-arm the ✕ for the next session.
    fn end(&self) {
        self.hide();
        self.inner.dismissed.set(false);
    }

    fn dismiss_for_session(&self) {
        self.inner.dismissed.set(true);
    }
}

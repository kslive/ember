//! LIVE overlay states (owner: App). Pairs with swiftui-ref `Sources/Screens/CasesOverlay.swift`,
//! which renders the ORIGINAL `LiveContextOverlayView` with the same fixture feed. Deliberate 2.0
//! copy change: `overlay_degraded_*` shows the provider-neutral `overlay2.unavailable`; the SwiftUI
//! reference tool (`tools/swiftui-ref-overlay/build.sh` + `Sources/Ember2Copy.swift`) renders the
//! same text, so these cases stay pixel-compared.

use std::sync::Arc;

use ember_app::ui::overlay::fixtures;
use ember_core::prefs::{self, MemoryPrefs};
use ember_core::{AccentPreset, ThemeManager};
use ember_ui::prelude::*;

use crate::catalog::Case;

/// Canvas sizes (points): pill, empty card, feed card.
const PILL: (f64, f64) = (100.0, 56.0);
const CARD: (f64, f64) = (352.0, 110.0);
const FEED: (f64, f64) = (352.0, 400.0);

/// Renders a fixture state with fresh defaults (accent "ember", language en) — the SwiftUI tool runs
/// in its own empty defaults domain, so neither side may read a developer's stored prefs.
fn state_view(name: &str) -> View {
    prefs::with_backend(Arc::new(MemoryPrefs::new()), |_| {
        ThemeManager::with_prefs(prefs::standard()).set_accent(AccentPreset::preset("ember"));
        fixtures::state_view(name)
    })
}
pub fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    for scheme in [ColorScheme::Dark, ColorScheme::Light] {
        let dark = scheme == ColorScheme::Dark;
        let c =
            |n_dark: &'static str, n_light: &'static str, (w, h): (f64, f64), f: fn() -> View| {
                Case::new(if dark { n_dark } else { n_light }, w, h, f).scheme(scheme)
            };
        v.push(c("overlay_pill_dark", "overlay_pill_light", PILL, || {
            state_view("pill")
        }));
        v.push(c(
            "overlay_waiting_dark",
            "overlay_waiting_light",
            CARD,
            || state_view("waiting"),
        ));
        v.push(c(
            "overlay_active_dark",
            "overlay_active_light",
            FEED,
            || state_view("active"),
        ));
        v.push(c(
            "overlay_degraded_dark",
            "overlay_degraded_light",
            CARD,
            || state_view("degraded"),
        ));
    }
    v
}

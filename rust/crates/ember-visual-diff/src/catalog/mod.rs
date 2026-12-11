//! Case catalog: one file per area, each exposing `pub fn cases() -> Vec<Case>`.
//!
//! * `primitives` — mirrors of the engine reference cases in `rust/tools/swiftui-ref` (owner UIVerify)
//! * `design` — design-system components (owner DesignSystem)
//! * `screens` — app screens (owners: screen agents)
//!
//! A case's `name` is the contract with the SwiftUI side: it must equal the `name` in the reference
//! `manifest.json` (and the PNG `<name>.png`). `build` returns only the case *body*; the runner wraps
//! it exactly like `swiftui-ref` does:
//! `body.frame(FrameSpec::fixed(w, h).alignment(TOP_LEADING)).background(bg)` with the case scheme,
//! bg = `#0E0E10` (dark) / `#FAF9F7` (light), rendered at scale 2.

pub mod design;
pub mod primitives;
#[cfg(feature = "screens")]
pub mod screens;

use ember_ui::prelude::*;

pub use crate::diff::Tolerance;

pub struct Case {
    /// Reference name (`manifest.json` `name`, `<name>.png`).
    pub name: &'static str,
    /// Size in points (== Swift `width` / `height`).
    pub width: f64,
    pub height: f64,
    pub scheme: ColorScheme,
    /// Builds the case body (the Swift `RefCase.body` equivalent).
    pub build: fn() -> View,
    pub tolerance: Tolerance,
}

impl Case {
    /// Dark-scheme case with the default tolerance.
    pub fn new(name: &'static str, width: f64, height: f64, build: fn() -> View) -> Case {
        Case { name, width, height, scheme: ColorScheme::Dark, build, tolerance: Tolerance::default() }
    }

    pub fn light(mut self) -> Case {
        self.scheme = ColorScheme::Light;
        self
    }

    #[allow(dead_code)] // catalog-author API
    pub fn scheme(mut self, scheme: ColorScheme) -> Case {
        self.scheme = scheme;
        self
    }

    #[allow(dead_code)] // catalog-author API
    pub fn tolerance(mut self, tolerance: Tolerance) -> Case {
        self.tolerance = tolerance;
        self
    }

    /// The exact `swiftui-ref` wrapper around the body.
    pub fn framed(&self) -> View {
        let bg = match self.scheme {
            ColorScheme::Dark => Color::hex("#0E0E10"),
            ColorScheme::Light => Color::hex("#FAF9F7"),
        };
        (self.build)().frame(FrameSpec::fixed(self.width, self.height).alignment(Alignment::TOP_LEADING)).background(bg)
    }
}

/// Cases of one area (`primitives`, `design`, `screens`), `None` for an unknown area.
pub fn area(name: &str) -> Option<Vec<Case>> {
    match name {
        "primitives" => Some(primitives::cases()),
        "design" => Some(design::cases()),
        #[cfg(feature = "screens")]
        "screens" => Some(screens::cases()),
        _ => None,
    }
}

/// Every case of every area, in catalog order.
pub fn all() -> Vec<Case> {
    let mut v = primitives::cases();
    v.extend(design::cases());
    #[cfg(feature = "screens")]
    v.extend(screens::cases());
    v
}

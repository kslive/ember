//! The Ember 2.0 showcase rendered offscreen (never-shown window) in ru/en at the minimum
//! window (920×600) and a large one (1440×900): every text inside the window, the six feature
//! tiles side by side without overlaps, the CTA and the close button close it, the screen is
//! modal (no click reaches the app below), the entrance settles to the same layout, and a
//! snapshot renders.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use ember_app::ui::whats_new_showcase::whats_new_showcase;
use ember_core::{AccentPreset, AppLanguage, LocalizedStrings, MemoryPrefs, ThemeManager};
use ember_design::prelude::EmberFonts;
use ember_ui::guard::contained_panics;
use ember_ui::prelude::*;
use ember_ui::testing::{TestWindow, animated_layers, display_layers};

const SIZES: [Size; 2] = [Size { width: 920.0, height: 600.0 }, Size { width: 1440.0, height: 900.0 }];

fn t(lang: AppLanguage, key: &str) -> String {
    LocalizedStrings::lookup(lang, key)
}

fn host_window(host: &Host, size: Size) -> TestWindow {
    let win = TestWindow::new(host, size);
    win.window().setFrameOrigin(objc2_foundation::NSPoint::new(-30000.0, -30000.0));
    win.window().orderBack(None);
    win
}

fn main() {
    // SAFETY: single-threaded, before any prefs access.
    unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.WhatsNew2-tests") };
    EmberFonts::register().expect("fonts");
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
    let mut failures = Vec::new();
    let mut check = |name: String, ok: bool| {
        println!("{} {name}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failures.push(name);
        }
    };

    for lang in [AppLanguage::Ru, AppLanguage::En] {
        for size in SIZES {
            let tag = format!("{lang:?} {}×{}", size.width, size.height);
            let closed = Rc::new(Cell::new(0));
            let c = closed.clone();
            let behind = Rc::new(Cell::new(0));
            let b = behind.clone();
            // The app below: one full-window button (a click reaching it = not modal).
            let host = Host::new(move || {
                let (c, b) = (c.clone(), b.clone());
                ZStack::new(views![
                    Button::new(move || b.set(b.get() + 1), Color::hex("#336699").into_view()).button_style(ButtonStyle::Plain),
                    whats_new_showcase(lang, false, move || c.set(c.get() + 1)),
                ])
                .into_view()
            });
            host.set_color_scheme(Some(ColorScheme::Dark));
            let win = host_window(&host, size);
            win.pump(0.3);
            let texts = host.texts();
            let inside = |r: &Rect| r.min_x() >= -0.5 && r.min_y() >= -0.5 && r.max_x() <= size.width + 0.5 && r.max_y() <= size.height + 0.5;
            let outside: Vec<&(String, Rect)> = texts.iter().filter(|(_, r)| !inside(r)).collect();
            check(format!("{tag}: every text inside the window {outside:?}"), outside.is_empty());
            let find = |s: &str| texts.iter().find(|(x, _)| x == s).map(|(_, r)| *r);
            for key in ["whatsnew2.title", "whatsnew2.subtitle", "whatsnew2.cta", "whatsnew2.stat.idle", "whatsnew2.stat.hours", "whatsnew2.stat.switch"] {
                check(format!("{tag}: '{key}' shown"), find(&t(lang, key)).is_some());
            }
            check(format!("{tag}: «2.0» shown"), find("2.0").is_some());
            let tiles: Vec<Rect> = ["models", "cloud", "mcp", "speakers", "speech", "native"]
                .iter()
                .filter_map(|k| find(&t(lang, &format!("whatsnew2.t.{k}.title"))))
                .collect();
            check(format!("{tag}: six tile titles"), tiles.len() == 6);
            let overlaps = tiles.iter().enumerate().any(|(i, a)| tiles[i + 1..].iter().any(|b| a.intersects(b)));
            check(format!("{tag}: tile titles do not overlap"), !overlaps);
            check(format!("{tag}: «2.0» is the largest text"), {
                let v = find("2.0").map_or(0.0, |r| r.size.height);
                texts.iter().all(|(s, r)| s == "2.0" || r.size.height < v)
            });

            // Modal: a click on plain showcase content (the «2.0» text) never reaches the app.
            if let Some(r) = find("2.0") {
                win.click(Point::new(r.mid_x(), r.mid_y()));
                win.pump(0.05);
            }
            check(format!("{tag}: clicks do not reach the app below"), behind.get() == 0);
            // CTA closes; so does the close button (the top-right-most button).
            check(format!("{tag}: CTA clicked"), win.click_text(&t(lang, "whatsnew2.cta")));
            win.pump(0.05);
            check(format!("{tag}: CTA closes"), closed.get() == 1);
            let close = host
                .button_frames()
                .into_iter()
                .filter(|r| r.size.width < 60.0 && r.min_y() < 80.0)
                .max_by(|a, b| a.max_x().total_cmp(&b.max_x()));
            if let Some(r) = close {
                win.click(Point::new(r.mid_x(), r.mid_y()));
                win.pump(0.05);
            }
            check(format!("{tag}: close button closes"), closed.get() == 2);
            check(format!("{tag}: still nothing reached the app below"), behind.get() == 0);
            drop(win);

            // With motion: the entrance animates, then settles (only the mark's endless ripples
            // and ring keep running) on exactly the Reduce Motion layout.
            let host_m = Host::new(move || whats_new_showcase(lang, true, || {}));
            host_m.set_color_scheme(Some(ColorScheme::Light));
            let win_m = host_window(&host_m, size);
            win_m.pump(0.1);
            let view = host_m.ns_view();
            display_layers(&view);
            let running = animated_layers(&view).len();
            check(format!("{tag}: entrance animates ({running} layers at 0.1 s)"), running >= 10);
            win_m.pump(2.2);
            display_layers(&view);
            let left = animated_layers(&view);
            check(format!("{tag}: entrance finished by 2.3 s {left:?}"), left.is_empty());
            let (a, b) = (texts, host_m.texts());
            let same = a.len() == b.len()
                && a.iter().zip(&b).all(|((s, r), (s2, r2))| s == s2 && (r.min_x() - r2.min_x()).abs() < 0.5 && (r.min_y() - r2.min_y()).abs() < 0.5);
            check(format!("{tag}: settles on the Reduce Motion layout"), same);
            drop(win_m);

            let shot = snapshot(
                whats_new_showcase(lang, false, || {}),
                &SnapshotOptions { proposal: Some(size), scale: 1.0, color_scheme: ColorScheme::Light, time: None },
            );
            check(
                format!("{tag}: snapshot renders"),
                shot.as_ref().is_ok_and(|img| {
                    img.width == size.width as u32 && img.data.chunks(4).any(|p| p[0] != img.data[0] || p[1] != img.data[1])
                }),
            );
        }
    }
    check("no contained panics".into(), contained_panics() == 0);

    if failures.is_empty() {
        println!("whats_new_showcase: all checks passed");
    } else {
        eprintln!("whats_new_showcase: {} failed: {failures:?}", failures.len());
        std::process::exit(1);
    }
}

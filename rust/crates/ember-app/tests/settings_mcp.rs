//! Settings → Integrations → «ИИ-агенты (MCP)» offscreen (never-shown window, fixture backend on
//! in-memory prefs, copy buttons recorded by `PreviewBackend::copied` — the real pasteboard is
//! never touched): the access toggle writes `agent_access`, both copy buttons copy the right text
//! and flip to «Скопировано» for a moment, the agent picker swaps the snippet. Also writes
//! snapshots (ru/en × light/dark) to `$EMBER_MCP_SHOTS` when set.
//! Runs on the main thread (harness = false).

use std::rc::Rc;

use ember_app::ui::settings::mcp::{Agent, display_code, server_name, server_path, snippet};
use ember_app::ui::settings::preview::{PreviewBackend, preview_deps};
use ember_app::ui::settings::{SettingsDeps, SettingsPreview, SettingsTab, settings_view_with};
use ember_core::{AppLanguage, LocalizedStrings};
use ember_design::prelude::EmberFonts;
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;

const SIZE: Size = Size { width: 900.0, height: 1000.0 };

fn deps(lang: AppLanguage, scheme: ColorScheme, on: bool) -> (SettingsDeps, Rc<PreviewBackend>) {
    let fx = Rc::new(PreviewBackend::default());
    let mut d = preview_deps(lang, scheme, PreviewBackend::default(), |s| s.set_agent_access(on));
    d.backend = fx.clone();
    (d, fx)
}

fn view(d: &SettingsDeps) -> View {
    settings_view_with(d, SettingsPreview { tab: Some(SettingsTab::Integrations), ..Default::default() })
}

fn centre(host: &Host, text: &str) -> Point {
    let r = host.frame_of_text(text).unwrap_or_else(|| panic!("no text '{text}' in {:?}", host.texts().iter().map(|t| &t.0).collect::<Vec<_>>()));
    Point::new(r.mid_x(), r.mid_y())
}

fn main() {
    // SAFETY: single-threaded, before any prefs access.
    unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.EmberMCP-tests") };
    EmberFonts::register().expect("fonts");
    let mut failures = Vec::new();
    let mut check = |name: &str, ok: bool| {
        println!("{} {name}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failures.push(name.to_string());
        }
    };
    let path = server_path().to_string_lossy().into_owned();
    let t = |k: &str| LocalizedStrings::lookup(AppLanguage::Ru, k);

    // Clicks (ru, dark, access off).
    let (d, fx) = deps(AppLanguage::Ru, ColorScheme::Dark, false);
    let dv = d.clone();
    let host = Host::new(move || view(&dv));
    let w = TestWindow::new(&host, SIZE);
    w.pump(0.3);
    check("section title shown", host.frame_of_text(&t("settings2.mcp.group")).is_some());
    check("server path shown", host.frame_of_text(&path).is_some());
    let cc = snippet(Agent::ClaudeCode, &path, server_name());
    check("Claude Code snippet by default", host.frame_of_text(&display_code(&cc)).is_some());

    // Toggle → SettingsStore.agent_access.
    let title = host.frame_of_text(&t("settings2.mcp.access")).expect("access row");
    let toggle = host
        .button_frames()
        .into_iter()
        .find(|b| b.size.width == 44.0 && b.size.height == 24.0 && (b.mid_y() - title.mid_y()).abs() < 40.0)
        .expect("toggle next to the access row");
    w.click(Point::new(toggle.mid_x(), toggle.mid_y()));
    w.pump(0.3);
    check("toggle turns agent access on", d.settings.with(|s| s.agent_access()));
    w.click(Point::new(toggle.mid_x(), toggle.mid_y()));
    w.pump(0.3);
    check("toggle turns it off again", !d.settings.with(|s| s.agent_access()));

    // Copy the server command.
    let copy = t("settings2.mcp.copy");
    let copied = t("settings2.mcp.copied");
    let copy_buttons = |host: &Host| {
        let mut v: Vec<Rect> = host.texts().into_iter().filter(|(s, _)| *s == copy).map(|(_, r)| r).collect();
        v.sort_by(|a, b| a.min_y().total_cmp(&b.min_y()));
        v
    };
    let first = copy_buttons(&host)[0];
    w.click(Point::new(first.mid_x(), first.mid_y()));
    w.pump(0.2);
    check("server command copied", fx.copied.borrow().last() == Some(&path));
    check("«Скопировано» shown once", host.texts().iter().filter(|(s, _)| *s == copied).count() == 1);
    w.pump(1.8);
    check("feedback resets after a moment", host.frame_of_text(&copied).is_none());

    // Picker → Codex, copy the snippet.
    w.click(centre(&host, "Codex"));
    w.pump(0.5);
    let codex = snippet(Agent::Codex, &path, server_name());
    check("Codex snippet shown", host.frame_of_text(&display_code(&codex)).is_some());
    check("Codex hint shown", host.frame_of_text(&t("settings2.mcp.hint.cli")).is_some());
    let second = copy_buttons(&host)[1];
    w.click(Point::new(second.mid_x(), second.mid_y()));
    w.pump(0.2);
    check("Codex snippet copied", fx.copied.borrow().last() == Some(&codex));
    w.click(centre(&host, "Cursor"));
    w.pump(0.5);
    check("Cursor hint shown", host.frame_of_text(&t("settings2.mcp.hint.cursor")).is_some());
    check("switching agent clears «Скопировано»", host.frame_of_text(&copied).is_none());
    drop(w);

    // Snapshots for review.
    if let Some(dir) = std::env::var_os("EMBER_MCP_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for lang in [AppLanguage::Ru, AppLanguage::En] {
            for scheme in [ColorScheme::Light, ColorScheme::Dark] {
                let (d, _) = deps(lang, scheme, true);
                let opts = SnapshotOptions { proposal: Some(Size::new(900.0, 760.0)), scale: 2.0, color_scheme: scheme, time: None };
                let img = snapshot(view(&d), &opts).expect("snapshot");
                let name = format!("settings_mcp_{}_{}.png", lang.raw_value(), if scheme == ColorScheme::Dark { "dark" } else { "light" });
                img.write_png(&dir.join(&name)).unwrap();
                println!("wrote {}", dir.join(name).display());
            }
        }
    }

    if failures.is_empty() {
        println!("all settings_mcp checks passed");
    } else {
        eprintln!("FAILED: {failures:?}");
        std::process::exit(1);
    }
}

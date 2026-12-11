//! Dev-flavor-only test hooks (compiled out of `prod`):
//! * `EMBER_SMOKE_SNAPSHOT=<dir>` — render the main window + overlay states offscreen to PNGs, dump
//!   the menu-bar menus, quit; never shows or activates anything (isolated defaults suite unless
//!   `EMBER_DEFAULTS_SUITE` is set).
//! * `EMBER_NO_PROMPTS=1` — the real app with no-op notification/calendar/login-item/keychain
//!   hooks, so no macOS permission prompt can appear.
//! * `EMBER_AUTOQUIT_AFTER=<seconds>` — `NSApp.terminate(nil)` after N s through the normal quit
//!   path; every lifecycle step is logged to os_log (category `lifecycle`).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use ember_app::lifecycle::{self, AppContext};
use ember_app::services::{PlatformApi, Services};
use ember_app::ui::menubar;
use ember_app::ui::overlay::fixtures;
use ember_app::ui::root::{RootCtx, root_view};
use ember_platform::calendar::Access;
use ember_platform::log::Logger;
use ember_platform::notify::AuthStatus;
use ember_ui::prelude::*;
use objc2::MainThreadMarker;

use crate::app::MAIN_CONTENT;

static TRACE: AtomicBool = AtomicBool::new(false);

/// Logs a lifecycle step to os_log when `EMBER_AUTOQUIT_AFTER` is active.
pub fn trace(step: &str) {
    if TRACE.load(Ordering::Relaxed) {
        Logger::new("lifecycle").notice(step);
    }
}

/// `EMBER_NO_PROMPTS=1`.
pub fn no_prompts() -> bool {
    std::env::var("EMBER_NO_PROMPTS").is_ok_and(|v| v == "1")
}

/// `EMBER_AUTOQUIT_AFTER=<seconds>`; enables lifecycle tracing.
pub fn autoquit_after() -> Option<f64> {
    let s = std::env::var("EMBER_AUTOQUIT_AFTER").ok()?.parse::<f64>().ok().filter(|s| *s >= 0.0)?;
    TRACE.store(true, Ordering::Relaxed);
    Some(s)
}

/// The startup context: real services, with the prompt-free platform under `EMBER_NO_PROMPTS`.
pub fn launch(mtm: MainThreadMarker) -> AppContext {
    if std::env::var_os("EMBER_AUTOQUIT_AFTER").is_some() {
        TRACE.store(true, Ordering::Relaxed);
    }
    if no_prompts() {
        lifecycle::launch_with(mtm, quiet_services())
    } else {
        lifecycle::launch(mtm)
    }
}

/// The real OS integrations minus everything that could prompt or register (notifications,
/// calendar, login item, keychain).
struct QuietPlatform;

impl PlatformApi for QuietPlatform {
    fn notification_status(&self, done: Box<dyn FnOnce(AuthStatus) + Send>) {
        done(AuthStatus::Denied);
    }
    fn request_notification_authorization(&self, done: Box<dyn FnOnce(bool) + Send>) {
        done(false);
    }
    fn post_notification(&self, _title: &str, _body: &str) {}
    fn install_notification_presentation(&self) {}
    fn calendar_access(&self) -> Access {
        Access::Denied
    }
    fn request_calendar_access(&self) {}
    fn calendar_event_title(&self, _at: SystemTime) -> Option<String> {
        None
    }
    fn set_launch_at_login(&self, _on: bool) -> bool {
        false
    }
    fn deepseek_key(&self) -> Option<String> {
        None
    }
}

fn quiet_services() -> Services {
    let mut services = Services::system();
    services.platform = Arc::new(QuietPlatform);
    services
}

/// Runs the smoke snapshot mode and exits when `EMBER_SMOKE_SNAPSHOT` is set.
pub fn smoke_if_requested(mtm: MainThreadMarker) {
    let Some(dir) = std::env::var_os("EMBER_SMOKE_SNAPSHOT") else { return };
    // Smoke runs never touch the user's defaults domain: isolated suite unless one is given.
    if std::env::var_os("EMBER_DEFAULTS_SUITE").is_none() {
        // SAFETY: single-threaded, before any prefs access or service thread.
        unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.App-tests") };
    }
    let code = match smoke(mtm, Path::new(&dir)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("smoke: {e}");
            1
        }
    };
    std::process::exit(code);
}

fn write_png(dir: &Path, name: &str, view: View, proposal: Option<Size>, scheme: ColorScheme) -> Result<PathBuf, String> {
    let opts = SnapshotOptions { proposal, scale: 2.0, color_scheme: scheme, time: None };
    let img = snapshot(view, &opts)?;
    let path = dir.join(format!("{name}.png"));
    img.write_png(&path)?;
    Ok(path)
}

/// Menu titles (`build_menu` → `NSMenu`, never shown).
fn menu_titles(items: &[MenuItem]) -> Vec<String> {
    let menu = build_menu(items);
    menu.itemArray()
        .iter()
        .map(|i| if i.isSeparatorItem() { "---".to_string() } else { i.title().to_string() })
        .collect()
}

fn smoke(mtm: MainThreadMarker, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ctx = Rc::new(lifecycle::launch_with(mtm, quiet_services()));
    let rc = RootCtx::new(&ctx);
    let mut written = Vec::new();
    let main = Some(Size::new(MAIN_CONTENT.0, MAIN_CONTENT.1));
    let onboarded = ctx.onboarded.get();
    for (scheme, tag) in [(ColorScheme::Dark, "dark"), (ColorScheme::Light, "light")] {
        for (flag, screen) in [(true, "shell"), (false, "onboarding")] {
            ctx.onboarded.set(flag);
            written.push(write_png(dir, &format!("main_{screen}_{tag}"), root_view(&rc), main, scheme)?);
        }
        for (state, _, _) in fixtures::states() {
            written.push(write_png(dir, &format!("overlay_{state}_{tag}"), fixtures::state_view(state), None, scheme)?);
        }
    }
    let noop: Rc<dyn Fn()> = Rc::new(|| {});
    let mut menus = String::new();
    for flag in [false, true] {
        ctx.onboarded.set(flag);
        let titles = menu_titles(&menubar::menu_items(&ctx, &noop));
        menus.push_str(&format!("onboarded={flag} state={:?}: {}\n", ctx.model.menu_bar_state(flag), titles.join(" | ")));
    }
    ctx.onboarded.set(onboarded);
    std::fs::write(dir.join("menubar.txt"), menus).map_err(|e| e.to_string())?;
    for p in &written {
        println!("{}", p.display());
    }
    Ok(())
}

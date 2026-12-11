//! `EmberApp` (App/Sources/EmberApp.swift): NSApplication + delegate wired to the model
//! lifecycle, the main window (`Window("Ember", id: "main")`), the menu-bar extra, the default
//! main menu and the LIVE overlay controller. `EMBER_SMOKE_SNAPSHOT=<dir>` renders the main
//! window and overlay states offscreen to PNGs and quits without showing or activating anything.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use ember_app::lifecycle::{self, AppContext};
use ember_app::model::{AppModel, State, UpdaterModel};
use ember_app::services::{PlatformApi, Services};
use ember_app::ui::menubar::{self, MenuBar};
use ember_app::ui::overlay::{OverlayController, fixtures};
use ember_app::ui::root::{RootCtx, root_view};
use ember_core::{LocaleManager, SettingsStore, ThemeManager};
use ember_design::prelude::EmberFonts;
use ember_platform::calendar::Access;
use ember_platform::notify::AuthStatus;
use ember_store::TemplateStore;
use ember_ui::appkit::app::{self as nsapp, ActivationPolicy, AppCallbacks, TerminateReply};
use ember_ui::appkit::{MainWindow, WindowConfig};
use ember_ui::prelude::*;
use objc2::MainThreadMarker;
use objc2_foundation::NSSize;

/// Default content size of a fresh window: the 920×600 minimum (SwiftUI's ideal = min).
const MAIN_CONTENT: (f64, f64) = (920.0, 600.0);

struct App {
    ctx: Rc<AppContext>,
    window: Rc<MainWindow>,
    _root: Host,
    _menu_bar: MenuBar,
    _overlay: OverlayController,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn app() -> Option<Rc<App>> {
    APP.with(|a| a.borrow().clone())
}

/// `openWindow(id: "main")` + `NSApp.activate(ignoringOtherApps: true)`.
fn activate_app() {
    if let Some(a) = app() {
        a.window.show(true);
    }
}

pub fn run() -> ! {
    let mtm = MainThreadMarker::new().expect("main thread");
    // `EmberApp.init`: `EmberFonts.register()` (setenv happens in `lifecycle::launch`).
    let _ = EmberFonts::register();
    if let Some(dir) = std::env::var_os("EMBER_SMOKE_SNAPSHOT") {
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
    let ctx = Rc::new(lifecycle::launch(mtm));
    let callbacks = AppCallbacks {
        should_terminate: Some(Box::new(|| match app() {
            Some(a) => match a.ctx.should_terminate(nsapp::reply_to_terminate) {
                lifecycle::TerminateReply::Now => TerminateReply::Now,
                lifecycle::TerminateReply::Later => TerminateReply::Later,
            },
            None => TerminateReply::Now,
        })),
        will_terminate: Some(Box::new(|| {
            if let Some(a) = app() {
                a.ctx.will_terminate();
            }
        })),
        // Dock click with the window closed reopens the `Window` scene.
        should_handle_reopen: Some(Box::new(|has_visible| {
            if !has_visible && let Some(a) = app() {
                a.window.show(false);
            }
            true
        })),
        did_become_active: Some(Box::new(|| {
            if let Some(a) = app() {
                a.ctx.did_become_active();
            }
        })),
        did_resign_active: None,
    };
    nsapp::run(move || did_finish_launching(ctx), callbacks)
}

fn did_finish_launching(ctx: Rc<AppContext>) {
    nsapp::set_activation_policy(ActivationPolicy::Regular);
    nsapp::set_main_menu(nsapp::default_main_menu(
        ember_platform::flavor::identity().app_name,
    ));
    ctx.did_finish_launching();

    let overlay = OverlayController::new(&ctx.model);
    ctx.model.set_overlay(Box::new(overlay.clone()));

    let rc = RootCtx::new(&ctx);
    let window_cell: Rc<RefCell<Option<Rc<MainWindow>>>> = Rc::new(RefCell::new(None));
    let applied: Rc<Cell<Option<Option<ColorScheme>>>> = Rc::new(Cell::new(None));
    let root = {
        let (rc, window_cell, applied) = (rc.clone(), window_cell.clone(), applied.clone());
        Host::new(move || {
            // `.preferredColorScheme(theme.theme.colorScheme)` on the window.
            let scheme = rc.preferred_color_scheme();
            if applied.get() != Some(scheme)
                && let Some(w) = &*window_cell.borrow()
            {
                w.set_appearance(scheme);
                applied.set(Some(scheme));
            }
            root_view(&rc)
        })
    };
    let cfg = WindowConfig::main_hidden_titlebar(
        "Ember",
        NSSize::new(MAIN_CONTENT.0, MAIN_CONTENT.1),
        NSSize::new(MAIN_CONTENT.0, MAIN_CONTENT.1),
    );
    let window = Rc::new(MainWindow::new(&cfg, &root.ns_view()));
    let scheme = rc.preferred_color_scheme();
    window.set_appearance(scheme);
    applied.set(Some(scheme));
    *window_cell.borrow_mut() = Some(window.clone());
    root.render_now();

    let menu_bar = MenuBar::new(&ctx, Rc::new(activate_app));
    APP.with(|a| {
        *a.borrow_mut() = Some(Rc::new(App {
            ctx,
            window: window.clone(),
            _root: root,
            _menu_bar: menu_bar,
            _overlay: overlay,
        }))
    });
    window.show(true);
}

// ---------------------------------------------------------------- smoke mode

/// The real OS integrations minus everything that could prompt or register (notifications,
/// calendar, login item, keychain) — smoke runs must stay invisible.
struct SmokePlatform;

impl PlatformApi for SmokePlatform {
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

fn smoke_context(mtm: MainThreadMarker) -> AppContext {
    let mut services = Services::system();
    services.platform = Arc::new(SmokePlatform);
    AppContext {
        locale: State::new(LocaleManager::new(None)),
        theme: State::new(ThemeManager::new()),
        settings: State::new(SettingsStore::new()),
        updater: UpdaterModel::system(),
        templates: TemplateStore::new(mtm),
        model: AppModel::new(services),
        onboarded: State::new(
            ember_core::prefs::standard()
                .bool(ember_core::settings::keys::ONBOARDED)
                .unwrap_or(false),
        ),
    }
}

fn write_png(
    dir: &Path,
    name: &str,
    view: View,
    proposal: Option<Size>,
    scheme: ColorScheme,
) -> Result<PathBuf, String> {
    let opts = SnapshotOptions {
        proposal,
        scale: 2.0,
        color_scheme: scheme,
        time: None,
    };
    let img = snapshot(view, &opts)?;
    let path = dir.join(format!("{name}.png"));
    img.write_png(&path)?;
    Ok(path)
}

/// Menu titles (`build_menu` → `NSMenu`, never shown) for the manifest.
fn menu_titles(items: &[MenuItem]) -> Vec<String> {
    let menu = build_menu(items);
    menu.itemArray()
        .iter()
        .map(|i| {
            if i.isSeparatorItem() {
                "---".to_string()
            } else {
                i.title().to_string()
            }
        })
        .collect()
}

fn smoke(mtm: MainThreadMarker, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ctx = Rc::new(smoke_context(mtm));
    let rc = RootCtx::new(&ctx);
    let mut written = Vec::new();
    let main = Some(Size::new(MAIN_CONTENT.0, MAIN_CONTENT.1));
    let onboarded = ctx.onboarded.get();
    for (scheme, tag) in [(ColorScheme::Dark, "dark"), (ColorScheme::Light, "light")] {
        for (flag, screen) in [(true, "shell"), (false, "onboarding")] {
            ctx.onboarded.set(flag);
            written.push(write_png(
                dir,
                &format!("main_{screen}_{tag}"),
                root_view(&rc),
                main,
                scheme,
            )?);
        }
        for (state, _, _) in fixtures::states() {
            written.push(write_png(
                dir,
                &format!("overlay_{state}_{tag}"),
                fixtures::state_view(state),
                None,
                scheme,
            )?);
        }
    }
    ctx.onboarded.set(onboarded);

    let noop: Rc<dyn Fn()> = Rc::new(|| {});
    let mut menus = String::new();
    for flag in [false, true] {
        ctx.onboarded.set(flag);
        let titles = menu_titles(&menubar::menu_items(&ctx, &noop));
        menus.push_str(&format!(
            "onboarded={flag} state={:?}: {}\n",
            ctx.model.menu_bar_state(flag),
            titles.join(" | ")
        ));
    }
    ctx.onboarded.set(onboarded);
    std::fs::write(dir.join("menubar.txt"), menus).map_err(|e| e.to_string())?;
    for p in &written {
        println!("{}", p.display());
    }
    Ok(())
}

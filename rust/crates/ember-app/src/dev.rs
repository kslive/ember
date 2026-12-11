//! Dev-flavor-only test hooks (compiled out of `prod`):
//! * `EMBER_SMOKE_SNAPSHOT=<dir>` — render the main window + overlay states offscreen to PNGs, dump
//!   the menu-bar menus, quit; never shows or activates anything (isolated defaults suite unless
//!   `EMBER_DEFAULTS_SUITE` is set).
//! * `EMBER_NO_PROMPTS=1` — the real app with no-op notification/calendar/login-item/keychain
//!   hooks, so no macOS permission prompt can appear.
//! * `EMBER_AUTOQUIT_AFTER=<seconds>` — `NSApp.terminate(nil)` after N s through the normal quit
//!   path; every lifecycle step is logged to os_log (category `lifecycle`).
//! * `EMBER_DEV_ACTIONS="route:settings;wait:2;route:home;record:start;wait:3;record:stop"` — after
//!   launch, drives the app one step per run-loop turn (`;` or `,` separated; `wait:<s>` pauses,
//!   `until:<s>:<step>` retries a step every 0.25 s until it passes or `s` seconds elapse). Each
//!   step is logged (category `lifecycle`); its outcome goes to os_log `qa` and, with
//!   `EMBER_QA_RESULTS=<file>`, to a JSON-lines results file (`qa.rs`, `scripts/live-qa.sh`).
//!   Model verbs: `route:<home|meetings|settings>`, `record:<start|stop|pause|resume>`,
//!   `snap:<name>` (PNG of the live window → `$EMBER_DEV_SNAP_DIR`), `quit`. Memory-bench verbs:
//!   `open:<n>` shows the details of the n-th meeting with a summary (summary editor visible),
//!   `wait:idle` waits until no recording/processing is active, `mark:<label>` writes a timestamp,
//!   `relief` (`bench.rs`). UI and assertion verbs: `qa.rs`.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

use ember_app::lifecycle::{self, AppContext};
use ember_app::services::{PlatformApi, Services};
use ember_app::model::AppRoute;
use ember_app::ui::menubar;
use ember_app::ui::overlay::{OverlayController, fixtures};
use ember_app::ui::root::{RootCtx, root_view};
use ember_platform::calendar::Access;
use ember_platform::log::Logger;
use ember_platform::notify::AuthStatus;
use ember_ui::appkit::MainWindow;
use ember_ui::prelude::*;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSBitmapImageFileType, NSMenu};
use objc2_foundation::NSDictionary;

use crate::qa::{self, StepResult};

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

thread_local! {
    /// The live step timers. A timer is never dropped from inside its own callback: scheduling the
    /// next one drops only those that fired before the current (last) one, so long polling
    /// scripts (`wait:idle`) don't accumulate timers.
    static ACTION_TIMERS: std::cell::RefCell<Vec<Timer>> = const { std::cell::RefCell::new(Vec::new()) };
    /// (step index, first run) of the running step (polling steps run several times).
    static STEP_START: std::cell::Cell<Option<(usize, Instant)>> = const { std::cell::Cell::new(None) };
}

/// What the script drives: the app context, the live main window and its root host, the
/// overlay and the status-item menu (rebuilt as on open).
pub struct Targets {
    pub ctx: Rc<AppContext>,
    pub window: Rc<MainWindow>,
    pub host: Host,
    pub overlay: OverlayController,
    pub status_menu: Box<dyn Fn() -> Option<Retained<NSMenu>>>,
}

struct Script {
    t: Rc<Targets>,
    steps: Vec<String>,
}

/// Starts the `EMBER_DEV_ACTIONS` script (no-op when unset). Steps are `;`-separated (`,` only
/// when the script has no `;`, since `click:x,y` contains a comma).
pub fn start_actions(targets: Targets) {
    let Ok(script) = std::env::var("EMBER_DEV_ACTIONS") else { return };
    let sep = if script.contains(';') { ';' } else { ',' };
    let steps: Vec<String> = script.split(sep).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    qa::init();
    schedule(&Rc::new(Script { t: Rc::new(targets), steps }), 0, 0.0);
}

/// Runs `f` on the main run loop after `delay` s (common modes, so also during tracking loops).
pub fn defer(delay: f64, f: impl Fn() + 'static) {
    let timer = Timer::once(delay, f);
    ACTION_TIMERS.with(|v| {
        let mut v = v.borrow_mut();
        let fired = v.len().saturating_sub(1);
        v.drain(..fired);
        v.push(timer);
    });
}

fn schedule(s: &Rc<Script>, idx: usize, delay: f64) {
    let s = s.clone();
    defer(delay, move || run_step(&s, idx));
}

/// Records the step's outcome and schedules the next one.
fn finish(s: &Rc<Script>, idx: usize, t0: Instant, r: StepResult, delay: f64) {
    qa::record(idx, &s.steps[idx], &r, t0.elapsed());
    schedule(s, idx + 1, delay);
}

fn run_step(s: &Rc<Script>, idx: usize) {
    let Some(step) = s.steps.get(idx) else {
        qa::finish_script();
        trace("dev-actions: done");
        return;
    };
    let t0 = match STEP_START.get() {
        Some((i, t0)) if i == idx => t0,
        _ => {
            trace(&format!("dev-actions: {step}"));
            qa::set_current(step);
            let now = Instant::now();
            STEP_START.set(Some((idx, now)));
            now
        }
    };
    let busy = Instant::now();
    let (verb, arg) = step.split_once(':').unwrap_or((step.as_str(), ""));
    match verb {
        "wait" if arg == "idle" => {
            let m = &s.t.ctx.model;
            crate::bench::note_stages(m);
            if m.is_recording_active() || m.meetings().iter().any(|x| m.is_processing(&x.id)) {
                schedule(s, idx, 0.25);
            } else {
                finish(s, idx, t0, Ok("idle".into()), 0.0);
            }
        }
        "wait" => finish(s, idx, t0, Ok(String::new()), arg.parse().unwrap_or(0.0)),
        // Terminating may exit inside `terminate` (nothing to drain): record and close the script
        // first.
        "quit" => {
            qa::record(idx, step, &Ok("terminate requested".into()), t0.elapsed());
            qa::finish_script();
            trace("dev-actions: quit");
            ember_ui::appkit::app::terminate();
        }
        "until" => {
            let parsed = arg.split_once(':').and_then(|(secs, inner)| Some((secs.parse::<f64>().ok()?, inner)));
            match parsed {
                None => finish(s, idx, t0, Err("expected until:<seconds>:<step>".into()), 0.0),
                Some((secs, inner)) => match exec(&s.t, inner) {
                    Err(_) if t0.elapsed().as_secs_f64() < secs => schedule(s, idx, 0.25),
                    Err(e) => finish(s, idx, t0, Err(format!("not within {secs} s: {e}")), 0.0),
                    ok => finish(s, idx, t0, ok, 0.0),
                },
            }
        }
        _ => {
            let s2 = s.clone();
            let done = Box::new(move |r| finish(&s2, idx, t0, r, 0.0));
            if !qa::start_async(&s.t, verb, arg, done) {
                let r = exec(&s.t, step);
                finish(s, idx, t0, r, 0.0);
            }
        }
    }
    qa::add_self_time(busy.elapsed());
}

/// One synchronous step.
fn exec(t: &Rc<Targets>, step: &str) -> StepResult {
    let ctx = &t.ctx;
    let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
    match (verb, arg) {
        // The n-th meeting (sidebar order) that has a summary, i.e. shows the summary editor.
        ("open", n) => {
            let m = n.parse::<usize>().ok().and_then(|n| {
                ctx.model.meetings().into_iter().filter(|m| ctx.model.summary(&m.id).is_some()).nth(n)
            });
            let m = m.ok_or_else(|| format!("no meeting {n} with a summary"))?;
            ctx.model.selected_meeting_id.set(Some(m.id.clone()));
            ctx.model.route.set(AppRoute::Meetings);
            Ok(format!("opened {}", m.id))
        }
        ("mark", label) => {
            crate::bench::mark(label);
            Ok(String::new())
        }
        ("relief", _) => {
            crate::bench::mark(&format!("relief:{}", crate::bench::relieve()));
            Ok(String::new())
        }
        ("route", r) => {
            let route = match r {
                "home" => AppRoute::Home,
                "meetings" => AppRoute::Meetings,
                "settings" => AppRoute::Settings,
                _ => return Err(format!("unknown route {r}")),
            };
            ctx.model.route.set(route);
            Ok(String::new())
        }
        // The Home record button / ⌘R / menu-bar items.
        ("record", "start") => {
            ctx.model.start_recording(false);
            Ok(String::new())
        }
        ("record", "stop") => {
            ctx.model.stop_recording(ctx.locale.with(|l| l.language), false);
            Ok(String::new())
        }
        ("record", "pause") => {
            ctx.model.pause_recording();
            Ok(String::new())
        }
        ("record", "resume") => {
            ctx.model.resume_recording();
            Ok(String::new())
        }
        ("snap", name) => snap_window(t, name).map(|p| p.display().to_string()),
        _ => qa::exec(t, verb, arg).unwrap_or_else(|| Err(format!("unknown step {step}"))),
    }
}

/// `$EMBER_DEV_SNAP_DIR`, default `~/Library/Logs/<dir_name>/snaps`.
pub fn snap_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("EMBER_DEV_SNAP_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Logs").join(ember_platform::flavor::identity().dir_name).join("snaps")
}

/// PNG of the live main window content (`cacheDisplayInRect:` of the host view: the live layer
/// tree's model values incl. native subviews; CA filters/shadows are not drawn).
fn snap_window(t: &Targets, name: &str) -> Result<PathBuf, String> {
    let dir = snap_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let view = t.host.ns_view();
    let bounds = view.bounds();
    let rep = view.bitmapImageRepForCachingDisplayInRect(bounds).ok_or("no bitmap rep")?;
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    // SAFETY: empty properties dictionary of the documented type.
    let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }
        .ok_or("PNG encoding failed")?;
    let path = dir.join(format!("{name}.png"));
    std::fs::write(&path, data.to_vec()).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The startup context: real services, with the prompt-free platform under `EMBER_NO_PROMPTS`
/// (plus the `EMBER_BENCH_*` overrides of `bench.rs`).
pub fn launch(mtm: MainThreadMarker) -> AppContext {
    if std::env::var_os("EMBER_AUTOQUIT_AFTER").is_some() || std::env::var_os("EMBER_DEV_ACTIONS").is_some() {
        TRACE.store(true, Ordering::Relaxed);
    }
    if no_prompts() {
        let mut services = quiet_services();
        crate::bench::apply(&mut services);
        lifecycle::launch_with(mtm, services)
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
    fn request_calendar_access(&self, done: Box<dyn FnOnce(bool) + Send>) {
        done(false);
    }
    fn launch_at_login_state(&self) -> (bool, bool) {
        (false, false)
    }
    fn calendar_event_title(&self, _at: SystemTime) -> Option<String> {
        None
    }
    fn set_launch_at_login(&self, _on: bool) -> bool {
        false
    }
    fn cloud_key(&self, _provider: ember_summary::CloudProvider) -> Option<String> {
        None
    }
}

fn quiet_services() -> Services {
    let mut services = Services::system();
    services.platform = Arc::new(QuietPlatform);
    services
}

/// The account's home from the passwd database (`getpwuid`): unlike `NSHomeDirectory`/`HOME`,
/// it is not redirected by `CFFIXED_USER_HOME`.
fn real_home() -> Option<PathBuf> {
    /// `struct passwd` (macOS `<pwd.h>`).
    #[repr(C)]
    struct Passwd {
        pw_name: *mut std::ffi::c_char,
        pw_passwd: *mut std::ffi::c_char,
        pw_uid: u32,
        pw_gid: u32,
        pw_change: i64,
        pw_class: *mut std::ffi::c_char,
        pw_gecos: *mut std::ffi::c_char,
        pw_dir: *mut std::ffi::c_char,
        pw_shell: *mut std::ffi::c_char,
        pw_expire: i64,
    }
    unsafe extern "C" {
        fn getuid() -> u32;
        fn getpwuid(uid: u32) -> *mut Passwd;
    }
    // SAFETY: libc calls on the main thread before any other thread uses getpw*; the returned
    // record and its strings stay valid until the next getpw* call, and are copied right away.
    unsafe {
        let pw = getpwuid(getuid());
        if pw.is_null() || (*pw).pw_dir.is_null() {
            return None;
        }
        let dir = std::ffi::CStr::from_ptr((*pw).pw_dir);
        Some(PathBuf::from(std::ffi::OsStr::from_encoded_bytes_unchecked(dir.to_bytes())))
    }
}

/// Env vars of the dev test hooks.
const TEST_HOOKS: [&str; 5] =
    ["EMBER_DEV_ACTIONS", "EMBER_AUTOQUIT_AFTER", "EMBER_SMOKE_SNAPSHOT", "EMBER_NO_PROMPTS", "EMBER_BENCH_AUDIO"];

/// A dev test hook is active for this run.
pub fn test_hook_active() -> bool {
    TEST_HOOKS.iter().any(|k| std::env::var_os(k).is_some())
}

/// Every dev test hook must run in a throwaway home: `HOME`/`CFFIXED_USER_HOME` relocate the
/// meetings store and caches. (They do NOT relocate the standard defaults domain — cfprefsd keys it
/// by the real home — so hook runs also use `EMBER_DEFAULTS_SUITE` and skip window-frame
/// autosave, see `app.rs`.) A hook launched against the real home would write test meetings into
/// the user's data, so it refuses to start instead.
pub fn require_test_home() {
    let Some(hook) = TEST_HOOKS.iter().find(|k| std::env::var_os(k).is_some()) else { return };
    let fixed = std::env::var_os("CFFIXED_USER_HOME").map(PathBuf::from);
    let real = real_home();
    let isolated = match (&fixed, &real) {
        (Some(f), Some(r)) => f != r && std::env::var_os("HOME").map(PathBuf::from).as_ref() == Some(f),
        _ => false,
    };
    if !isolated {
        let msg = format!(
            "{hook} needs a temp home: launch with CFFIXED_USER_HOME=<tmp> HOME=<tmp> (refusing to touch the real home)"
        );
        Logger::new("lifecycle").notice(&msg);
        eprintln!("{msg}");
        std::process::exit(2);
    }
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

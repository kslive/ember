//! Dev-flavor-only live-QA verbs of the `EMBER_DEV_ACTIONS` script (`dev.rs`), driven by
//! `rust/scripts/live-qa.sh`. Every step's outcome is logged to os_log (category `qa`) and, with
//! `EMBER_QA_RESULTS=<file>`, appended to that file as one JSON object per line (the report
//! generator's input); the script ends with a `{"done":true,…}` line.
//!
//! Targets (`click`, `assert-hit`, `assert-text`, …): `x,y` in window points (top-left origin);
//! `<text>` = an exact `Text` of the main window; `~<pattern>` = case-insensitive wildcard (`*` any
//! run, `?` any char, `#` a digit); `[n]` picks the n-th match (0-based, `[-1]` = last; main-window
//! matches first); `|>` `|<` `|^` `|v` = the nearest button right of / left of / above / below the
//! text; `@dx,dy` offsets the point; `popup[n]` / `field[n]` = the n-th visible NSPopUpButton /
//! editable NSTextField. Texts not in the main window are looked up through the accessibility tree
//! of the app's other windows (popovers, the overlay panel).
//!
//! The app under QA stays hidden and inactive: no step activates it, makes a window key or opens a
//! menu-tracking session (which would grab the user's keyboard system-wide); `init` installs guards
//! that fail the run (with the main thread's call stack) if any of that happens anyway.
//!
//! Verbs: `scenario:<name>`, `log:<msg>`, `dump:<name>`, `snap-others:<name>` (PNG of every other
//! window's content: popovers, the overlay panel), `click:<t>` (never on menu-opening controls or
//! editable fields), `context:<t>=<item>` (an item of the context menu at t, built but never shown),
//! `choose:<t>=<item>` (NSPopUpButton selection + action, menu never opened),
//! `fill:<t>=<text>` (field text + `controlTextDidChange:`, no focus), `focus:<t>[=click+noautofill]`,
//! `offscreen:on|off` (main window ordered in at the back off every screen, for popovers),
//! `reveal:<t>` (scroll t into view),
//! `type:<text>`, `set-text:<text>`, `key:<chord>` (`cmd+r`, `cmd+к`, `esc`, `return`, …),
//! `menu:status/<title>` | `menu:main/<menu>/<title>`, `select:<n>`, `heartbeat[:check|stop]`,
//! `resize:<w>,<h>[,<steps>]`, `watch-text:<n>:<t>`, `watch-pixels:<n>:<x>,<y>,<w>,<h>` |
//! `watch-pixels:<n>:<t>&<w>x<h>`, `assert-pref:<key>[!]=<value>`, `assert-text:<t>`,
//! `assert-no-text:<t>`, `assert-hit:<t>`, `assert-no-animations`, `assert-root`,
//! `assert-state:<idle|recording|paused|processing>`, `assert-route:<r>`,
//! `assert-overlay:<shown|hidden>`, `assert-popover:<open|closed>`, `assert-editor-ready`,
//! `assert-meeting:<latest|selected|id>=<transcript|summary>[,…]`, `assert-export:latest`,
//! `assert-menu:status=<titles joined by |>`, `assert-activated` (an action asked to bring the
//! app forward; suppressed in QA runs).

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use ember_app::model::AppRoute;
use ember_core::RecordingStatus;
use ember_platform::log::Logger;
use ember_ui::prelude::*;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{ClassType, MainThreadMarker, Message, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationDidBecomeActiveNotification, NSBitmapImageFileType, NSControl, NSEvent, NSEventModifierFlags,
    NSEventType, NSMenu, NSMenuDidBeginTrackingNotification, NSPopUpButton, NSText, NSView, NSWindow,
    NSWindowDidBecomeKeyNotification,
};
use objc2_foundation::{
    NSActivityOptions, NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSPoint, NSProcessInfo, NSRect, NSSize, NSString,
};

use crate::dev::{Targets, defer};

/// Completion of a multi-turn verb.
pub type DoneFn = Box<dyn FnOnce(StepResult)>;

pub type StepResult = Result<String, String>;

thread_local! {
    static ACTIVATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Dev test-hook runs (QA, benches) never activate or show the app (no focus stealing):
/// `activate_app` (menu-bar items, Dock reopen, Window ▸ Ember, recording start) only counts the
/// request, which `assert-activated` checks. `false` outside test-hook runs.
pub fn intercept_activate() -> bool {
    if !crate::dev::test_hook_active() {
        return false;
    }
    ACTIVATIONS.set(ACTIVATIONS.get() + 1);
    log("qa: activate_app requested (suppressed: no focus stealing)");
    true
}

// ------------------------------------------------------------------------------------ results

#[derive(Default)]
struct Qa {
    results: Option<PathBuf>,
    scenario: String,
    current: String,
    failures: usize,
    steps: usize,
    activity: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    /// Focus-guard notification observers (removed with the process).
    guards: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

thread_local! {
    static QA: RefCell<Qa> = RefCell::new(Qa::default());
    static BEAT: RefCell<Option<Beat>> = const { RefCell::new(None) };
}

fn log(msg: &str) {
    Logger::new("qa").notice(msg);
}

fn unix_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

fn app() -> Retained<NSApplication> {
    NSApplication::sharedApplication(MainThreadMarker::new().expect("main thread"))
}

/// Starts a QA script: results file, an App Nap opt-out so a hidden app's timers (and the
/// heartbeat) are not throttled, and the focus guards: a QA run must never open a menu-tracking
/// session (it grabs the keyboard system-wide), activate the app or make a window key — each is
/// cancelled where possible and recorded as a failure.
pub fn init() {
    let results = std::env::var_os("EMBER_QA_RESULTS").map(PathBuf::from);
    let activity = results.as_ref().map(|_| {
        NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical,
            &NSString::from_str("Ember live QA"),
        )
    });
    let center = NSNotificationCenter::defaultCenter();
    let observe = |name: &NSString, f: fn(&NSNotification)| {
        let block = RcBlock::new(move |n: NonNull<NSNotification>| {
            // SAFETY: AppKit passes a valid notification.
            f(unsafe { n.as_ref() })
        });
        // SAFETY: valid name and block; the token is kept for the process lifetime.
        unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) }
    };
    // SAFETY: AppKit notification-name constants.
    let guards = unsafe {
        vec![
            observe(NSMenuDidBeginTrackingNotification, |n| {
                let title = n.object().as_deref().and_then(|o| o.downcast_ref::<NSMenu>()).map(|m| {
                    m.cancelTrackingWithoutAnimation();
                    titles(m)
                });
                guard_fail(&format!("menu tracking began (cancelled): [{}]", title.unwrap_or_default()));
            }),
            observe(NSApplicationDidBecomeActiveNotification, |_| guard_fail("the app became active")),
            observe(NSWindowDidBecomeKeyNotification, |n| {
                let class = n.object().map(|o| o.class().name().to_string_lossy().into_owned()).unwrap_or_default();
                guard_fail(&format!("a window became key ({class})"));
            }),
        ]
    };
    let qa_run = results.is_some();
    QA.with(|q| {
        let mut q = q.borrow_mut();
        q.results = results;
        q.activity = activity;
        q.guards = guards;
    });
    if qa_run {
        suppress_external_opens();
        conceal_windows();
        ember_app::qa_park::install();
    }
    log("qa: script start");
}

/// QA runs never hand anything to other apps (Finder, browsers, System Settings, Sage): an
/// `NSWorkspace` open/reveal would activate that app and take the user's focus. Each one is
/// suppressed and fails the run as a `guard` step naming what would have opened.
fn suppress_external_opens() {
    fn desc(o: *const AnyObject) -> String {
        if o.is_null() {
            return "nil".into();
        }
        // SAFETY: a live argument object of the intercepted call.
        let d: Retained<NSString> = unsafe { msg_send![&*o, description] };
        d.to_string().replace('\n', " ")
    }
    unsafe extern "C-unwind" fn open1(_: &AnyObject, cmd: Sel, a: *const AnyObject) -> Bool {
        guard_fail(&format!("external open suppressed: {cmd:?} {}", desc(a)));
        Bool::NO
    }
    unsafe extern "C-unwind" fn open2(_: &AnyObject, cmd: Sel, a: *const AnyObject, b: *const AnyObject) -> Bool {
        guard_fail(&format!("external open suppressed: {cmd:?} {} {}", desc(a), desc(b)));
        Bool::NO
    }
    unsafe extern "C-unwind" fn reveal(_: &AnyObject, cmd: Sel, a: *const AnyObject) {
        guard_fail(&format!("external open suppressed: {cmd:?} {}", desc(a)));
    }
    unsafe extern "C-unwind" fn open_cfg(_: &AnyObject, cmd: Sel, a: *const AnyObject, _: *const AnyObject, _: *const AnyObject) {
        guard_fail(&format!("external open suppressed: {cmd:?} {}", desc(a)));
    }
    type F1 = unsafe extern "C-unwind" fn(&AnyObject, Sel, *const AnyObject) -> Bool;
    type F2 = unsafe extern "C-unwind" fn(&AnyObject, Sel, *const AnyObject, *const AnyObject) -> Bool;
    type V1 = unsafe extern "C-unwind" fn(&AnyObject, Sel, *const AnyObject);
    type V3 = unsafe extern "C-unwind" fn(&AnyObject, Sel, *const AnyObject, *const AnyObject, *const AnyObject);
    let cls = objc2_app_kit::NSWorkspace::class() as *const AnyClass as *mut AnyClass;
    // SAFETY: same-signature replacements of NSWorkspace instance methods (QA runs only).
    unsafe {
        let imps: [(Sel, objc2::runtime::Imp, &std::ffi::CStr); 5] = [
            (sel!(openURL:), std::mem::transmute::<F1, objc2::runtime::Imp>(open1), c"B@:@"),
            (sel!(selectFile:inFileViewerRootedAtPath:), std::mem::transmute::<F2, objc2::runtime::Imp>(open2), c"B@:@@"),
            (sel!(activateFileViewerSelectingURLs:), std::mem::transmute::<V1, objc2::runtime::Imp>(reveal), c"v@:@"),
            (sel!(openURL:configuration:completionHandler:), std::mem::transmute::<V3, objc2::runtime::Imp>(open_cfg), c"v@:@@@?"),
            (
                sel!(openApplicationAtURL:configuration:completionHandler:),
                std::mem::transmute::<V3, objc2::runtime::Imp>(open_cfg),
                c"v@:@@@?",
            ),
        ];
        for (s, imp, types) in imps {
            objc2::ffi::class_replaceMethod(cls, s, imp, types.as_ptr());
        }
    }
}

/// A focus-guard violation: logged, counted and recorded as a failed `guard` step, with the main
/// thread's call stack (which AppKit path made the window key / activated the app).
fn guard_fail(what: &str) {
    let scenario = QA.with(|q| {
        let mut q = q.borrow_mut();
        q.failures += 1;
        q.scenario.clone()
    });
    // SAFETY: class method returning an array of strings.
    let syms: Retained<NSArray<NSString>> = unsafe { msg_send![objc2::class!(NSThread), callStackSymbols] };
    let stack: Vec<String> = syms
        .iter()
        .skip(2)
        .take(40)
        .map(|s| s.to_string().split_whitespace().skip(3).collect::<Vec<_>>().join(" "))
        .collect();
    log(&format!("FAIL [{scenario}] guard: {what}; stack: {}", stack.join(" ← ")));
    append(
        serde_json::json!({ "t": unix_now(), "scenario": scenario, "i": -1, "step": "guard", "ok": false, "detail": what, "ms": 0.0, "stack": stack })
            .to_string(),
    );
}

pub fn set_current(step: &str) {
    QA.with(|q| q.borrow_mut().current = step.to_string());
}

fn append(line: String) {
    let path = QA.with(|q| q.borrow().results.clone());
    if let Some(p) = path
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// One step outcome → os_log `qa` + the results file.
pub fn record(idx: usize, step: &str, r: &StepResult, dur: Duration) {
    let (ok, detail) = match r {
        Ok(d) => (true, d.as_str()),
        Err(e) => (false, e.as_str()),
    };
    let scenario = QA.with(|q| {
        let mut q = q.borrow_mut();
        q.steps += 1;
        if !ok {
            q.failures += 1;
        }
        q.scenario.clone()
    });
    let ms = dur.as_secs_f64() * 1000.0;
    // Longest main-thread gap seen by the heartbeat while this step ran (QA's own time excluded).
    let gap = BEAT.with(|b| b.try_borrow_mut().ok().and_then(|mut b| b.as_mut().map(|b| std::mem::take(&mut b.step_max_ms))));
    log(&format!("{} [{scenario}] #{idx} {step} ({ms:.0} ms): {detail}", if ok { "PASS" } else { "FAIL" }));
    append(
        serde_json::json!({ "t": unix_now(), "scenario": scenario, "i": idx, "step": step, "ok": ok, "detail": detail, "ms": ms, "gap_ms": gap })
            .to_string(),
    );
}

/// The script ran to its end.
pub fn finish_script() {
    let (failures, steps) = QA.with(|q| {
        let q = q.borrow();
        (q.failures, q.steps)
    });
    log(&format!("qa: script done, {failures} failure(s) in {steps} step(s)"));
    append(serde_json::json!({ "t": unix_now(), "done": true, "failures": failures, "steps": steps }).to_string());
}

// ------------------------------------------------------------------------------------ dispatch

/// Synchronous QA verbs; `None` = not a QA verb.
pub fn exec(t: &Rc<Targets>, verb: &str, arg: &str) -> Option<StepResult> {
    Some(match verb {
        "scenario" => {
            QA.with(|q| q.borrow_mut().scenario = arg.to_string());
            log(&format!("qa: scenario {arg}"));
            Ok(String::new())
        }
        "log" => {
            log(&format!("qa: {arg}"));
            Ok(String::new())
        }
        "dump" => dump(t, arg),
        "snap-others" => snap_others(t, arg),
        "click" => resolve(t, arg).and_then(|f| click_in(&f.window, f.loc).map(|d| format!("{} → {d}", f.desc))),
        "context" => context(t, arg),
        "choose" => choose(t, arg),
        "type" => type_text(t, arg, false),
        "set-text" => type_text(t, arg, true),
        "fill" => fill(t, arg),
        "focus" => focus(t, arg),
        "key" => key(t, arg),
        "menu" => menu(t, arg),
        "select" => select(t, arg),
        "heartbeat" => heartbeat(arg),
        "assert-pref" => assert_pref(arg),
        "assert-text" => find_text(t, arg).map(|f| f.desc),
        "assert-no-text" => match find_text(t, arg) {
            Ok(f) => Err(format!("still present: {}", f.desc)),
            Err(_) => Ok("absent".into()),
        },
        "assert-hit" => assert_hit(t, arg),
        "assert-no-animations" => match t.window.ns_window().contentView() {
            None => Err("no content view".into()),
            Some(v) => {
                let found = animations(&v, arg);
                if found.is_empty() { Ok("no running layer animations".into()) } else { Err(found.join("; ")) }
            }
        },
        "assert-root" => assert_root(t),
        "assert-state" => assert_state(t, arg),
        "assert-route" => {
            let r = match t.ctx.model.route.get() {
                AppRoute::Home => "home",
                AppRoute::Meetings => "meetings",
                AppRoute::Settings => "settings",
            };
            if r == arg { Ok(r.into()) } else { Err(format!("route is {r}")) }
        }
        "assert-overlay" => assert_overlay(t, arg),
        // An NSPopover window is on screen (ember-ui `.popover`; inspected, never made key).
        "assert-popover" => {
            let open: Vec<String> = app()
                .windows()
                .iter()
                .filter(|w| w.class().name().to_string_lossy().contains("Popover") && w.isVisible())
                .map(|w| w.class().name().to_string_lossy().into_owned())
                .collect();
            match (arg, open.is_empty()) {
                ("open", false) | ("closed", true) => Ok(format!("{} open popover(s)", open.len())),
                _ => Err(format!("{} open popover(s), want {arg}", open.len())),
            }
        }
        "offscreen" => offscreen(t, arg),
        "reveal" => reveal(t, arg),
        "assert-editor-ready" => {
            let ed = ember_app::ui::meeting::editor(&t.ctx.model);
            let sel = t.ctx.model.selected_meeting_id.get();
            let (ready, settled) = (ed.controller().is_ready(), ed.settled_id());
            if ready && settled.is_some() && settled == sel {
                Ok(format!("editor ready for {}", sel.unwrap_or_default()))
            } else {
                Err(format!("ready={ready} settled={settled:?} selected={sel:?}"))
            }
        }
        "assert-meeting" => assert_meeting(t, arg),
        "assert-export" => assert_export(t),
        "assert-menu" => assert_menu(t, arg),
        // The action asked to bring the app forward (suppressed in QA runs); resets the count.
        "assert-activated" => match ACTIVATIONS.replace(0) {
            0 => Err("no activate_app request".into()),
            n => Ok(format!("{n} activate_app request(s), window shown without activation")),
        },
        _ => return None,
    })
}

/// Multi-turn QA verbs; `false` = not one of them. `done` runs exactly once.
pub fn start_async(t: &Rc<Targets>, verb: &str, arg: &str, done: DoneFn) -> bool {
    match verb {
        "resize" => resize(t, arg, done),
        "watch-text" => watch_text(t, arg, done),
        "watch-pixels" => watch_pixels(t, arg, done),
        _ => return false,
    }
    true
}

// ------------------------------------------------------------------------------------ targets

/// Wildcard match: `*` any run, `?` any char, `#` an ASCII digit; case-insensitive.
fn wild(pat: &str, s: &str) -> bool {
    fn go(p: &[char], s: &[char]) -> bool {
        match p.split_first() {
            None => s.is_empty(),
            Some(('*', rest)) => (0..=s.len()).any(|i| go(rest, &s[i..])),
            Some((c, rest)) => match s.split_first() {
                Some((x, srest)) => {
                    let ok = match c {
                        '?' => true,
                        '#' => x.is_ascii_digit(),
                        _ => c == x,
                    };
                    ok && go(rest, srest)
                }
                None => false,
            },
        }
    }
    let p: Vec<char> = pat.to_lowercase().chars().collect();
    let s: Vec<char> = s.to_lowercase().chars().collect();
    go(&p, &s)
}

fn xy(s: &str) -> Option<(f64, f64)> {
    let (x, y) = s.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// A parsed target spec `<text>[n]|<dir>@dx,dy` (`[-1]` = the last match).
struct Spec {
    text: String,
    n: isize,
    /// `>`/`<`/`^`/`v`: the nearest enabled button right of / left of / above / below the text.
    dir: Option<char>,
    off: (f64, f64),
}

/// `v[n]`, negative `n` counting from the end.
fn pick<T>(v: &[T], n: isize) -> Option<&T> {
    let i = if n < 0 { v.len() as isize + n } else { n };
    usize::try_from(i).ok().and_then(|i| v.get(i))
}

fn parse_target(spec: &str) -> Spec {
    let (mut rest, off) = match spec.rsplit_once('@') {
        Some((r, o)) if xy(o).is_some() => (r, xy(o).unwrap()),
        _ => (spec, (0.0, 0.0)),
    };
    let mut dir = None;
    for d in ['>', '<', '^', 'v'] {
        if let Some(r) = rest.strip_suffix(&format!("|{d}")) {
            rest = r;
            dir = Some(d);
        }
    }
    if rest.ends_with(']')
        && let Some(open) = rest.rfind('[')
        && let Ok(n) = rest[open + 1..rest.len() - 1].parse::<isize>()
    {
        return Spec { text: rest[..open].to_string(), n, dir, off };
    }
    Spec { text: rest.to_string(), n: 0, dir, off }
}

fn center(r: &Rect) -> (f64, f64) {
    (r.origin.x + r.size.width / 2.0, r.origin.y + r.size.height / 2.0)
}

/// The nearest enabled button in direction `dir` of the text frame `r` (same row for `<`/`>`,
/// same column for `^`/`v`) — icon-only buttons and toggles are located from their label.
fn button_near(t: &Targets, r: &Rect, dir: char) -> Option<Rect> {
    let (cx, cy) = center(r);
    let (left, right, top, bottom) = (r.origin.x, r.origin.x + r.size.width, r.origin.y, r.origin.y + r.size.height);
    t.host
        .button_frames()
        .into_iter()
        .filter_map(|b| {
            let (bx, by) = center(&b);
            let (bl, br, bt, bb) = (b.origin.x, b.origin.x + b.size.width, b.origin.y, b.origin.y + b.size.height);
            // Same row: a setting row's toggle is centred on label + description, so the band
            // reaches below the label.
            let row = by >= top - 24.0 && by <= bottom + 64.0;
            let col = (bx - cx).abs() < b.size.width / 2.0 + 24.0;
            let score = match dir {
                '>' if row && bl >= right - 1.0 => bl - right + (by - cy).abs() * 4.0,
                '<' if row && br <= left + 1.0 => left - br + (by - cy).abs() * 4.0,
                '^' if col && bb <= top + 1.0 => top - bb + (bx - cx).abs() * 4.0,
                'v' if col && bt >= bottom - 1.0 => bt - bottom + (bx - cx).abs() * 4.0,
                _ => return None,
            };
            Some((score, b))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, b)| b)
}

/// Visible native controls of the main window, top to bottom: `popup` = NSPopUpButton, `field` =
/// editable NSTextField. Frames in window base coordinates.
fn natives(t: &Targets, kind: &str) -> Vec<NSRect> {
    fn walk(v: &NSView, kind: &str, out: &mut Vec<NSRect>) {
        if v.isHiddenOrHasHiddenAncestor() || v.alphaValue() <= 0.0 {
            return;
        }
        let hit = match kind {
            "popup" => v.isKindOfClass(NSPopUpButton::class()),
            _ => v.isKindOfClass(objc2_app_kit::NSTextField::class()) && {
                let editable: bool = unsafe { msg_send![v, isEditable] };
                editable
            },
        };
        if hit {
            out.push(v.convertRect_toView(v.bounds(), None));
            return;
        }
        for s in v.subviews().iter() {
            walk(&s, kind, out);
        }
    }
    let mut out = Vec::new();
    walk(&t.host.ns_view(), kind, &mut out);
    out.sort_by(|a, b| (b.origin.y + b.size.height).total_cmp(&(a.origin.y + a.size.height)).then(a.origin.x.total_cmp(&b.origin.x)));
    out
}

fn text_matches(text: &str, s: &str) -> bool {
    match text.strip_prefix('~') {
        Some(p) => wild(p, s),
        None => s == text,
    }
}

/// A resolved target: the window, the point in its base coordinates and a description.
struct Found {
    window: Retained<NSWindow>,
    loc: NSPoint,
    /// Main-window targets: the point in host (top-left) coordinates.
    host_point: Option<Point>,
    desc: String,
}

fn main_found(t: &Targets, p: Point, desc: String) -> Result<Found, String> {
    let w = t.window.ns_window().retain();
    let h = w.contentView().ok_or("no content view")?.bounds().size.height;
    Ok(Found { window: w, loc: NSPoint::new(p.x, h - p.y), host_point: Some(p), desc })
}

fn resolve(t: &Targets, spec: &str) -> Result<Found, String> {
    if let Some((x, y)) = xy(spec) {
        return main_found(t, Point::new(x, y), format!("({x:.0}, {y:.0})"));
    }
    let Spec { text, n, dir, off: (dx, dy) } = parse_target(spec);
    if text == "popup" || text == "field" {
        let all = natives(t, &text);
        let r = pick(&all, n).ok_or_else(|| format!("{text}[{n}] not found ({} visible)", all.len()))?;
        let loc = NSPoint::new(r.origin.x + r.size.width / 2.0 + dx, r.origin.y + r.size.height / 2.0 - dy);
        let w = t.window.ns_window().retain();
        let h = w.contentView().ok_or("no content view")?.bounds().size.height;
        let p = Point::new(loc.x, h - loc.y);
        return Ok(Found { window: w, loc, host_point: Some(p), desc: format!("{text}[{n}] at ({:.0}, {:.0})", p.x, p.y) });
    }
    let frames: Vec<Rect> = t.host.texts().into_iter().filter(|(s, _)| text_matches(&text, s)).map(|(_, r)| r).collect();
    if let Some(r) = pick(&frames, n) {
        let (r, what) = match dir {
            Some(d) => (button_near(t, r, d).ok_or_else(|| format!("no button {d} of '{text}'[{n}]"))?, format!("button {d} of ")),
            None => (*r, String::new()),
        };
        let (cx, cy) = center(&r);
        let p = Point::new(cx + dx, cy + dy);
        return main_found(t, p, format!("{what}'{text}'[{n}] at ({:.0}, {:.0})", p.x, p.y));
    }
    if dir.is_some() {
        return Err(format!("'{text}'[{n}] not found in the main window ({} match(es))", frames.len()));
    }
    let ax = ax_find(t, &text);
    // `[n]` counts main-window matches first, then the other windows' ones.
    let ax_n = if n >= 0 { n - frames.len() as isize } else { n };
    if let Some((w, label, screen)) = pick(&ax, ax_n) {
        let r = w.convertRectFromScreen(*screen);
        let loc = NSPoint::new(r.origin.x + r.size.width / 2.0 + dx, r.origin.y + r.size.height / 2.0 - dy);
        let wc = w.class().name().to_string_lossy().into_owned();
        return Ok(Found { window: w.clone(), loc, host_point: None, desc: format!("'{label}' in {wc} at ({:.0}, {:.0})", loc.x, loc.y) });
    }
    Err(format!("'{text}'[{n}] not found (main window: {} match(es), other windows: {})", frames.len(), ax.len()))
}

fn find_text(t: &Targets, spec: &str) -> Result<Found, String> {
    resolve(t, spec)
}

// ------------------------------------------------------------------------------------ accessibility

/// The app's other windows that can show content (popovers, the overlay panel, alerts).
fn other_windows(t: &Targets) -> Vec<Retained<NSWindow>> {
    let main = t.window.ns_window();
    let hidden = app().isHidden();
    app()
        .windows()
        .iter()
        .filter(|w| !std::ptr::eq(&**w, main) && (w.isVisible() || hidden) && w.contentView().is_some())
        .filter(|w| !w.class().name().to_string_lossy().contains("StatusBar"))
        .collect()
}

fn responds(o: &AnyObject, sel: objc2::runtime::Sel) -> bool {
    unsafe { msg_send![o, respondsToSelector: sel] }
}

fn ax_strings(o: &AnyObject) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |v: Option<Retained<AnyObject>>| {
        if let Some(s) = v.as_deref().and_then(|v| v.downcast_ref::<NSString>()) {
            let s = s.to_string();
            if !s.is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
    };
    unsafe {
        if responds(o, objc2::sel!(accessibilityLabel)) {
            push(msg_send![o, accessibilityLabel]);
        }
        if responds(o, objc2::sel!(accessibilityTitle)) {
            push(msg_send![o, accessibilityTitle]);
        }
        if responds(o, objc2::sel!(accessibilityValue)) {
            push(msg_send![o, accessibilityValue]);
        }
    }
    out
}

fn ax_walk(o: &AnyObject, depth: usize, f: &mut dyn FnMut(&AnyObject, &[String])) {
    if depth > 48 {
        return;
    }
    f(o, &ax_strings(o));
    if !responds(o, objc2::sel!(accessibilityChildren)) {
        return;
    }
    let kids: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![o, accessibilityChildren] };
    if let Some(kids) = kids {
        for k in kids.iter() {
            ax_walk(&k, depth + 1, f);
        }
    }
}

/// (window, matched string, screen frame) of every AX element of the other windows whose
/// label/title/value matches `text`.
fn ax_find(t: &Targets, text: &str) -> Vec<(Retained<NSWindow>, String, NSRect)> {
    let mut out = Vec::new();
    for w in other_windows(t) {
        let Some(cv) = w.contentView() else { continue };
        ax_walk(&cv, 0, &mut |o, strings| {
            if let Some(s) = strings.iter().find(|s| text_matches(text, s)) {
                let fr: NSRect = unsafe { msg_send![o, accessibilityFrame] };
                out.push((w.clone(), s.clone(), fr));
            }
        });
    }
    out
}

// ------------------------------------------------------------------------------------ mouse

/// Views whose `mouseDown:` opens a menu-tracking session — which in a hidden app grabs the
/// keyboard system-wide. QA never clicks them (`choose:` selects through the control instead).
const MENU_OPENERS: [&str; 4] = ["NSPopUpButton", "NSComboBox", "NSComboButton", "NSStatusBarButton"];

/// Synthesized left click at `loc` (window base coordinates), delivered straight to the
/// hit-tested view's `mouseDown:`/`mouseUp:` (the handlers a user's click reaches; the hidden QA
/// app never has a key window and is never made key). A native control runs its own tracking loop
/// inside `mouseDown:`, so its mouseUp is queued first for that loop to dequeue. Views that would
/// open a menu are refused.
fn click_in(w: &NSWindow, loc: NSPoint) -> StepResult {
    let content = w.contentView().ok_or("no content view")?;
    // The content view sits at the frame view's origin: `loc` is valid in its superview space.
    let hit = content.hitTest(loc).ok_or_else(|| format!("nothing hit at ({:.0}, {:.0})", loc.x, loc.y))?;
    let mut v = Some(hit.clone());
    while let Some(view) = v {
        let name = view.class().name().to_string_lossy().into_owned();
        if MENU_OPENERS.iter().any(|m| name.contains(m)) {
            return Err(format!("refused: the click would open a menu ({name}); use choose:<target>=<item>"));
        }
        // Focusing a text field in the hidden window makes the input-source indicator key and
        // activates the app: fields are filled through `fill:` instead (`focus:<t>=click` repro).
        if !FIELD_CLICK.get() && view.isKindOfClass(objc2_app_kit::NSTextField::class()) && unsafe { msg_send![&*view, isEditable] } {
            return Err(format!("refused: clicking an editable {name} would focus it; use fill:<target>=<text>"));
        }
        // SAFETY: walking up a live view hierarchy on the main thread.
        v = unsafe { view.superview() };
    }
    let class = hit.class().name().to_string_lossy().into_owned();
    let control = hit.isKindOfClass(NSControl::class());
    let ts = NSProcessInfo::processInfo().systemUptime();
    let ev = |ty, dt: f64| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            ty,
            loc,
            NSEventModifierFlags::empty(),
            ts + dt,
            w.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
        .ok_or("NSEvent creation failed")
    };
    let (down, up) = (ev(NSEventType::LeftMouseDown, 0.0)?, ev(NSEventType::LeftMouseUp, 0.05)?);
    let via = if control {
        app().postEvent_atStart(&up, false);
        hit.mouseDown(&down);
        "control mouseDown (tracking)"
    } else {
        hit.mouseDown(&down);
        hit.mouseUp(&up);
        "view mouseDown/mouseUp"
    };
    Ok(format!("hit {class} via {via}"))
}

/// `context:<target>=<item>` — performs an item of the context menu a right-click at the target
/// would show (`Host::context_menu_at`: the same items, built but never shown — no tracking).
fn context(t: &Targets, spec: &str) -> StepResult {
    let (target, item) = spec.rsplit_once('=').ok_or("expected <target>=<item>")?;
    let f = resolve(t, target)?;
    let p = f.host_point.ok_or("context: needs a main-window target")?;
    let menu = t.host.context_menu_at(p).ok_or_else(|| format!("{}: no context menu", f.desc))?;
    let (m, i) = find_item(&menu, &[item])?;
    let it = m.itemAtIndex(i).ok_or("item vanished")?;
    if !it.isEnabled() {
        return Err(format!("'{item}' is disabled"));
    }
    m.performActionForItemAtIndex(i);
    Ok(format!("{} → performed '{item}' of [{}]", f.desc, titles(&menu)))
}

/// `choose:<target>=<item>` — selects an item of the NSPopUpButton at the target and sends the
/// control's action, as a selection in its menu does (the menu itself is never opened).
fn choose(t: &Targets, spec: &str) -> StepResult {
    let (target, item) = spec.rsplit_once('=').ok_or("expected <target>=<item>")?;
    let f = resolve(t, target)?;
    let hit = f.window.contentView().and_then(|c| c.hitTest(f.loc)).ok_or_else(|| format!("{}: nothing hit", f.desc))?;
    let pb = (&*hit as &AnyObject)
        .downcast_ref::<NSPopUpButton>()
        .ok_or_else(|| format!("{}: {} is not a pop-up button", f.desc, hit.class().name().to_string_lossy()))?;
    let title = NSString::from_str(item);
    if pb.indexOfItemWithTitle(&title) < 0 {
        let menu = pb.menu().ok_or("pop-up without a menu")?;
        return Err(format!("{} → no item '{item}' in [{}]", f.desc, titles(&menu)));
    }
    pb.selectItemWithTitle(&title);
    // SAFETY: the control's own action and target.
    unsafe { pb.sendAction_to(pb.action(), pb.target().as_deref()) };
    Ok(format!("{} → selected '{item}' + sendAction", f.desc))
}

/// `fill:<target>=<text>` — sets an editable NSTextField's text the way typing ends up there
/// (`stringValue` + the delegate's `controlTextDidChange:`, which drives the ember-ui binding)
/// without making it first responder (focusing a field in the hidden window would make the
/// input-source indicator key and activate the app).
fn fill(t: &Targets, spec: &str) -> StepResult {
    let (target, text) = spec.split_once('=').ok_or("expected <target>=<text>")?;
    let f = resolve(t, target)?;
    let hit = f.window.contentView().and_then(|c| c.hitTest(f.loc)).ok_or_else(|| format!("{}: nothing hit", f.desc))?;
    let field = (&*hit as &AnyObject)
        .downcast_ref::<objc2_app_kit::NSTextField>()
        .ok_or_else(|| format!("{}: {} is not a text field", f.desc, hit.class().name().to_string_lossy()))?;
    field.setStringValue(&NSString::from_str(text));
    // SAFETY: AppKit notification-name constant; the delegate receives what typing would send.
    let note = unsafe {
        NSNotification::notificationWithName_object(objc2_app_kit::NSControlTextDidChangeNotification, Some(field))
    };
    let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![field, delegate] };
    match delegate {
        Some(d) if responds(&d, sel!(controlTextDidChange:)) => {
            let _: () = unsafe { msg_send![&*d, controlTextDidChange: &*note] };
            Ok(format!("{} → '{text}' via controlTextDidChange:", f.desc))
        }
        _ => Err(format!("{}: the field has no text-change delegate", f.desc)),
    }
}

thread_local! {
    /// App-hidden state saved by `offscreen:on` (the window's own state lives in `qa_park`).
    static OFFSCREEN: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `offscreen:on|off` — NSPopover only presents from a visible window. `on` parks the main window
/// ([`ember_app::qa_park`]: off every display, alpha 0, click-through, never key or main, and
/// never constrained back onto a screen) BEFORE any ordering, unhides the app without activating
/// it and orders the window in at the back; if the window server still shows it on a display the
/// step unparks it at once and fails (guard). `off` orders it out, restores its frame, alpha and
/// mouse handling and re-hides the app. Steps that open popovers run between the two. AppKit
/// constrains a popover onto a real screen whatever its anchor, so while offscreen popover
/// windows are concealed ([`conceal_windows`]).
fn offscreen(t: &Targets, arg: &str) -> StepResult {
    let w = t.window.ns_window();
    match arg {
        "on" => {
            if OFFSCREEN.get().is_some() {
                return Err("already offscreen".into());
            }
            let hidden = app().isHidden();
            ember_app::qa_park::park(w)?;
            OFFSCREEN.set(Some(hidden));
            if hidden {
                app().unhideWithoutActivation();
            }
            w.orderBack(None);
            let num = w.windowNumber();
            if let Some(ws) = ember_app::qa_park::ws_window(num).filter(|ws| ws.on_a_display()) {
                let _ = ember_app::qa_park::unpark(w);
                OFFSCREEN.set(None);
                if hidden {
                    app().hide(None);
                }
                let what = format!("offscreen:on: the main window reached a display ({ws:?}); unparked at once");
                guard_fail(&what);
                return Err(what);
            }
            let f = w.frame();
            Ok(format!(
                "main window parked at ({:.0}, {:.0}), alpha 0, click-through, visible {}, app was hidden {hidden}; {}",
                f.origin.x,
                f.origin.y,
                w.isVisible(),
                ws_state(num)
            ))
        }
        "off" => {
            let hidden = OFFSCREEN.take().ok_or("not offscreen")?;
            ember_app::qa_park::unpark(w)?;
            if hidden {
                app().hide(None);
            }
            Ok(format!("main window ordered out, frame/alpha/mouse restored, app hidden {}", app().isHidden()))
        }
        _ => Err("expected offscreen:on|off".into()),
    }
}

type OrderImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, isize, isize);
type SetAlphaImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, f64);
type AlphaImp = unsafe extern "C-unwind" fn(&AnyObject, Sel) -> f64;
type SetBoolImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, Bool);

type VoidImp = unsafe extern "C-unwind" fn(&AnyObject, Sel);

/// Inherited implementations of one concealed window class.
#[derive(Clone, Copy)]
struct WindowImps {
    order: OrderImp,
    order_regardless: VoidImp,
    set_alpha: SetAlphaImp,
    alpha: AlphaImp,
    set_ignores: SetBoolImp,
}

/// Window classes a QA run keeps invisible to the user, and when: popovers while `offscreen:on`
/// (they would otherwise appear on a real screen), the live overlay panel always (S7 checks its
/// behavior, not its pixels).
const CONCEALED: [&std::ffi::CStr; 2] = [c"_NSPopoverWindow", c"EmberUIOverlayPanel"];

fn concealing(k: usize) -> bool {
    k != 0 || OFFSCREEN.get().is_some()
}

thread_local! {
    static CONCEAL_IMPS: std::cell::Cell<[Option<WindowImps>; 2]> = const { std::cell::Cell::new([None; 2]) };
    /// The alpha the app set on a concealed window (what `alphaValue` reports back to it).
    static WANT_ALPHA: RefCell<std::collections::HashMap<usize, f64>> = RefCell::new(std::collections::HashMap::new());
}

/// Class-level overrides (dev QA runs only) for the [`CONCEALED`] classes: while concealing, such
/// a window orders in click-through at window-server alpha 0 (popovers also parked at
/// (-30000, -29000)) and stays at 0 whatever alpha the app or a show animation sets, while
/// `alphaValue` reports the app's own value back (app logic and `assert-overlay` see the real
/// state). AX lookups, synthesized clicks and `snap-others` work on concealed windows.
fn conceal_windows() {
    fn imps(k: usize) -> WindowImps {
        CONCEAL_IMPS.get()[k].expect("installed before use")
    }
    fn key(this: &AnyObject) -> usize {
        this as *const AnyObject as usize
    }
    /// Before a concealed window orders in: click-through, window-server alpha 0 (the app's alpha
    /// remembered), popovers parked off-screen.
    fn prep<const K: usize>(this: &AnyObject) {
        let i = imps(K);
        // SAFETY: inherited NSWindow implementations on a live window; main thread.
        unsafe {
            let current = (i.alpha)(this, sel!(alphaValue));
            WANT_ALPHA.with(|m| {
                m.borrow_mut().entry(key(this)).or_insert(current);
            });
            (i.set_ignores)(this, sel!(setIgnoresMouseEvents:), Bool::YES);
            (i.set_alpha)(this, sel!(setAlphaValue:), 0.0);
            if K == 0 {
                let w = &*(this as *const AnyObject as *const NSWindow);
                w.setFrameOrigin(NSPoint::new(-30000.0, -29000.0));
            }
        }
    }
    unsafe extern "C-unwind" fn order<const K: usize>(this: &AnyObject, cmd: Sel, place: isize, other: isize) {
        if concealing(K) && place != 0 {
            prep::<K>(this);
        }
        // SAFETY: the inherited implementation with its own arguments.
        unsafe { (imps(K).order)(this, cmd, place, other) }
    }
    unsafe extern "C-unwind" fn order_regardless<const K: usize>(this: &AnyObject, cmd: Sel) {
        if concealing(K) {
            prep::<K>(this);
        }
        // SAFETY: as above.
        unsafe { (imps(K).order_regardless)(this, cmd) }
    }
    unsafe extern "C-unwind" fn set_alpha<const K: usize>(this: &AnyObject, cmd: Sel, alpha: f64) {
        let i = imps(K);
        let alpha = if concealing(K) {
            WANT_ALPHA.with(|m| m.borrow_mut().insert(key(this), alpha));
            0.0
        } else {
            WANT_ALPHA.with(|m| m.borrow_mut().remove(&key(this)));
            alpha
        };
        // SAFETY: as above.
        unsafe { (i.set_alpha)(this, cmd, alpha) }
    }
    unsafe extern "C-unwind" fn alpha<const K: usize>(this: &AnyObject, cmd: Sel) -> f64 {
        let want = if concealing(K) { WANT_ALPHA.with(|m| m.borrow().get(&key(this)).copied()) } else { None };
        // SAFETY: as above.
        want.unwrap_or_else(|| unsafe { (imps(K).alpha)(this, cmd) })
    }
    unsafe extern "C-unwind" fn set_ignores<const K: usize>(this: &AnyObject, cmd: Sel, on: Bool) {
        let on = if concealing(K) { Bool::YES } else { on };
        // SAFETY: as above.
        unsafe { (imps(K).set_ignores)(this, cmd, on) }
    }
    fn install<const K: usize>(cls: &AnyClass) {
        let get = |s: Sel| cls.instance_method(s).expect("NSWindow method").implementation();
        // SAFETY: the IMPs have exactly these signatures (`-[NSWindow orderWindow:relativeTo:]`,
        // `orderFrontRegardless`, `setAlphaValue:`, `alphaValue`, `setIgnoresMouseEvents:`).
        let i = unsafe {
            WindowImps {
                order: std::mem::transmute::<objc2::runtime::Imp, OrderImp>(get(sel!(orderWindow:relativeTo:))),
                order_regardless: std::mem::transmute::<objc2::runtime::Imp, VoidImp>(get(sel!(orderFrontRegardless))),
                set_alpha: std::mem::transmute::<objc2::runtime::Imp, SetAlphaImp>(get(sel!(setAlphaValue:))),
                alpha: std::mem::transmute::<objc2::runtime::Imp, AlphaImp>(get(sel!(alphaValue))),
                set_ignores: std::mem::transmute::<objc2::runtime::Imp, SetBoolImp>(get(sel!(setIgnoresMouseEvents:))),
            }
        };
        let mut all = CONCEAL_IMPS.get();
        all[K] = Some(i);
        CONCEAL_IMPS.set(all);
        let c = cls as *const AnyClass as *mut AnyClass;
        // SAFETY: same-signature replacements that forward to the saved implementations.
        unsafe {
            use objc2::ffi::class_replaceMethod as replace;
            use objc2::runtime::Imp;
            replace(c, sel!(orderWindow:relativeTo:), std::mem::transmute::<OrderImp, Imp>(order::<K>), c"v@:qq".as_ptr());
            replace(c, sel!(orderFrontRegardless), std::mem::transmute::<VoidImp, Imp>(order_regardless::<K>), c"v@:".as_ptr());
            replace(c, sel!(setAlphaValue:), std::mem::transmute::<SetAlphaImp, Imp>(set_alpha::<K>), c"v@:d".as_ptr());
            replace(c, sel!(alphaValue), std::mem::transmute::<AlphaImp, Imp>(alpha::<K>), c"d@:".as_ptr());
            replace(c, sel!(setIgnoresMouseEvents:), std::mem::transmute::<SetBoolImp, Imp>(set_ignores::<K>), c"v@:B".as_ptr());
        }
    }
    let popover = AnyClass::get(CONCEALED[0]).expect("AppKit popover window class");
    install::<0>(popover);
    install::<1>(<ember_ui::appkit::overlay::OverlayPanelView as ClassType>::class());
    debug_assert_eq!(<ember_ui::appkit::overlay::OverlayPanelView as ClassType>::class().name(), CONCEALED[1]);
}

/// `reveal:<target>` — scrolls the main window's scroll view that holds the target (laid out but
/// outside the visible area) so the target sits mid-viewport, the way a wheel scroll would end.
fn reveal(t: &Targets, spec: &str) -> StepResult {
    fn scrollers(v: &NSView, out: &mut Vec<Retained<objc2_app_kit::NSScrollView>>) {
        if v.isHiddenOrHasHiddenAncestor() {
            return;
        }
        if let Some(s) = (v as &AnyObject).downcast_ref::<objc2_app_kit::NSScrollView>() {
            out.push(s.retain());
        }
        for s in v.subviews().iter() {
            scrollers(&s, out);
        }
    }
    let f = resolve(t, spec)?;
    let content = f.window.contentView().ok_or("no content view")?;
    let mut all = Vec::new();
    scrollers(&content, &mut all);
    // The innermost scroll view whose document contains the target.
    let sv = all
        .into_iter()
        .rev()
        .find(|sv| {
            let r = sv.convertRect_toView(sv.bounds(), None);
            let doc = sv.documentView();
            f.loc.x >= r.origin.x
                && f.loc.x <= r.origin.x + r.size.width
                && doc.is_some_and(|d| {
                    let p = d.convertPoint_fromView(f.loc, None);
                    let b = d.bounds();
                    p.y >= b.origin.y && p.y <= b.origin.y + b.size.height
                })
        })
        .ok_or_else(|| format!("{}: no scroll view holds it", f.desc))?;
    let doc = sv.documentView().ok_or("no document view")?;
    let clip = sv.contentView();
    let p = doc.convertPoint_fromView(f.loc, None);
    let (vis, dh) = (clip.bounds().size.height, doc.bounds().size.height);
    let y = (p.y - vis / 2.0).clamp(0.0, (dh - vis).max(0.0));
    clip.scrollToPoint(NSPoint::new(clip.bounds().origin.x, y));
    sv.reflectScrolledClipView(&clip);
    Ok(format!("{} → scrolled to y {y:.0} of {dh:.0}", f.desc))
}

thread_local! {
    /// `focus:<t>=click` lets `click_in` reach an editable text field (repro only).
    static FIELD_CLICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `focus:<target>[=<opts>]` — makes an editable NSTextField first responder of its (non-key)
/// window: `makeFirstResponder:`, guard-clean on the candidate (no key window, no activation;
/// runs LiveQA2/x3, x4) — for steps that need the field editor (`key:esc`, `key:return`).
/// Options (`+`-joined), repro only: `click` — through a synthesized click (the control's
/// mouseDown tracking) instead; `noautofill` — first opts the field out of AutoFill
/// (`contentType` nil, `automaticTextCompletionEnabled` NO) to tell the AutoFill completion list
/// (SafariPlatformSupport `SPRoundedWindow`) apart from other focus effects.
fn focus(t: &Targets, spec: &str) -> StepResult {
    let (target, opts) = spec.split_once('=').unwrap_or((spec, ""));
    let opts: Vec<&str> = opts.split('+').filter(|o| !o.is_empty()).collect();
    let f = resolve(t, target)?;
    let hit = f.window.contentView().and_then(|c| c.hitTest(f.loc)).ok_or_else(|| format!("{}: nothing hit", f.desc))?;
    let field = (&*hit as &AnyObject)
        .downcast_ref::<objc2_app_kit::NSTextField>()
        .ok_or_else(|| format!("{}: {} is not a text field", f.desc, hit.class().name().to_string_lossy()))?;
    if opts.contains(&"noautofill") {
        // SAFETY: NSTextField setters (macOS 11+ / 10.15+) with a nil / BOOL argument.
        unsafe {
            let _: () = msg_send![field, setContentType: None::<&NSString>];
            let _: () = msg_send![field, setAutomaticTextCompletionEnabled: false];
        }
    }
    let how = if opts.contains(&"click") {
        FIELD_CLICK.set(true);
        let r = click_in(&f.window, f.loc);
        FIELD_CLICK.set(false);
        r?
    } else {
        format!("makeFirstResponder {}", f.window.makeFirstResponder(Some(field)))
    };
    let fr = f.window.firstResponder().map(|r| r.class().name().to_string_lossy().into_owned()).unwrap_or_default();
    Ok(format!("{} → {how}, first responder {fr} [{}]", f.desc, opts.join("+")))
}

// ------------------------------------------------------------------------------------ keyboard

/// US key codes (ANSI) and the Russian (ЙЦУКЕН) characters on the same keys.
const KEYS_US: &[(char, u16)] = &[
    ('a', 0), ('s', 1), ('d', 2), ('f', 3), ('h', 4), ('g', 5), ('z', 6), ('x', 7), ('c', 8), ('v', 9), ('b', 11),
    ('q', 12), ('w', 13), ('e', 14), ('r', 15), ('y', 16), ('t', 17), ('1', 18), ('2', 19), ('3', 20), ('4', 21),
    ('6', 22), ('5', 23), ('=', 24), ('9', 25), ('7', 26), ('-', 27), ('8', 28), ('0', 29), (']', 30), ('o', 31),
    ('u', 32), ('[', 33), ('i', 34), ('p', 35), ('l', 37), ('j', 38), ('\'', 39), ('k', 40), (';', 41), ('\\', 42),
    (',', 43), ('/', 44), ('n', 45), ('m', 46), ('.', 47), ('`', 50), (' ', 49),
];
const KEYS_RU: &[(char, u16)] = &[
    ('ф', 0), ('ы', 1), ('в', 2), ('а', 3), ('р', 4), ('п', 5), ('я', 6), ('ч', 7), ('с', 8), ('м', 9), ('и', 11),
    ('й', 12), ('ц', 13), ('у', 14), ('к', 15), ('н', 16), ('е', 17), ('ъ', 30), ('щ', 31), ('г', 32), ('х', 33),
    ('ш', 34), ('з', 35), ('д', 37), ('о', 38), ('э', 39), ('л', 40), ('ж', 41), ('б', 43), ('т', 45), ('ь', 46),
    ('ю', 47), ('ё', 50),
];

/// `cmd+shift+r`, `cmd+к`, `esc`, `return`, `tab`, `space`, `delete`, `up`/`down`/`left`/`right`.
fn parse_chord(s: &str) -> Result<(NSEventModifierFlags, String, u16), String> {
    let parts: Vec<&str> = match s.strip_suffix("++") {
        Some(head) => {
            let mut v: Vec<&str> = head.split('+').collect();
            v.push("+");
            v
        }
        None => s.split('+').collect(),
    };
    let (key, mods) = parts.split_last().ok_or("empty chord")?;
    let mut flags = NSEventModifierFlags::empty();
    for m in mods {
        flags |= match m.to_lowercase().as_str() {
            "cmd" | "command" => NSEventModifierFlags::Command,
            "shift" => NSEventModifierFlags::Shift,
            "alt" | "opt" | "option" => NSEventModifierFlags::Option,
            "ctrl" | "control" => NSEventModifierFlags::Control,
            other => return Err(format!("unknown modifier {other}")),
        };
    }
    let named = |c: u32| char::from_u32(c).unwrap().to_string();
    let (chars, code) = match key.to_lowercase().as_str() {
        "esc" | "escape" => (named(0x1b), 53),
        "return" | "enter" => (named(0x0d), 36),
        "tab" => (named(0x09), 48),
        "space" => (" ".into(), 49),
        "delete" | "backspace" => (named(0x7f), 51),
        "left" => (named(0xF702), 123),
        "right" => (named(0xF703), 124),
        "down" => (named(0xF701), 125),
        "up" => (named(0xF700), 126),
        k => {
            let mut it = k.chars();
            let (Some(c), None) = (it.next(), it.next()) else { return Err(format!("unknown key {k}")) };
            let code = KEYS_US.iter().chain(KEYS_RU).find(|(x, _)| *x == c).map(|(_, code)| *code).ok_or(format!("no key code for {c}"))?;
            let c = if flags.contains(NSEventModifierFlags::Shift) { c.to_uppercase().collect() } else { c.to_string() };
            (c, code)
        }
    };
    Ok((flags, chars, code))
}

/// Synthesized keyDown/keyUp (key code + characters, e.g. `cmd+к` = the R key on the Russian
/// layout) dispatched synchronously through `NSApp.sendEvent:` — the entry point AppKit uses for
/// every key event: local key monitors (ember-ui shortcuts, the shell's ⌘⌫/↑/↓), then key
/// equivalents (main menu). A hidden app has no key window and ember-ui shortcuts only fire in the
/// key window, so for the dispatch the main window reports `isKeyWindow` = YES (instance
/// subclass, restored right after). Real key-window routing itself stays a manual check.
fn key(t: &Targets, chord: &str) -> StepResult {
    let (flags, chars, code) = parse_chord(chord)?;
    let w = t.window.ns_window();
    let real_key = w.isKeyWindow();
    let ts = NSProcessInfo::processInfo().systemUptime();
    let s = NSString::from_str(&chars);
    let mut events = Vec::new();
    for (ty, dt) in [(NSEventType::KeyDown, 0.0), (NSEventType::KeyUp, 0.02)] {
        events.push(
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                ty,
                NSPoint::ZERO,
                flags,
                ts + dt,
                w.windowNumber(),
                None,
                &s,
                &s,
                false,
                code,
            )
            .ok_or("NSEvent creation failed")?,
        );
    }
    // Plain keys while a text field edits go where a key window sends them: the field editor.
    if let Some(fr) = w.firstResponder().filter(|r| r.isKindOfClass(NSText::class()))
        && !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control)
    {
        fr.keyDown(&events[0]);
        return Ok(format!("{chord} (key code {code}) → field editor keyDown ({})", fr.class().name().to_string_lossy()));
    }
    if !real_key {
        force_key(w, true);
    }
    for ev in &events {
        app().sendEvent(ev);
    }
    if !real_key {
        force_key(w, false);
    }
    Ok(format!(
        "{chord} (chars {chars:?}, key code {code}) via NSApp.sendEvent{}",
        if real_key { "" } else { ", main window forced key" }
    ))
}

thread_local! {
    static KEY_ORIG: std::cell::Cell<Option<&'static AnyClass>> = const { std::cell::Cell::new(None) };
}

/// Makes `w` report `isKeyWindow` = YES (`on`) by switching it to a runtime subclass of its own
/// class, and back (`!on`).
fn force_key(w: &NSWindow, on: bool) {
    let obj: &AnyObject = w.as_ref();
    if !on {
        if let Some(orig) = KEY_ORIG.take() {
            // SAFETY: back to the class the instance was created with.
            unsafe { AnyObject::set_class(obj, orig) };
        }
        return;
    }
    extern "C-unwind" fn yes(_this: &AnyObject, _cmd: Sel) -> Bool {
        Bool::YES
    }
    let orig = obj.class();
    let name = std::ffi::CString::new(format!("EmberQAKey_{}", orig.name().to_string_lossy())).expect("class name");
    let sub = AnyClass::get(&name).unwrap_or_else(|| {
        let mut b = ClassBuilder::new(&name, orig).expect("QA key-window subclass");
        // SAFETY: `isKeyWindow` returns BOOL and takes no arguments.
        unsafe { b.add_method(sel!(isKeyWindow), yes as extern "C-unwind" fn(_, _) -> _) };
        b.register()
    });
    KEY_ORIG.set(Some(orig));
    // SAFETY: the subclass adds no ivars, only overrides `isKeyWindow`.
    unsafe { AnyObject::set_class(obj, sub) };
}

/// `insertText:` into the main window's first responder (a field editor while a text field
/// edits); `set-text` selects all first.
fn type_text(t: &Targets, text: &str, replace: bool) -> StepResult {
    let w = t.window.ns_window();
    let fr = w.firstResponder().ok_or("no first responder")?;
    let class = fr.class().name().to_string_lossy().into_owned();
    if !fr.isKindOfClass(NSText::class()) {
        return Err(format!("first responder is {class}, not an editing text field"));
    }
    let s = NSString::from_str(text);
    unsafe {
        if replace {
            let _: () = msg_send![&*fr, selectAll: None::<&AnyObject>];
        }
        let _: () = msg_send![&*fr, insertText: &*s];
    }
    Ok(format!("typed into {class}"))
}

// ------------------------------------------------------------------------------------ menus

fn titles(menu: &NSMenu) -> String {
    menu.itemArray()
        .iter()
        .map(|i| if i.isSeparatorItem() { "---".to_string() } else { i.title().to_string() })
        .collect::<Vec<_>>()
        .join("|")
}

fn find_item(menu: &NSMenu, path: &[&str]) -> Result<(Retained<NSMenu>, isize), String> {
    let (first, rest) = path.split_first().ok_or("empty menu path")?;
    menu.update();
    for (i, it) in menu.itemArray().iter().enumerate() {
        let sub = it.submenu();
        let title = it.title().to_string();
        let matches = text_matches(first, &title) || sub.as_ref().is_some_and(|s| text_matches(first, &s.title().to_string()));
        if !matches {
            continue;
        }
        if rest.is_empty() {
            return Ok((menu.retain(), i as isize));
        }
        if let Some(sub) = sub {
            return find_item(&sub, rest);
        }
    }
    Err(format!("no item '{first}' in [{}]", titles(menu)))
}

fn root_menu(t: &Targets, root: &str) -> Result<Retained<NSMenu>, String> {
    match root {
        "status" => (t.status_menu)().ok_or_else(|| "no status menu".to_string()),
        "main" => app().mainMenu().ok_or_else(|| "no main menu".to_string()),
        r => Err(format!("unknown menu root {r} (status|main)")),
    }
}

fn menu(t: &Targets, arg: &str) -> StepResult {
    let (root, rest) = arg.split_once('/').ok_or("expected status/<title> or main/<menu>/<title>")?;
    let menu = root_menu(t, root)?;
    let parts: Vec<&str> = rest.split('/').collect();
    let (m, i) = find_item(&menu, &parts)?;
    let it = m.itemAtIndex(i).ok_or("item vanished")?;
    if !it.isEnabled() {
        return Err(format!("'{}' is disabled", it.title()));
    }
    let title = it.title().to_string();
    m.performActionForItemAtIndex(i);
    Ok(format!("performed '{title}'"))
}

fn assert_menu(t: &Targets, arg: &str) -> StepResult {
    let (root, want) = arg.split_once('=').ok_or("expected <root>=<titles>")?;
    let menu = root_menu(t, root)?;
    let got = titles(&menu);
    if text_matches(want, &got) { Ok(got) } else { Err(format!("menu is [{got}]")) }
}

// ------------------------------------------------------------------------------------ model

fn select(t: &Targets, n: &str) -> StepResult {
    let n: usize = n.parse().map_err(|_| "select:<n>")?;
    let m = t.ctx.model.meetings().into_iter().nth(n).ok_or(format!("no meeting {n}"))?;
    t.ctx.model.selected_meeting_id.set(Some(m.id.clone()));
    t.ctx.model.route.set(AppRoute::Meetings);
    Ok(format!("selected {} '{}'", m.id, m.title))
}

fn assert_state(t: &Targets, want: &str) -> StepResult {
    let m = &t.ctx.model;
    let status = m.engine_status();
    let processing = !m.processing_ids().is_empty();
    let got = match (status, processing) {
        (RecordingStatus::Recording | RecordingStatus::Starting, _) => "recording",
        (RecordingStatus::Paused, _) => "paused",
        (_, true) => "processing",
        _ => "idle",
    };
    let detail = format!("{got} (engine {status:?}, elapsed {:.1} s, processing {:?})", m.elapsed(), m.processing_ids());
    if got == want { Ok(detail) } else { Err(detail) }
}

fn assert_meeting(t: &Targets, arg: &str) -> StepResult {
    let (which, wants) = arg.split_once('=').ok_or("expected latest=<transcript|summary>")?;
    let m = &t.ctx.model;
    let meeting = match which {
        "latest" => m.meetings().into_iter().next(),
        "selected" => m.selected_meeting_id.get().and_then(|id| m.meeting(&id)),
        id => m.meeting(id),
    }
    .ok_or("no such meeting")?;
    let transcript = m.transcript(&meeting.id).len();
    let summary = m.summary(&meeting.id).map(|s| s.markdown.len());
    let detail = format!("'{}': {transcript} transcript segment(s), summary {summary:?} chars", meeting.title);
    for w in wants.split(',') {
        let ok = match w {
            "transcript" => transcript > 0,
            "summary" => summary.is_some_and(|n| n > 0),
            other => return Err(format!("unknown check {other}")),
        };
        if !ok {
            return Err(format!("missing {w}: {detail}"));
        }
    }
    Ok(detail)
}

fn assert_export(t: &Targets) -> StepResult {
    let m = &t.ctx.model;
    let meeting = m.meetings().into_iter().next().ok_or("no meetings")?;
    let url = m.exported_summary_url(&meeting).ok_or("no export path")?;
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if !url.starts_with(&home) {
        return Err(format!("export {} is outside the test home", url.display()));
    }
    let len = std::fs::metadata(&url).map_err(|e| format!("{}: {e}", url.display()))?.len();
    if len == 0 {
        return Err(format!("{} is empty", url.display()));
    }
    Ok(format!("{} ({len} bytes)", url.display()))
}

/// `<key>=<value>` or `<key>!=<value>` (Bool prefs compare as `true`/`false`, others as strings).
fn assert_pref(arg: &str) -> StepResult {
    let (key, want) = arg.split_once('=').ok_or("expected <key>=<value>")?;
    let (key, negate) = match key.strip_suffix('!') {
        Some(k) => (k, true),
        None => (key, false),
    };
    let d = ember_platform::prefs::standard();
    let got = match want {
        "true" | "false" => d.bool(key).map(|b| b.to_string()),
        _ => d.string(key),
    };
    match got {
        Some(g) if (g == want) != negate => Ok(format!("{key} = {g}")),
        None if negate => Ok(format!("{key} unset")),
        other => Err(format!("{key} = {other:?}, want {}{want}", if negate { "≠ " } else { "" })),
    }
}

/// What the window server shows of window `num` (the truth behind QA concealment): on screen and
/// its composited alpha.
fn ws_state(num: isize) -> String {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *mut NSArray<NSDictionary<NSString, AnyObject>>;
    }
    const INCLUDING_WINDOW: u32 = 1 << 3;
    // SAFETY: Create-rule CFArray of CFDictionary, toll-free bridged; ownership taken once.
    let list = unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(INCLUDING_WINDOW, num as u32)) };
    let Some(d) = list.and_then(|l| l.firstObject()) else { return "ws: not found".into() };
    let get = |k: &str| d.objectForKey(&NSString::from_str(k)).map(|v| {
        // SAFETY: CFNumber/CFBoolean values respond to `description`.
        let s: Retained<NSString> = unsafe { msg_send![&*v, description] };
        s.to_string()
    });
    format!("ws onscreen={} alpha={}", get("kCGWindowIsOnscreen").unwrap_or("0".into()), get("kCGWindowAlpha").unwrap_or("?".into()))
}

fn assert_overlay(t: &Targets, want: &str) -> StepResult {
    let state = t.overlay.with_panel(|p| {
        let w = p.ns_panel();
        (w.isVisible(), w.alphaValue(), w.frame(), ws_state(w.windowNumber()))
    });
    let hidden_app = app().isHidden();
    let (shown, detail) = match state {
        None => (false, "never mounted".to_string()),
        Some((vis, alpha, f, ws)) => (
            vis && alpha > 0.0,
            format!(
                "visible={vis} alpha={alpha:.2} frame=({:.0},{:.0} {:.0}×{:.0}) app hidden={hidden_app}; {ws}",
                f.origin.x, f.origin.y, f.size.width, f.size.height
            ),
        ),
    };
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayIsAsleep(display: u32) -> u32;
    }
    // SAFETY: plain CoreGraphics queries.
    if unsafe { CGDisplayIsAsleep(CGMainDisplayID()) } != 0 {
        // AppKit window fades (`animator().alphaValue`) are display-link driven: they never
        // advance while the display sleeps, so the overlay's shown/hidden state is unobservable.
        return Err(format!("main display asleep — overlay fade frozen, state not observable: {detail}"));
    }
    match (want, shown) {
        ("shown", true) | ("hidden", false) => Ok(detail),
        _ => Err(detail),
    }
}

// ------------------------------------------------------------------------------------ geometry

fn assert_hit(t: &Targets, spec: &str) -> StepResult {
    let f = resolve(t, spec)?;
    let p = f.host_point.ok_or("assert-hit needs a main-window target")?;
    let content = t.window.ns_window().contentView().ok_or("no content view")?;
    let hit = content.hitTest(f.loc).ok_or_else(|| format!("{}: NSView hitTest → nil", f.desc))?;
    let host = t.host.ns_view();
    if !hit.isDescendantOf(&host) {
        return Err(format!("{}: covered by {}", f.desc, hit.class().name().to_string_lossy()));
    }
    match t.host.hit_target_at(p) {
        Some(kind) => Ok(format!("{} → {kind} ({})", f.desc, hit.class().name().to_string_lossy())),
        None => Err(format!("{} → nothing interactive ({})", f.desc, hit.class().name().to_string_lossy())),
    }
}

fn size_eq(a: NSSize, b: NSSize) -> bool {
    (a.width - b.width).abs() < 0.5 && (a.height - b.height).abs() < 0.5
}

/// The host view fills the window content and the rendered root fills the host view.
fn root_check(t: &Targets) -> Result<String, String> {
    let w = t.window.ns_window();
    let content = w.contentRectForFrameRect(w.frame()).size;
    let host = t.host.ns_view();
    let hb = host.bounds().size;
    let root = t.host.root_frame().ok_or("no rendered tree")?;
    let rs = NSSize::new(root.size.width, root.size.height);
    let detail = format!(
        "window content {:.1}×{:.1}, host {:.1}×{:.1}, root {:.1}×{:.1} at ({:.1}, {:.1})",
        content.width, content.height, hb.width, hb.height, rs.width, rs.height, root.origin.x, root.origin.y
    );
    if size_eq(content, hb) && size_eq(hb, rs) && root.origin.x.abs() < 0.5 && root.origin.y.abs() < 0.5 {
        Ok(detail)
    } else {
        Err(detail)
    }
}

fn assert_root(t: &Targets) -> StepResult {
    root_check(t)
}

/// Running layer animations under `view` (`animationKeys`), skipping layers of views that animate
/// by design (spinners, web content, scrollers) and of `skip` (comma-separated class substrings).
fn animations(view: &NSView, skip: &str) -> Vec<String> {
    let mut skips: Vec<&str> = vec!["ProgressIndicator", "WK", "Scroller"];
    skips.extend(skip.split(',').filter(|s| !s.is_empty()));
    let mut out = Vec::new();
    let layer: Option<Retained<AnyObject>> = unsafe { msg_send![view, layer] };
    if let Some(l) = layer {
        walk_layers(&l, &skips, 0, &mut out);
    }
    out
}

fn walk_layers(l: &AnyObject, skips: &[&str], depth: usize, out: &mut Vec<String>) {
    if depth > 64 {
        return;
    }
    let delegate: *mut AnyObject = unsafe { msg_send![l, delegate] };
    if !delegate.is_null() {
        // SAFETY: a layer's delegate outlives the layer (AppKit backing layers / ember-ui views).
        let name = unsafe { &*delegate }.class().name().to_string_lossy().into_owned();
        if skips.iter().any(|s| name.contains(s)) {
            return;
        }
    }
    let keys: Option<Retained<NSArray<NSString>>> = unsafe { msg_send![l, animationKeys] };
    // Swift-parity repeat-forever loops are intended: the sidebar logo `haloPulse` (1.8 s), the
    // summary sparkle `softPulse` (1.5 s) and the «Открыть в Sage» `SageGlowButton` conic glow
    // (3 s). Any other running animation (stray implicit frame animations, unexpected loops) is
    // reported.
    let keys: Vec<Retained<NSString>> = keys
        .map(|ks| ks.to_vec())
        .unwrap_or_default()
        .into_iter()
        .filter(|k| {
            let a: Option<Retained<AnyObject>> = unsafe { msg_send![l, animationForKey: &**k] };
            a.is_some_and(|a| {
                let repeat: f32 = unsafe { msg_send![&*a, repeatCount] };
                let dur: f64 = unsafe { msg_send![&*a, duration] };
                let pulse = !repeat.is_finite() && [1.8, 1.5, 3.0].iter().any(|p| (dur - p).abs() < 0.01);
                !pulse
            })
        })
        .collect();
    if !keys.is_empty() {
        let f: NSRect = unsafe { msg_send![l, frame] };
        // key:AnimationClass duration (from → to) per running animation.
        let k: Vec<String> = keys
            .iter()
            .map(|k| {
                let a: Option<Retained<AnyObject>> = unsafe { msg_send![l, animationForKey: &**k] };
                let Some(a) = a else { return k.to_string() };
                let dur: f64 = unsafe { msg_send![&*a, duration] };
                let desc = |sel: &str| -> String {
                    let v: Option<Retained<AnyObject>> = match sel {
                        "from" if responds(&a, sel!(fromValue)) => unsafe { msg_send![&*a, fromValue] },
                        "to" if responds(&a, sel!(toValue)) => unsafe { msg_send![&*a, toValue] },
                        _ => None,
                    };
                    v.map(|v| {
                        let d: Retained<NSString> = unsafe { msg_send![&*v, description] };
                        d.to_string().replace('\n', " ")
                    })
                    .unwrap_or_else(|| "nil".into())
                };
                format!("{k}:{} {dur:.2}s ({} → {})", a.class().name().to_string_lossy(), desc("from"), desc("to"))
            })
            .collect();
        let owner = if delegate.is_null() {
            "-".to_string()
        } else {
            // SAFETY: as above.
            unsafe { &*delegate }.class().name().to_string_lossy().into_owned()
        };
        out.push(format!(
            "{} [delegate {owner}] ({:.0},{:.0} {:.0}×{:.0}) animating [{}]",
            l.class().name().to_string_lossy(),
            f.origin.x,
            f.origin.y,
            f.size.width,
            f.size.height,
            k.join(", ")
        ));
    }
    let subs: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![l, sublayers] };
    if let Some(subs) = subs {
        for s in subs.iter() {
            walk_layers(&s, skips, depth + 1, out);
        }
    }
}

/// `resize:<w>,<h>[,<steps>]` — a live resize of the window content to w×h: the AppKit live-resize
/// bracket (`viewWillStartLiveResize`/`viewDidEndLiveResize` on every view) around `steps`
/// frame changes one run-loop turn (1/60 s) apart, top-left corner fixed like a corner drag.
/// After every frame change: no layer animations and the root fills the window.
fn resize(t: &Rc<Targets>, arg: &str, done: DoneFn) {
    let nums: Vec<f64> = arg.split(',').filter_map(|s| s.trim().parse().ok()).collect();
    let (tw, th, steps) = match nums.as_slice() {
        [w, h] => (*w, *h, 30usize),
        [w, h, n] => (*w, *h, (*n as usize).max(1)),
        _ => return done(Err("expected resize:<w>,<h>[,<steps>]".into())),
    };
    let w = t.window.ns_window();
    let f0 = w.frame();
    let c0 = w.contentRectForFrameRect(f0).size;
    let (dw, dh) = (f0.size.width - c0.width, f0.size.height - c0.height);
    live_resize(w, true);
    let state = Rc::new(ResizeState { t: t.clone(), f0, from: c0, to: NSSize::new(tw, th), dw, dh, steps, violations: RefCell::new(Vec::new()), done: RefCell::new(Some(done)) });
    resize_tick(state, 1);
}

struct ResizeState {
    t: Rc<Targets>,
    f0: NSRect,
    from: NSSize,
    to: NSSize,
    dw: f64,
    dh: f64,
    steps: usize,
    violations: RefCell<Vec<String>>,
    done: RefCell<Option<DoneFn>>,
}

fn live_resize(w: &NSWindow, start: bool) {
    fn each(v: &NSView, start: bool) {
        if start { v.viewWillStartLiveResize() } else { v.viewDidEndLiveResize() }
        for s in v.subviews().iter() {
            each(&s, start);
        }
    }
    if let Some(cv) = w.contentView() {
        each(&cv, start);
    }
}

fn resize_tick(s: Rc<ResizeState>, k: usize) {
    let t0 = Instant::now();
    let w = s.t.window.ns_window();
    let f = k as f64 / s.steps as f64;
    let cw = (s.from.width + (s.to.width - s.from.width) * f).round();
    let ch = (s.from.height + (s.to.height - s.from.height) * f).round();
    let (fw, fh) = (cw + s.dw, ch + s.dh);
    let top = s.f0.origin.y + s.f0.size.height;
    w.setFrame_display(NSRect::new(NSPoint::new(s.f0.origin.x, top - fh), NSSize::new(fw, fh)), true);
    if let Some(cv) = w.contentView() {
        for a in animations(&cv, "") {
            s.violations.borrow_mut().push(format!("step {k} ({cw}×{ch}): {a}"));
        }
    }
    if let Err(e) = root_check(&s.t) {
        s.violations.borrow_mut().push(format!("step {k} ({cw}×{ch}): {e}"));
    }
    add_self_time(t0.elapsed());
    if k < s.steps {
        defer(1.0 / 60.0, move || resize_tick(s.clone(), k + 1));
        return;
    }
    live_resize(w, false);
    if let Some(cv) = w.contentView() {
        for a in animations(&cv, "") {
            s.violations.borrow_mut().push(format!("after end: {a}"));
        }
    }
    let final_size = w.contentRectForFrameRect(w.frame()).size;
    let v = s.violations.borrow();
    let r = if v.is_empty() {
        Ok(format!("{} steps {:.0}×{:.0} → {:.0}×{:.0}, clean", s.steps, s.from.width, s.from.height, final_size.width, final_size.height))
    } else {
        let mut list: Vec<String> = v.iter().take(8).cloned().collect();
        if v.len() > 8 {
            list.push(format!("… {} more", v.len() - 8));
        }
        Err(list.join(" | "))
    };
    drop(v);
    if let Some(d) = s.done.borrow_mut().take() {
        d(r);
    }
}

// ------------------------------------------------------------------------------------ sampling

/// `watch-text:<n>:<target>` — n samples one second apart of the matching text; passes when it
/// changed between (almost) every pair of samples (≤ 1 repeat tolerated for timer phase jitter).
fn watch_text(t: &Rc<Targets>, arg: &str, done: DoneFn) {
    let Some((n, target)) = arg.split_once(':').and_then(|(n, t)| Some((n.parse::<usize>().ok()?.max(2), t.to_string()))) else {
        return done(Err("expected watch-text:<n>:<target>".into()));
    };
    let Spec { text, n: idx, .. } = parse_target(&target);
    let sample = {
        let t = t.clone();
        move || {
            let all: Vec<String> = t.host.texts().into_iter().filter(|(s, _)| text_matches(&text, s)).map(|(s, _)| s).collect();
            pick(&all, idx).cloned()
        }
    };
    sample_loop(n, 1.0, Rc::new(sample), Rc::new(RefCell::new(Vec::new())), RefCell::new(Some(done)).into(), 1);
}

/// `watch-pixels:<n>:<x>,<y>,<w>,<h>` (window points, top-left; negative x/y count from the
/// right/bottom edge) or `watch-pixels:<n>:<target>&<w>x<h>` (a w×h region centred on a main-window
/// target, re-resolved per sample) — n renders 0.5 s apart; passes when the pixels changed between
/// (almost) every pair (equalizer, spinners: the live UI keeps updating).
fn watch_pixels(t: &Rc<Targets>, arg: &str, done: DoneFn) {
    enum Region {
        Fixed(f64, f64, f64, f64),
        Around(String, f64, f64),
    }
    let parsed = arg.split_once(':').and_then(|(n, r)| {
        let n = n.parse::<usize>().ok()?.max(2);
        if let Some((target, size)) = r.rsplit_once('&') {
            let (w, h) = size.split_once('x')?;
            return Some((n, Region::Around(target.to_string(), w.parse().ok()?, h.parse().ok()?)));
        }
        let v: Vec<f64> = r.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        (v.len() == 4).then(|| (n, Region::Fixed(v[0], v[1], v[2], v[3])))
    });
    let Some((n, region)) = parsed else {
        return done(Err("expected watch-pixels:<n>:<x>,<y>,<w>,<h> or <n>:<target>&<w>x<h>".into()));
    };
    let sample = {
        let t = t.clone();
        move || {
            let view = t.host.ns_view();
            let b = view.bounds().size;
            let rect = match &region {
                Region::Fixed(x, y, w, h) => {
                    let ox = if *x < 0.0 { b.width + x } else { *x };
                    let oy = if *y < 0.0 { b.height + y } else { *y };
                    NSRect::new(NSPoint::new(ox, oy), NSSize::new(*w, *h))
                }
                Region::Around(target, w, h) => {
                    let p = resolve(&t, target).ok()?.host_point?;
                    NSRect::new(NSPoint::new(p.x - w / 2.0, p.y - h / 2.0), NSSize::new(*w, *h))
                }
            };
            let rep = view.bitmapImageRepForCachingDisplayInRect(rect)?;
            view.cacheDisplayInRect_toBitmapImageRep(rect, &rep);
            let data = rep.TIFFRepresentation()?;
            let mut hasher = DefaultHasher::new();
            data.to_vec().hash(&mut hasher);
            Some(format!("{:016x}", hasher.finish()))
        }
    };
    sample_loop(n, 0.5, Rc::new(sample), Rc::new(RefCell::new(Vec::new())), RefCell::new(Some(done)).into(), 1);
}

type Done = Rc<RefCell<Option<DoneFn>>>;

fn sample_loop(n: usize, every: f64, sample: Rc<dyn Fn() -> Option<String>>, values: Rc<RefCell<Vec<Option<String>>>>, done: Done, k: usize) {
    let t0 = Instant::now();
    values.borrow_mut().push(sample());
    add_self_time(t0.elapsed());
    if k < n {
        defer(every, move || sample_loop(n, every, sample.clone(), values.clone(), done.clone(), k + 1));
        return;
    }
    let v = values.borrow();
    let missing = v.iter().filter(|x| x.is_none()).count();
    let changes = v.windows(2).filter(|p| p[0] != p[1]).count();
    let shown: Vec<String> = v.iter().map(|x| x.clone().unwrap_or_else(|| "∅".into())).collect();
    let detail = format!("{changes}/{} changes: {}", n - 1, shown.join(" "));
    let r = if missing == 0 && changes + 1 >= n - 1 { Ok(detail) } else { Err(detail) };
    if let Some(d) = done.borrow_mut().take() {
        d(r);
    }
}

// ------------------------------------------------------------------------------------ heartbeat

/// Main-thread latency probe: a 100 ms timer; a gap > 250 ms between two fires (minus time spent
/// in QA steps themselves) is a main-thread stall. Each stall carries the main thread's CPU time
/// across the gap (high: our own work; low: blocked — WindowServer / IPC / a lock), and a
/// watchdog thread runs `sample <pid> 2` while a gap of more than [`SAMPLE_MS`] is still open
/// (at most [`MAX_SAMPLES`] per run), so the stall record names the stack it was stuck in.
struct Beat {
    _timer: Timer,
    last: Instant,
    /// Main-thread CPU time (µs) at `last`.
    last_cpu_us: u64,
    self_time: Duration,
    max_ms: f64,
    /// Longest gap since the last recorded step (`gap_ms` of the step record).
    step_max_ms: f64,
    beats: usize,
    stalls: Vec<String>,
    watch: std::sync::Arc<BeatWatch>,
}

impl Drop for Beat {
    fn drop(&mut self) {
        self.watch.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

const STALL_MS: f64 = 250.0;
/// An open gap this long gets a `sample` of the process.
const SAMPLE_MS: u64 = 300;
const MAX_SAMPLES: usize = 5;

/// State the main thread shares with the stall watchdog.
struct BeatWatch {
    base: Instant,
    /// Nanoseconds after `base` of the last beat.
    last_ns: std::sync::atomic::AtomicU64,
    /// Beat number of the gap already sampled (one `sample` per open gap).
    beat: std::sync::atomic::AtomicU64,
    sampled_beat: std::sync::atomic::AtomicU64,
    samples: std::sync::atomic::AtomicUsize,
    /// Sample report of the gap still open (taken by the beat that closes it).
    report: std::sync::Mutex<Option<PathBuf>>,
    stop: std::sync::atomic::AtomicBool,
}

impl BeatWatch {
    fn mark(&self, now: Instant, beat: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        self.last_ns.store(now.duration_since(self.base).as_nanos() as u64, Relaxed);
        self.beat.store(beat, Relaxed);
    }

    /// Every 50 ms: an open gap past [`SAMPLE_MS`] (not yet sampled) → `sample <pid> 2` next to
    /// the results file.
    fn run(self: std::sync::Arc<Self>, dir: PathBuf) {
        use std::sync::atomic::Ordering::Relaxed;
        while !self.stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            let open = (self.base.elapsed().as_nanos() as u64).saturating_sub(self.last_ns.load(Relaxed));
            let beat = self.beat.load(Relaxed);
            if open < SAMPLE_MS * 1_000_000 || self.sampled_beat.load(Relaxed) == beat || self.samples.load(Relaxed) >= MAX_SAMPLES {
                continue;
            }
            self.sampled_beat.store(beat, Relaxed);
            self.samples.fetch_add(1, Relaxed);
            let path = dir.join(format!("stall-sample-{:.3}.txt", unix_now()));
            let child = std::process::Command::new("/usr/bin/sample")
                .args([std::process::id().to_string().as_str(), "2", "-file"])
                .arg(&path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(mut child) = child {
                *self.report.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
                std::thread::spawn(move || child.wait());
            }
        }
    }
}

/// CPU time (user + system, µs) the main thread used so far (`thread_info(THREAD_BASIC_INFO)`).
fn main_thread_cpu_us(port: u32) -> u64 {
    unsafe extern "C" {
        fn thread_info(thread: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    }
    const THREAD_BASIC_INFO: i32 = 3;
    // `thread_basic_info`: user_time {s, µs}, system_time {s, µs}, cpu_usage, policy, run_state,
    // flags, suspend_count, sleep_time.
    let mut info = [0i32; 10];
    let mut count = info.len() as u32;
    // SAFETY: `info` holds THREAD_BASIC_INFO_COUNT integers; `port` names a live thread.
    if unsafe { thread_info(port, THREAD_BASIC_INFO, info.as_mut_ptr(), &mut count) } != 0 {
        return 0;
    }
    let us = |s: i32, u: i32| s as u64 * 1_000_000 + u as u64;
    us(info[0], info[1]) + us(info[2], info[3])
}

thread_local! {
    /// The main thread's mach port (`mach_thread_self`, taken once: each call adds a right).
    static MAIN_PORT: u32 = {
        unsafe extern "C" {
            fn mach_thread_self() -> u32;
        }
        // SAFETY: plain mach call on the current (main) thread.
        unsafe { mach_thread_self() }
    };
}

pub fn add_self_time(d: Duration) {
    BEAT.with(|b| {
        if let Ok(mut b) = b.try_borrow_mut()
            && let Some(b) = b.as_mut()
        {
            b.self_time += d;
        }
    });
}

fn beat_tick() {
    let step = QA.with(|q| q.borrow().current.clone());
    let cpu = MAIN_PORT.with(|p| main_thread_cpu_us(*p));
    BEAT.with(|b| {
        let Ok(mut b) = b.try_borrow_mut() else { return };
        let Some(b) = b.as_mut() else { return };
        let now = Instant::now();
        let gap = now.duration_since(b.last).saturating_sub(b.self_time);
        let cpu_ms = cpu.saturating_sub(b.last_cpu_us) as f64 / 1000.0;
        b.self_time = Duration::ZERO;
        b.last = now;
        b.last_cpu_us = cpu;
        b.beats += 1;
        b.watch.mark(now, b.beats as u64);
        let sample = b.watch.report.lock().unwrap_or_else(|e| e.into_inner()).take();
        let ms = gap.as_secs_f64() * 1000.0;
        b.max_ms = b.max_ms.max(ms);
        b.step_max_ms = b.step_max_ms.max(ms);
        if ms > STALL_MS {
            // Our own work keeps the main thread on a CPU; a blocked one (WindowServer, IPC, a
            // lock) barely uses any.
            let kind = if cpu_ms >= ms * 0.5 { "busy: own work" } else { "blocked: low CPU" };
            let mut msg = format!("{ms:.0} ms gap ending at {:.3} during '{step}' (main-thread CPU {cpu_ms:.0} ms, {kind})", unix_now());
            if let Some(p) = sample {
                msg.push_str(&format!("; sample {}", p.display()));
            }
            log(&format!("qa: heartbeat stall: {msg}"));
            b.stalls.push(msg);
        }
    });
}

fn heartbeat(arg: &str) -> StepResult {
    match arg {
        "" | "start" => {
            let timer = Timer::repeating(0.1, beat_tick);
            let now = Instant::now();
            let watch = std::sync::Arc::new(BeatWatch {
                base: now,
                last_ns: Default::default(),
                beat: Default::default(),
                sampled_beat: u64::MAX.into(),
                samples: Default::default(),
                report: Default::default(),
                stop: Default::default(),
            });
            let dir = QA.with(|q| q.borrow().results.as_ref().and_then(|p| p.parent().map(PathBuf::from))).unwrap_or_else(crate::dev::snap_dir);
            let w = watch.clone();
            std::thread::Builder::new()
                .name("qa-stall-watch".into())
                .spawn(move || w.run(dir))
                .map_err(|e| format!("stall watchdog: {e}"))?;
            BEAT.with(|b| {
                *b.borrow_mut() = Some(Beat {
                    _timer: timer,
                    last: now,
                    last_cpu_us: MAIN_PORT.with(|p| main_thread_cpu_us(*p)),
                    self_time: Duration::ZERO,
                    max_ms: 0.0,
                    step_max_ms: 0.0,
                    beats: 0,
                    stalls: Vec::new(),
                    watch,
                })
            });
            Ok(format!("heartbeat every 100 ms; stalls > {SAMPLE_MS} ms still open get `sample <pid> 2` (≤ {MAX_SAMPLES})"))
        }
        "check" | "stop" => {
            let summary = BEAT.with(|b| {
                let mut b = b.borrow_mut();
                let r = b.as_mut().map(|b| {
                    let r = (b.beats, b.max_ms, std::mem::take(&mut b.stalls));
                    b.max_ms = 0.0;
                    b.beats = 0;
                    r
                });
                if arg == "stop" {
                    *b = None;
                }
                r
            });
            let (beats, max, stalls) = summary.ok_or_else(|| "heartbeat not running".to_string())?;
            let detail = format!("{beats} beats, max gap {max:.0} ms");
            if stalls.is_empty() { Ok(detail) } else { Err(format!("{detail}; stalls: {}", stalls.join("; "))) }
        }
        other => Err(format!("unknown heartbeat:{other}")),
    }
}

// ------------------------------------------------------------------------------------ dump

/// `dump:<name>` → `<snap dir>/<name>.txt`: every main-window text with its frame and what a
/// click there reaches, plus the strings of the other windows' accessibility trees.
fn dump(t: &Targets, name: &str) -> StepResult {
    let mut out = String::new();
    let w = t.window.ns_window();
    let cs = w.contentRectForFrameRect(w.frame()).size;
    out.push_str(&format!("main window content {:.0}×{:.0}, route {:?}\n", cs.width, cs.height, t.ctx.model.route.get()));
    for (s, r) in t.host.texts() {
        let c = Point::new(r.origin.x + r.size.width / 2.0, r.origin.y + r.size.height / 2.0);
        let hit = t.host.hit_target_at(c).unwrap_or_else(|| "-".into());
        out.push_str(&format!("{:7.1} {:7.1} {:6.1}×{:<6.1} [{hit}] {s:?}\n", r.origin.x, r.origin.y, r.size.width, r.size.height));
    }
    for ow in other_windows(t) {
        let f = ow.frame();
        out.push_str(&format!(
            "\nwindow {} ({:.0},{:.0} {:.0}×{:.0}) visible={} alpha={:.2} ignoresMouse={}; {}\n",
            ow.class().name().to_string_lossy(),
            f.origin.x,
            f.origin.y,
            f.size.width,
            f.size.height,
            ow.isVisible(),
            ow.alphaValue(),
            ow.ignoresMouseEvents(),
            ws_state(ow.windowNumber())
        ));
        if let Some(cv) = ow.contentView() {
            ax_walk(&cv, 0, &mut |_, strings| {
                for s in strings {
                    out.push_str(&format!("  {s:?}\n"));
                }
            });
        }
    }
    if let Some(menu) = (t.status_menu)() {
        out.push_str(&format!("\nstatus menu: {}\n", titles(&menu)));
    }
    let dir = crate::dev::snap_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}.txt"));
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

/// `snap-others:<name>` → `<snap dir>/<name>_<i>.png` per other window (popover, overlay panel):
/// `cacheDisplayInRect:` of its content view, which works while the app is hidden.
fn snap_others(t: &Targets, name: &str) -> StepResult {
    let dir = crate::dev::snap_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut written = Vec::new();
    for (i, w) in other_windows(t).iter().enumerate() {
        let Some(view) = w.contentView() else { continue };
        let bounds = view.bounds();
        let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(bounds) else { continue };
        view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        // SAFETY: empty properties dictionary of the documented type.
        let Some(data) = (unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }) else {
            continue;
        };
        let path = dir.join(format!("{name}_{i}.png"));
        std::fs::write(&path, data.to_vec()).map_err(|e| e.to_string())?;
        written.push(format!("{} ({})", path.display(), w.class().name().to_string_lossy()));
    }
    if written.is_empty() { Err("no other window to snapshot".into()) } else { Ok(written.join(", ")) }
}

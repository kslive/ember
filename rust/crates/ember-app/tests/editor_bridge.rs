//! In-process `WKWebView` bridge test for the summary editor (specs/03 §2): loads the real
//! Sage bundle from `rust/resources/editor`, waits for `ready`, checks `sageSetDoc` + epoch,
//! edits via JS (`sageInsertText`) → `doc` message → model text → 0.8 s save, the epoch guard
//! (a `doc` of an older generation is dropped), and `sageFlushDoc` (`flush: true` → immediate
//! save). Runs on the real main thread (harness = false); the web view is never put in a window.

#![allow(unused_imports)]

#[allow(dead_code)]
#[path = "../src/ui/meeting/editor_model.rs"]
mod editor_model;
#[allow(dead_code)]
#[path = "../src/ui/meeting/web_editor.rs"]
mod web_editor;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use editor_model::SummaryEditorModel;
use web_editor::{theme_json, EditorCoordinator, EditorParent};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSRunLoop};
use serde_json::Value;

fn pump_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if done() {
            return true;
        }
        // SAFETY: main-thread run loop pump.
        unsafe {
            NSRunLoop::currentRunLoop()
                .runMode_beforeDate(NSDefaultRunLoopMode, &NSDate::dateWithTimeIntervalSinceNow(0.02));
        }
    }
    done()
}

fn pump(d: Duration) {
    pump_until(d, || false);
}

fn eval(c: &EditorCoordinator, js: &str) -> Option<Value> {
    let out: Rc<RefCell<Option<Result<Value, String>>>> = Rc::default();
    let o = out.clone();
    c.web.evaluate_js(js, Some(Box::new(move |r| *o.borrow_mut() = Some(r))));
    pump_until(Duration::from_secs(5), || out.borrow().is_some());
    out.borrow_mut().take().and_then(Result::ok)
}

fn check(name: &str, ok: bool, failures: &mut Vec<String>) {
    println!("{} {name}", if ok { "ok  " } else { "FAIL" });
    if !ok {
        failures.push(name.to_string());
    }
}

fn main() {
    // Never touch the Ember RS defaults domain from tests.
    // SAFETY: single-threaded at this point, before any prefs access.
    unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.Meeting-tests") };
    let mtm = MainThreadMarker::new().expect("main thread");
    let _app = NSApplication::sharedApplication(mtm);
    let mut failures = Vec::new();

    let editor = SummaryEditorModel::new();
    let saves: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    let s = saves.clone();
    editor.set_on_save(move |id, md| s.borrow_mut().push((id.to_string(), md.to_string())));
    editor.open("m1", "# Hello", None);
    check("open: begin_switch raised epoch to 1", editor.controller().epoch() == 1, &mut failures);

    let ready = Rc::new(Cell::new(false));
    let links: Rc<RefCell<Vec<String>>> = Rc::default();
    let (r, l) = (ready.clone(), links.clone());
    let make_start = Instant::now();
    let coord = EditorCoordinator::make(
        editor.clone(),
        EditorParent {
            theme_json: theme_json(true),
            on_open_link: Rc::new(move |h| l.borrow_mut().push(h.to_string())),
            on_ready: Rc::new(move || r.set(true)),
        },
    );

    println!("     EditorCoordinator::make (WKWebView create + config + loadFileURL) on main: {:.1} ms", make_start.elapsed().as_secs_f64() * 1000.0);
    let got_ready = pump_until(Duration::from_secs(20), || ready.get());
    check("ready message received (on_ready called)", got_ready, &mut failures);
    check("controller marked ready", editor.controller().is_ready(), &mut failures);
    check("ready → setDoc pushed epoch 2", editor.controller().last_pushed_epoch() == 2, &mut failures);
    pump(Duration::from_millis(200));

    let doc = eval(&coord, "window.sageGetDoc && window.sageGetDoc()");
    check(
        "sageGetDoc returns pushed text + epoch",
        doc.as_ref().is_some_and(|d| d["text"] == "# Hello" && d["epoch"] == 2),
        &mut failures,
    );
    let accent = eval(&coord, "document.documentElement.style.getPropertyValue('--ac').trim()");
    let base = u32::from_str_radix(ember_core::AccentPreset::current().base, 16).unwrap();
    let expected_ac = format!("rgba({},{},{},1.000)", base >> 16, (base >> 8) & 0xFF, base & 0xFF);
    println!("     --ac on documentElement: {accent:?}");
    check(
        "sageSetTheme applied --ac",
        accent.as_ref().and_then(Value::as_str) == Some(expected_ac.as_str()),
        &mut failures,
    );

    // Edit via JS → debounced doc message (250 ms) → model text → 800 ms save.
    eval(&coord, "window.sageInsertText(' world')");
    let applied = pump_until(Duration::from_secs(3), || editor.text().contains("world"));
    check("JS edit → doc message applied to model text", applied, &mut failures);
    check("echo suppressed (js_text == text)", editor.controller().js_text() == editor.text(), &mut failures);
    check("no save before the 0.8 s debounce", saves.borrow().is_empty(), &mut failures);
    let saved = pump_until(Duration::from_secs(3), || !saves.borrow().is_empty());
    check(
        "0.8 s debounce saved (m1, edited text)",
        saved && saves.borrow()[0].0 == "m1" && saves.borrow()[0].1.contains("world"),
        &mut failures,
    );
    check("ever_edited set", editor.ever_edited(), &mut failures);

    // Epoch guard: a newer generation (meeting switch) drops the JS tail of the old document.
    let before = editor.text();
    editor.controller().begin_switch();
    eval(&coord, "window.sageInsertText(' stale')");
    pump(Duration::from_millis(1500));
    check("stale-epoch doc dropped", editor.text() == before, &mut failures);

    // setDoc with a new epoch is accepted again.
    editor.controller().set_doc("Second doc");
    let e = editor.controller().epoch();
    pump(Duration::from_millis(300));
    let doc = eval(&coord, "window.sageGetDoc()");
    check(
        "setDoc → JS doc/epoch updated",
        doc.as_ref().is_some_and(|d| d["text"] == "Second doc" && d["epoch"] == e),
        &mut failures,
    );

    // flush: sageFlushDoc posts {flush:true} → applied + saved immediately.
    let n = saves.borrow().len();
    eval(&coord, "window.sageInsertText('!')");
    eval(&coord, "window.sageFlushDoc()");
    let flushed = pump_until(Duration::from_millis(200), || saves.borrow().len() > n);
    check(
        "sageFlushDoc → immediate save (< 0.2 s)",
        flushed && saves.borrow().last().is_some_and(|s| s.1.contains("Second doc") && s.1.contains('!')),
        &mut failures,
    );

    // openLink is forwarded verbatim (filtering is the view's job).
    coord.did_receive(&serde_json::json!({"type": "openLink", "href": "https://example.com"}));
    check("openLink forwarded", links.borrow().as_slice() == ["https://example.com"], &mut failures);

    drop(coord);
    if failures.is_empty() {
        println!("editor_bridge: all checks passed");
    } else {
        eprintln!("editor_bridge: {} failed: {failures:?}", failures.len());
        std::process::exit(1);
    }
}

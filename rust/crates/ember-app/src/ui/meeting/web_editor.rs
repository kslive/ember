//! `SummaryWebEditor.swift`: the Swift → JS command bridge (`SummaryEditorController`), the
//! pure `doc` decision (`EditorDocAction`), the editor theme JSON and the `WKWebView` host with
//! its `sage` message coordinator. The Sage editor bundle (`rust/resources/editor`) is loaded
//! verbatim. The epoch machinery is ported as a unit (specs/03 §2.6) — do not simplify it.
//!
//! Self-contained (only external crates + `super::editor_model`) so the in-process bridge test
//! (`tests/editor_bridge.rs`) can include it with `#[path]`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use ember_core::AccentPreset;
use ember_ui::appkit::webview::{js_string, WebViewConfig, WebViewController};
use ember_ui::geometry::Proposal;
use ember_ui::prelude::*;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use serde_json::Value;

use super::editor_model::SummaryEditorModel;

/// Controller of the web editor: the Swift → JS command bridge. Ported from Sage (the JS bundle
/// is reused verbatim, so the `window.sage*` API names stay).
#[derive(Default)]
pub struct SummaryEditorController {
    web_view: RefCell<Weak<WebViewController>>,
    ready: Cell<bool>,
    js_text: RefCell<String>,
    /// Document generation: grows on set_doc/begin_switch; `doc` messages carrying an older
    /// generation are dropped (anti-overwrite).
    epoch: Cell<i64>,
    /// Epoch of the LAST real push into the webview (set_doc) — JS `currentEpoch` equals this.
    last_pushed_epoch: Cell<i64>,
}

impl SummaryEditorController {
    pub fn new() -> SummaryEditorController {
        SummaryEditorController::default()
    }

    /// The webview finished its cold start and displays the document.
    pub fn is_ready(&self) -> bool {
        self.ready.get()
    }

    pub fn epoch(&self) -> i64 {
        self.epoch.get()
    }

    pub fn last_pushed_epoch(&self) -> i64 {
        self.last_pushed_epoch.get()
    }

    pub fn js_text(&self) -> String {
        self.js_text.borrow().clone()
    }

    pub(crate) fn set_web_view(&self, web: &Rc<WebViewController>) {
        *self.web_view.borrow_mut() = Rc::downgrade(web);
    }

    pub(crate) fn mark_ready(&self) {
        self.ready.set(true);
    }

    fn run(&self, js: &str) {
        let Some(web) = self.web_view.borrow().upgrade() else { return };
        if !self.ready.get() {
            return;
        }
        web.evaluate_js(js, None);
    }

    pub fn set_doc(&self, text: &str) {
        self.epoch.set(self.epoch.get() + 1);
        self.last_pushed_epoch.set(self.epoch.get());
        *self.js_text.borrow_mut() = text.to_string();
        self.run(&format!("window.sageSetDoc({}, {})", js_string(text), self.epoch.get()));
    }

    /// Pulls the live JS buffer (bypassing the JS debounce). The answer is accepted ONLY if its
    /// epoch matches the last push. Completion gets `None` when not ready or rejected.
    pub fn fetch_doc(self: &Rc<Self>, done: impl FnOnce(Option<String>) + 'static) {
        let web = self.web_view.borrow().upgrade();
        let Some(web) = web.filter(|_| self.ready.get()) else {
            done(None);
            return;
        };
        let me = Rc::downgrade(self);
        web.evaluate_js(
            "window.sageGetDoc && window.sageGetDoc()",
            Some(Box::new(move |res| {
                let last = me.upgrade().map(|c| c.last_pushed_epoch.get()).unwrap_or(-1);
                done(Self::accept_fetched(res.ok().as_ref(), last));
            })),
        );
    }

    /// Pure validation of a sageGetDoc answer.
    pub fn accept_fetched(res: Option<&Value>, last_pushed_epoch: i64) -> Option<String> {
        let dict = res?.as_object()?;
        let text = dict.get("text")?.as_str()?;
        let epoch = dict.get("epoch")?.as_i64()?;
        (epoch == last_pushed_epoch).then(|| text.to_string())
    }

    /// Swift adopted text the webview ALREADY displays — suppress the echo push.
    pub fn note_web_text_adopted(&self, text: &str) {
        *self.js_text.borrow_mut() = text.to_string();
    }

    /// Raise the generation immediately when switching meetings so tail messages of the previous
    /// document are dropped before the new one loads.
    pub fn begin_switch(&self) {
        self.epoch.set(self.epoch.get() + 1);
    }

    pub fn set_theme(&self, json: &str) {
        self.run(&format!("window.sageSetTheme({})", js_string(json)));
    }

    /// Immediately send the JS document (bypassing its debounce).
    pub fn flush_doc(&self) {
        self.run("window.sageFlushDoc()");
    }

    pub fn focus(&self) {
        self.run("window.sageFocus()");
    }
}

/// Pure decision for an incoming `doc` message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorDocAction {
    Ignore,
    Apply { text: String, flush: bool },
}

/// Accept the edit ONLY when its generation matches the current one.
pub fn doc_action(incoming_epoch: Option<i64>, current_epoch: i64, text: Option<&str>, flush: bool) -> EditorDocAction {
    match (incoming_epoch, text) {
        (Some(e), Some(t)) if e == current_epoch => EditorDocAction::Apply { text: t.to_string(), flush },
        _ => EditorDocAction::Ignore,
    }
}

/// The 11 CSS vars of the editor bundle, resolved from Ember tokens for the given appearance +
/// current accent. Key order = Swift `JSONSerialization` of a dictionary is unspecified; the
/// JS side only iterates keys, so a stable sorted order is used.
pub fn theme_json(is_dark: bool) -> String {
    theme_json_for(is_dark, AccentPreset::current())
}

pub fn theme_json_for(is_dark: bool, accent: AccentPreset) -> String {
    fn rgba(hex: &str, alpha: f64) -> String {
        let v = u64::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
        format!("rgba({},{},{},{:.3})", (v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF, alpha)
    }
    let a = accent.base;
    let vars: [(&str, String); 11] = if is_dark {
        [
            ("--bg", rgba("0E0E10", 1.0)),
            ("--bg1", rgba("161618", 1.0)),
            ("--bg2", rgba("1C1C1F", 1.0)),
            ("--bg3", rgba("232326", 1.0)),
            ("--bd", "rgba(255,255,255,0.07)".into()),
            ("--bd2", "rgba(255,255,255,0.13)".into()),
            ("--tx", rgba("F5F5F4", 1.0)),
            ("--tx2", rgba("A1A1A0", 1.0)),
            ("--tx3", rgba("6B6B6A", 1.0)),
            ("--ac", rgba(a, 1.0)),
            ("--acs", rgba(a, 0.13)),
        ]
    } else {
        [
            ("--bg", rgba("FAF9F7", 1.0)),
            ("--bg1", rgba("F0EDE8", 1.0)),
            ("--bg2", rgba("FFFFFF", 1.0)),
            ("--bg3", rgba("F0EDE8", 1.0)),
            ("--bd", "rgba(0,0,0,0.07)".into()),
            ("--bd2", "rgba(0,0,0,0.14)".into()),
            ("--tx", rgba("1C1B1A", 1.0)),
            ("--tx2", rgba("605D58", 1.0)),
            ("--tx3", rgba("908D88", 1.0)),
            ("--ac", rgba(a, 1.0)),
            ("--acs", rgba(a, 0.10)),
        ]
    };
    let map: serde_json::Map<String, Value> = vars.into_iter().map(|(k, v)| (k.to_string(), Value::String(v))).collect();
    Value::Object(map).to_string()
}

/// `Editor/index.html`: app bundle `Contents/Resources/Editor`, else `rust/resources/editor`
/// (unbundled runs).
pub fn editor_index_path() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(macos) = exe.parent()
    {
        candidates.push(macos.join("../Resources/Editor/index.html"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/editor/index.html"));
    candidates.into_iter().find(|p| p.is_file()).and_then(|p| p.canonicalize().ok())
}

/// What the coordinator reads from the current representable (`parent`).
pub struct EditorParent {
    pub theme_json: String,
    pub on_open_link: Rc<dyn Fn(&str)>,
    pub on_ready: Rc<dyn Fn()>,
}

/// `SummaryWebEditorView.Coordinator` (+ the `WKWebView` it delegates for).
pub struct EditorCoordinator {
    pub web: Rc<WebViewController>,
    parent: RefCell<EditorParent>,
    editor: Rc<SummaryEditorModel>,
    last_theme: RefCell<Option<String>>,
    _fallback: RefCell<Option<Timer>>,
}

impl EditorCoordinator {
    /// `makeNSView`: configuration with the `sage` handler, transparent background, the bundle
    /// loaded with read access to its folder ([`Self::create`] + [`Self::load`] in one go).
    pub fn make(editor: Rc<SummaryEditorModel>, parent: EditorParent) -> Rc<EditorCoordinator> {
        let c = Self::create(editor, parent);
        c.load();
        c
    }

    /// The `WKWebView` with its `sage` handler and navigation delegate, not loaded yet.
    pub fn create(editor: Rc<SummaryEditorModel>, parent: EditorParent) -> Rc<EditorCoordinator> {
        Rc::new_cyclic(|weak: &Weak<EditorCoordinator>| {
            let w = weak.clone();
            let web = Rc::new(WebViewController::new(WebViewConfig::default(), move |_name, body| {
                if let Some(c) = w.upgrade() {
                    c.did_receive(&body);
                }
            }));
            let w = weak.clone();
            web.on_did_finish(move || {
                if let Some(c) = w.upgrade() {
                    c.did_finish();
                }
            });
            editor.controller().set_web_view(&web);
            EditorCoordinator {
                web,
                parent: RefCell::new(parent),
                editor,
                last_theme: RefCell::new(None),
                _fallback: RefCell::new(None),
            }
        })
    }

    /// `loadFileURL(index.html, allowingReadAccessTo: <Editor dir>)`.
    pub fn load(&self) {
        if let Some(index) = editor_index_path()
            && let Some(dir) = index.parent()
        {
            self.web.load_file_url(&index, dir);
        }
    }

    /// `updateNSView`: re-point `parent`; once ready push a changed document and theme.
    pub fn update(&self, parent: EditorParent) {
        *self.parent.borrow_mut() = parent;
        let controller = self.editor.controller();
        if !controller.is_ready() {
            return;
        }
        let text = self.editor.text();
        if text != controller.js_text() {
            controller.set_doc(&text);
        }
        let theme = self.parent.borrow().theme_json.clone();
        if self.last_theme.borrow().as_deref() != Some(theme.as_str()) {
            *self.last_theme.borrow_mut() = Some(theme.clone());
            controller.set_theme(&theme);
        }
    }

    /// `userContentController(_:didReceive:)`.
    pub fn did_receive(&self, body: &Value) {
        let Some(ty) = body.get("type").and_then(Value::as_str) else { return };
        let controller = self.editor.controller();
        match ty {
            "ready" => {
                controller.mark_ready();
                controller.set_doc(&self.editor.text());
                let theme = self.parent.borrow().theme_json.clone();
                controller.set_theme(&theme);
                *self.last_theme.borrow_mut() = Some(theme);
                let on_ready = self.parent.borrow().on_ready.clone();
                on_ready();
            }
            "doc" => {
                // Swift `as? Int`: an integral NSNumber.
                let epoch = body.get("epoch").and_then(Value::as_i64);
                let flush = body.get("flush").and_then(Value::as_bool) == Some(true);
                let text = body.get("text").and_then(Value::as_str);
                if let EditorDocAction::Apply { text, flush } = doc_action(epoch, controller.epoch(), text, flush) {
                    controller.note_web_text_adopted(&text);
                    if self.editor.text() != text {
                        self.editor.set_text(text);
                    }
                    if flush {
                        self.editor.flush_now();
                    }
                }
            }
            "openLink" => {
                if let Some(href) = body.get("href").and_then(Value::as_str) {
                    let f = self.parent.borrow().on_open_link.clone();
                    f(href);
                }
            }
            _ => {}
        }
    }

    /// `webView(_:didFinish:)`: fallback readiness 0.4 s later (does NOT call `on_ready`).
    fn did_finish(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        let timer = Timer::once(0.4, move || {
            let Some(c) = w.upgrade() else { return };
            let controller = c.editor.controller();
            if controller.is_ready() {
                return;
            }
            controller.mark_ready();
            controller.set_doc(&c.editor.text());
            let theme = c.parent.borrow().theme_json.clone();
            controller.set_theme(&theme);
        });
        *self._fallback.borrow_mut() = Some(timer);
    }

    /// The web view inside a fresh per-mount container (see [`EditorHostSpec`]).
    pub fn host(&self) -> View {
        NativeView::new(Rc::new(EditorHostSpec { web: Some(Retained::into_super(self.web.ns_view().retain())) }))
    }
}

/// Hosts the shared `WKWebView` in a per-mount plain container view. The engine removes an
/// unmounted native view from its superview after mounting the new one; with the web view
/// reused across meeting switches, removing the OLD container (not the web view itself) keeps
/// the web view where the new mount put it.
///
/// The container is mounted from the pane's FIRST render, empty until the web view is loaded
/// (`web: None`): the native view exists in the tree from the start, so content stacked above it
/// (the skeleton and its repeating shimmer) is laid into its plane once instead of being moved to
/// a new plane mid-animation when the editor arrives.
struct EditorHostSpec {
    web: Option<Retained<NSView>>,
}

impl EditorHostSpec {
    /// The not-yet-loaded placeholder: the same native kind, no web view.
    fn empty() -> View {
        NativeView::new(Rc::new(EditorHostSpec { web: None }))
    }

    fn adopt(&self, container: &NSView) {
        let Some(web) = &self.web else { return };
        // SAFETY: plain view-hierarchy queries/mutations on the main thread.
        let here = unsafe { web.superview() }.is_some_and(|s| std::ptr::eq(&*s, container));
        if !here {
            web.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
            web.setFrame(container.bounds());
            container.addSubview(web);
        }
    }
}

impl NativeSpec for EditorHostSpec {
    fn kind(&self) -> &'static str {
        "ember.summary-editor"
    }
    fn make(&self, _cx: &NativeCx) -> Retained<NSView> {
        let container = NSView::new(MainThreadMarker::new().expect("main thread"));
        container.setAutoresizesSubviews(true);
        self.adopt(&container);
        container
    }
    fn update(&self, view: &NSView, _cx: &NativeCx) {
        self.adopt(view);
    }
    /// Fills the proposal (NSViewRepresentable without intrinsic size); 10 pt when unspecified.
    fn size_that_fits(&self, p: Proposal, _env: &Env) -> Size {
        Size::new(p.width.filter(|w| w.is_finite()).unwrap_or(10.0), p.height.filter(|h| h.is_finite()).unwrap_or(10.0))
    }
}

/// The app-wide editor web view, shared by every mounted summary pane (one at a time in the
/// app). Swift re-creates the `WKWebView` per meeting open (the container is `.id(meetingId)`);
/// here it is created once when a summary pane first appears and REUSED across meeting switches
/// (Swift's own warm path: `setDoc` with a new epoch after `beginSwitch`), then released one
/// run-loop turn after the last pane disappears — so, like Swift, the editor exists only while a
/// meeting summary is shown. Creation runs off the render path and is split over two run-loop
/// turns (create, then `loadFileURL`) so the frame showing the skeleton commits first.
#[derive(Default)]
struct EditorPool {
    owner: Option<Weak<SummaryEditorModel>>,
    coordinator: Option<Rc<EditorCoordinator>>,
    loaded: bool,
    /// Latest `parent` seen while the coordinator does not exist yet.
    pending_parent: Option<EditorParent>,
    mounts: usize,
    create: Option<Timer>,
    release: Option<Timer>,
}

thread_local! {
    static POOL: RefCell<EditorPool> = RefCell::new(EditorPool::default());
}

/// One mounted summary pane (kept in its view scope).
struct EditorMount;

impl EditorMount {
    fn new() -> EditorMount {
        POOL.with(|p| {
            let mut p = p.borrow_mut();
            p.mounts += 1;
            p.release = None;
        });
        EditorMount
    }
}

impl Drop for EditorMount {
    fn drop(&mut self) {
        POOL.with(|p| {
            let mut p = p.borrow_mut();
            p.mounts = p.mounts.saturating_sub(1);
            if p.mounts == 0 {
                p.release = Some(Timer::once(0.0, || {
                    let dropped = POOL.with(|p| {
                        let mut p = p.borrow_mut();
                        if p.mounts > 0 {
                            return None;
                        }
                        p.create = None;
                        p.pending_parent = None;
                        p.loaded = false;
                        p.coordinator.take()
                    });
                    drop(dropped);
                }));
            }
        });
    }
}

/// Runs the next creation step (create the web view, then load the bundle) one run-loop turn
/// from now, each in its own turn.
fn schedule_creation_step(editor: Rc<SummaryEditorModel>) {
    let timer = Timer::once(0.0, move || {
        let step = POOL.with(|p| {
            let mut p = p.borrow_mut();
            if p.mounts == 0 {
                return None;
            }
            match &p.coordinator {
                None => p.pending_parent.take().map(Err),
                Some(c) if !p.loaded => Some(Ok(c.clone())),
                Some(_) => None,
            }
        });
        match step {
            Some(Err(parent)) => {
                let c = EditorCoordinator::create(editor.clone(), parent);
                POOL.with(|p| p.borrow_mut().coordinator = Some(c));
                schedule_creation_step(editor.clone());
            }
            Some(Ok(c)) => {
                c.load();
                POOL.with(|p| p.borrow_mut().loaded = true);
                invalidate();
            }
            None => {}
        }
    });
    POOL.with(|p| p.borrow_mut().create = Some(timer));
}

/// `SummaryWebEditorView(text: $editor.text, themeJSON:, controller:, onOpenLink:, onFlushDoc:,
/// onReady:)`. The shared web view is shown once loaded; until then an empty host container (the
/// editor is hidden behind the skeleton until `ready` + the 550 ms settle window anyway).
pub fn summary_web_editor(editor: Rc<SummaryEditorModel>, parent: EditorParent) -> View {
    stateful(move |scope| {
        let _mount: Rc<EditorMount> = scope.retained(EditorMount::new);
        let parent = EditorParent {
            theme_json: parent.theme_json.clone(),
            on_open_link: parent.on_open_link.clone(),
            on_ready: parent.on_ready.clone(),
        };
        let (ready, stale) = POOL.with(|p| {
            let mut p = p.borrow_mut();
            let same_owner = p.owner.as_ref().and_then(Weak::upgrade).is_some_and(|o| Rc::ptr_eq(&o, &editor));
            let stale = if same_owner {
                None
            } else {
                p.owner = Some(Rc::downgrade(&editor));
                p.loaded = false;
                p.create = None;
                p.coordinator.take()
            };
            ((p.loaded).then(|| p.coordinator.clone()).flatten(), stale)
        });
        drop(stale);
        if let Some(c) = ready {
            c.update(parent);
            return c.host();
        }
        let start = POOL.with(|p| {
            let mut p = p.borrow_mut();
            match &p.coordinator {
                Some(c) => {
                    c.update(parent);
                    false
                }
                None => {
                    p.pending_parent = Some(parent);
                    p.create.is_none()
                }
            }
        });
        if start {
            schedule_creation_step(editor.clone());
        }
        EditorHostSpec::empty()
    })
}

#[cfg(test)]
mod tests {
    //! `SummaryEditorTests.swift` (bridge part).
    use super::*;

    #[test]
    fn doc_action_accepts_matching_epoch() {
        assert_eq!(doc_action(Some(3), 3, Some("hi"), false), EditorDocAction::Apply { text: "hi".into(), flush: false });
    }

    #[test]
    fn doc_action_ignores_stale_epoch() {
        assert_eq!(doc_action(Some(2), 3, Some("old tail"), false), EditorDocAction::Ignore);
    }

    #[test]
    fn doc_action_ignores_missing_fields() {
        assert_eq!(doc_action(None, 1, Some("x"), false), EditorDocAction::Ignore);
        assert_eq!(doc_action(Some(1), 1, None, true), EditorDocAction::Ignore);
    }

    #[test]
    fn doc_action_carries_flush() {
        assert_eq!(doc_action(Some(5), 5, Some("t"), true), EditorDocAction::Apply { text: "t".into(), flush: true });
    }

    #[test]
    fn accept_fetched_validates_epoch() {
        let ok = serde_json::json!({"text": "buf", "epoch": 7});
        assert_eq!(SummaryEditorController::accept_fetched(Some(&ok), 7).as_deref(), Some("buf"));
        let stale = serde_json::json!({"text": "buf", "epoch": 6});
        assert_eq!(SummaryEditorController::accept_fetched(Some(&stale), 7), None);
        let no_text = serde_json::json!({"epoch": 7});
        assert_eq!(SummaryEditorController::accept_fetched(Some(&no_text), 7), None);
        assert_eq!(SummaryEditorController::accept_fetched(None, 7), None);
    }

    #[test]
    fn theme_json_has_all_editor_vars() {
        for dark in [true, false] {
            let v: serde_json::Map<String, Value> = serde_json::from_str(&theme_json_for(dark, AccentPreset::EMBER)).unwrap();
            for key in ["--bg", "--bg1", "--bg2", "--bg3", "--bd", "--bd2", "--tx", "--tx2", "--tx3", "--ac", "--acs"] {
                assert!(v.get(key).and_then(Value::as_str).is_some(), "missing {key} (dark={dark})");
            }
        }
        let dark: Value = serde_json::from_str(&theme_json_for(true, AccentPreset::EMBER)).unwrap();
        assert_eq!(dark["--ac"], "rgba(249,115,22,1.000)");
        assert_eq!(dark["--acs"], "rgba(249,115,22,0.130)");
        assert_eq!(dark["--bg3"], "rgba(35,35,38,1.000)");
    }

    #[test]
    fn set_doc_bumps_epoch_without_webview() {
        let c = SummaryEditorController::new();
        c.begin_switch();
        c.set_doc("a");
        assert_eq!((c.epoch(), c.last_pushed_epoch(), c.js_text().as_str()), (2, 2, "a"));
    }
}

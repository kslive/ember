//! `WKWebView` controller as SummaryWebEditor.swift configures it: a user content controller
//! with closure-backed script-message handlers (`sage`), `drawsBackground = false` (KVC, so the
//! page's transparent body shows the Ember surface underneath), `loadFileURL(_:allowingReadAccessTo:)`,
//! `evaluateJavaScript` with a JSON completion and a `didFinish` navigation callback.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_foundation::{
    NSData, NSError, NSObjectNSKeyValueCoding, NSJSONSerialization, NSJSONWritingOptions, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString, NSURL,
};
use objc2_web_kit::{
    WKNavigation, WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKWebView,
    WKWebViewConfiguration,
};

use super::app::mtm;
use crate::env::Env;
use crate::geometry::{Proposal, Size};
use crate::guard::contain;
use crate::native::{NativeCx, NativeSpec, NativeView};
use crate::view::View;

#[derive(Clone, Debug)]
pub struct WebViewConfig {
    /// `userContentController.add(handler, name:)` names; Ember uses `["sage"]`.
    pub message_handlers: Vec<String>,
    /// `false` = `setValue(false, forKey: "drawsBackground")` (Ember).
    pub draws_background: bool,
    /// `WKWebView.isInspectable` (Web Inspector; off in release like Ember).
    pub inspectable: bool,
}

impl Default for WebViewConfig {
    fn default() -> Self {
        WebViewConfig { message_handlers: vec!["sage".into()], draws_background: false, inspectable: false }
    }
}

type MessageFn = Box<dyn Fn(&str, serde_json::Value)>;

struct Callbacks {
    on_message: MessageFn,
    on_did_finish: RefCell<Option<Rc<dyn Fn()>>>,
}

pub struct CoordinatorIvars {
    cb: Rc<Callbacks>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIWebCoordinator"]
    #[ivars = CoordinatorIvars]
    struct Coordinator;

    unsafe impl NSObjectProtocol for Coordinator {}

    unsafe impl WKScriptMessageHandler for Coordinator {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _ucc: &WKUserContentController, message: &WKScriptMessage) {
            contain("WebCoordinator.didReceiveScriptMessage", || {
                // SAFETY: valid message delivered on the main thread.
                let (name, body) = unsafe { (message.name(), message.body()) };
                let value = to_json(&body).unwrap_or(serde_json::Value::Null);
                let cb = self.ivars().cb.clone();
                (cb.on_message)(&name.to_string(), value);
            });
        }
    }

    unsafe impl WKNavigationDelegate for Coordinator {
        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, _wv: &WKWebView, _nav: Option<&WKNavigation>) {
            // Clone the callback out: it may replace itself or reload the page.
            let f = self.ivars().cb.on_did_finish.try_borrow().ok().and_then(|f| f.clone());
            if let Some(f) = f {
                contain("WebCoordinator.didFinishNavigation", || f());
            }
        }
    }
);

/// Converts a Foundation property-list object (what WebKit hands out) to JSON.
fn to_json(obj: &AnyObject) -> Option<serde_json::Value> {
    // SAFETY: NSJSONSerialization accepts any object; validity is checked first.
    let data: Retained<NSData> = unsafe {
        if !NSJSONSerialization::isValidJSONObject(obj) {
            // Top-level strings/numbers/null are fragments.
            if let Ok(s) = obj.downcast_ref::<NSString>().ok_or(()) {
                return Some(serde_json::Value::String(s.to_string()));
            }
            if let Some(n) = obj.downcast_ref::<NSNumber>() {
                let d = n.doubleValue();
                return Some(if d.fract() == 0.0 && d.abs() < 9.0e15 {
                    serde_json::Value::from(d as i64)
                } else {
                    serde_json::Value::from(d)
                });
            }
            return None;
        }
        NSJSONSerialization::dataWithJSONObject_options_error(obj, NSJSONWritingOptions::FragmentsAllowed).ok()?
    };
    serde_json::from_slice(&data.to_vec()).ok()
}

/// JS string literal for `s`, byte-identical to Swift's `jsString` (`JSONSerialization` of
/// `[s]` minus the brackets, which also escapes `/` as `\/`).
pub fn js_string(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string().replace('/', "\\/")
}

pub struct WebViewController {
    web: Retained<WKWebView>,
    coordinator: Retained<Coordinator>,
    handlers: Vec<String>,
}

pub type JsCompletion = Box<dyn FnOnce(Result<serde_json::Value, String>)>;

impl WebViewController {
    pub fn new(cfg: WebViewConfig, on_message: impl Fn(&str, serde_json::Value) + 'static) -> WebViewController {
        let mtm = mtm();
        let cb = Rc::new(Callbacks { on_message: Box::new(on_message), on_did_finish: RefCell::new(None) });
        let coordinator = Coordinator::alloc(mtm).set_ivars(CoordinatorIvars { cb });
        // SAFETY: NSObject's designated initializer.
        let coordinator: Retained<Coordinator> = unsafe { msg_send![super(coordinator), init] };
        // SAFETY: plain WebKit configuration calls on the main thread.
        let web = unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            let ucc = config.userContentController();
            for name in &cfg.message_handlers {
                ucc.addScriptMessageHandler_name(ProtocolObject::from_ref(&*coordinator), &NSString::from_str(name));
            }
            let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0));
            let web = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), rect, &config);
            web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*coordinator)));
            if !cfg.draws_background {
                web.setValue_forKey(Some(&NSNumber::new_bool(false)), &NSString::from_str("drawsBackground"));
            }
            web.setInspectable(cfg.inspectable);
            web
        };
        WebViewController { web, coordinator, handlers: cfg.message_handlers }
    }

    /// `loadFileURL(index, allowingReadAccessTo: dir)`.
    pub fn load_file_url(&self, index: &Path, read_access: &Path) {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&index.to_string_lossy()));
        let dir = NSURL::fileURLWithPath(&NSString::from_str(&read_access.to_string_lossy()));
        // SAFETY: valid file URLs.
        unsafe { self.web.loadFileURL_allowingReadAccessToURL(&url, &dir) };
    }

    /// `evaluateJavaScript(js) { result, error in … }`; the result is converted to JSON
    /// (`undefined` → `Null`), errors to their description.
    pub fn evaluate_js(&self, js: &str, completion: Option<JsCompletion>) {
        let js = NSString::from_str(js);
        let Some(done) = completion else {
            // SAFETY: nil completion is allowed.
            unsafe { self.web.evaluateJavaScript_completionHandler(&js, None) };
            return;
        };
        let done = RefCell::new(Some(done));
        let block = RcBlock::new(move |res: *mut AnyObject, err: *mut NSError| {
            let done = done.borrow_mut().take();
            let Some(done) = done else { return };
            // SAFETY: WebKit passes nil or valid objects.
            let out = match unsafe { (err.as_ref(), res.as_ref()) } {
                (Some(e), _) => Err(e.localizedDescription().to_string()),
                (None, Some(r)) => Ok(to_json(r).unwrap_or(serde_json::Value::Null)),
                (None, None) => Ok(serde_json::Value::Null),
            };
            contain("WebViewController.evaluate_js completion", || done(out));
        });
        // SAFETY: block signature matches `void (^)(id, NSError *)`.
        unsafe { self.web.evaluateJavaScript_completionHandler(&js, Some(&block)) };
    }

    /// `webView(_:didFinish:)`.
    pub fn on_did_finish(&self, f: impl Fn() + 'static) {
        *self.coordinator.ivars().cb.on_did_finish.borrow_mut() = Some(Rc::new(f));
    }

    /// Makes the web view first responder (`sageFocus` needs the view focused first) — only when
    /// its window is already key (focusing in a background window activates the app). Returns
    /// whether focus was applied; callers retry after the window becomes key.
    pub fn focus(&self) -> bool {
        match self.web.window() {
            Some(w) if w.isKeyWindow() => w.makeFirstResponder(Some(&self.web)),
            _ => false,
        }
    }

    pub fn ns_view(&self) -> &WKWebView {
        &self.web
    }
}

impl Drop for WebViewController {
    fn drop(&mut self) {
        // SAFETY: removing handlers we added; breaks the controller → coordinator retain.
        unsafe {
            let ucc = self.web.configuration().userContentController();
            for name in &self.handlers {
                ucc.removeScriptMessageHandlerForName(&NSString::from_str(name));
            }
            self.web.setNavigationDelegate(None);
        }
    }
}

struct WebViewHostSpec {
    web: Retained<WKWebView>,
}

impl NativeSpec for WebViewHostSpec {
    fn kind(&self) -> &'static str {
        "ember.webview"
    }
    fn make(&self, _cx: &NativeCx) -> Retained<objc2_app_kit::NSView> {
        Retained::into_super(self.web.clone())
    }
    fn update(&self, _view: &objc2_app_kit::NSView, _cx: &NativeCx) {}
    /// Fills the proposal (NSViewRepresentable without intrinsic size); 10 pt when unspecified.
    fn size_that_fits(&self, p: Proposal, _env: &Env) -> Size {
        Size::new(p.width.filter(|w| w.is_finite()).unwrap_or(10.0), p.height.filter(|h| h.is_finite()).unwrap_or(10.0))
    }
}

/// Places a controller's web view in the ember-ui tree (`SummaryWebEditor`'s representable).
pub struct WebViewHost;

impl WebViewHost {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(controller: &WebViewController) -> View {
        NativeView::new(Rc::new(WebViewHostSpec { web: controller.web.clone() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_string_escapes_like_json() {
        assert_eq!(js_string("a\"b\n"), "\"a\\\"b\\n\"");
        assert_eq!(js_string("Привет"), "\"Привет\"");
        assert_eq!(js_string("a/b"), "\"a\\/b\"");
    }
}

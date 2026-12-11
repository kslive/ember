//! The updater's view of the process environment (defaults, bundle, notifications,
//! localization, termination). [`SystemHost`] is the real app; tests provide sandboxed hosts
//! so nothing touches the real defaults domain or an installed bundle.

use std::time::SystemTime;

use objc2_foundation::{NSBundle, NSString, NSURL};

pub trait UpdaterHost: Send + Sync + 'static {
    fn bool(&self, key: &str) -> Option<bool>;
    fn set_bool(&self, key: &str, v: bool);
    fn string(&self, key: &str) -> Option<String>;
    fn set_string(&self, key: &str, v: &str);
    /// `object(forKey:) as? Date` — must be a CFDate, not a number.
    fn date(&self, key: &str) -> Option<SystemTime>;
    fn set_date(&self, key: &str, v: SystemTime);
    fn remove(&self, key: &str);
    /// `Bundle.main.bundleURL.resolvingSymlinksInPath().path`.
    fn resolved_bundle_path(&self) -> String;
    /// `CFBundleShortVersionString`, fallback `"1.3.0"`.
    fn current_version(&self) -> String;
    /// `UNUserNotificationCenter` request: title, body, default sound, random id, no trigger.
    fn notify(&self, title: &str, body: &str);
    /// `LocalizedStrings.current(key)`.
    fn localized(&self, key: &str) -> String;
    /// `NSApplication.shared.terminate(nil)`.
    fn terminate(&self);
    /// `UpdateEngine.applyOnQuit` — arms the detached swap helper for this process.
    fn apply_on_quit(&self, staged_app: &str, dest: &str, relaunch: bool) {
        crate::engine::UpdateEngine::apply_on_quit(staged_app, dest, relaunch);
    }
}

/// `NSURL.resolvingSymlinksInPath` (also strips a leading `/private` when the result exists —
/// Foundation behavior the translocation check inherits as-is).
pub fn resolving_symlinks_in_path(path: &str) -> String {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    url.URLByResolvingSymlinksInPath()
        .and_then(|u| u.path())
        .map(|p| p.to_string())
        .unwrap_or_else(|| path.to_string())
}

/// Production host: `ember_platform::prefs` (standard user defaults of the running bundle id),
/// `NSBundle.mainBundle`, `ember_platform::notify`, `ember_core::LocalizedStrings`, AppKit.
pub struct SystemHost;

impl UpdaterHost for SystemHost {
    fn bool(&self, key: &str) -> Option<bool> {
        ember_platform::prefs::bool(key)
    }
    fn set_bool(&self, key: &str, v: bool) {
        ember_platform::prefs::set_bool(key, v)
    }
    fn string(&self, key: &str) -> Option<String> {
        ember_platform::prefs::string(key)
    }
    fn set_string(&self, key: &str, v: &str) {
        ember_platform::prefs::set_string(key, v)
    }
    fn date(&self, key: &str) -> Option<SystemTime> {
        ember_platform::prefs::date(key)
    }
    fn set_date(&self, key: &str, v: SystemTime) {
        ember_platform::prefs::set_date(key, v)
    }
    fn remove(&self, key: &str) {
        ember_platform::prefs::remove(key)
    }
    fn resolved_bundle_path(&self) -> String {
        let url = NSBundle::mainBundle().bundleURL();
        let path = url.path().map(|p| p.to_string()).unwrap_or_default();
        resolving_symlinks_in_path(&path)
    }
    fn current_version(&self) -> String {
        NSBundle::mainBundle()
            .objectForInfoDictionaryKey(&NSString::from_str("CFBundleShortVersionString"))
            .and_then(|o| o.downcast::<NSString>().ok())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "1.3.0".to_string())
    }
    fn notify(&self, title: &str, body: &str) {
        ember_platform::notify::post(title, body)
    }
    fn localized(&self, key: &str) -> String {
        ember_core::LocalizedStrings::current(key)
    }
    fn terminate(&self) {
        ember_platform::main_thread::run_on_main(|| {
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                objc2_app_kit::NSApplication::sharedApplication(mtm).terminate(None);
            }
        });
    }
}

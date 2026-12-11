//! `NSWorkspace` / `NSRunningApplication` / `NSBundle` helpers (open URL or file, reveal in
//! Finder, application lookup, bundle id of a pid).

use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSArray, NSBundle, NSString, NSURL, NSURLComponents, NSURLQueryItem};

fn file_url(p: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()))
}

fn url_path(u: &NSURL) -> Option<PathBuf> {
    u.path().map(|p| PathBuf::from(p.to_string()))
}

/// `NSWorkspace.shared.open(URL(string:))`; false when the string is not a URL or nothing
/// handled it.
pub fn open_url(url: &str) -> bool {
    match NSURL::URLWithString(&NSString::from_str(url)) {
        Some(u) => NSWorkspace::sharedWorkspace().openURL(&u),
        None => false,
    }
}

/// `NSWorkspace.shared.open(URL(fileURLWithPath:))` — default app for the file.
pub fn open_file(path: &Path) -> bool {
    NSWorkspace::sharedWorkspace().openURL(&file_url(path))
}

/// `NSWorkspace.shared.activateFileViewerSelecting(urls)` (reveal in Finder).
pub fn reveal(paths: &[PathBuf]) {
    let urls: Vec<Retained<NSURL>> = paths.iter().map(|p| file_url(p)).collect();
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&urls));
}

/// System Settings › Accessibility › Display › Reduce motion
/// (`NSWorkspace.shared.accessibilityDisplayShouldReduceMotion`).
pub fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// `urlForApplication(withBundleIdentifier:)`.
pub fn url_for_application(bundle_id: &str) -> Option<PathBuf> {
    NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))
        .and_then(|u| url_path(&u))
}

/// `urlForApplication(toOpen:)` — the app that handles `url` (e.g. a custom scheme), if any.
pub fn url_for_application_to_open(url: &str) -> Option<PathBuf> {
    let u = NSURL::URLWithString(&NSString::from_str(url))?;
    NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&u).and_then(|a| url_path(&a))
}

/// `openApplication(at:configuration: .init())` (fire and forget).
pub fn open_application(app: &Path) {
    let cfg = NSWorkspaceOpenConfiguration::configuration();
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(&file_url(app), &cfg, None);
}

/// Bundle identifier of a running process (`NSRunningApplication(processIdentifier:)`).
pub fn bundle_id_for_pid(pid: i32) -> Option<String> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?
        .bundleIdentifier()
        .map(|s| s.to_string())
}

/// `Bundle.main.bundleIdentifier` (None when running unbundled).
pub fn main_bundle_id() -> Option<String> {
    NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string())
}

/// `Bundle.main.bundleURL.path`.
pub fn main_bundle_path() -> Option<PathBuf> {
    url_path(&NSBundle::mainBundle().bundleURL())
}

/// `Bundle.main.infoDictionary[key] as? String`.
pub fn main_bundle_info_string(key: &str) -> Option<String> {
    let v = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(key))?;
    v.downcast_ref::<NSString>().map(|s| s.to_string())
}

/// `URLComponents` with `scheme`, `host` and `queryItems` → `.url?.absoluteString`. Encoding is
/// Foundation's own (`sage://open?path=…`, `obsidian://open?path=…`).
pub fn url_with_query(scheme: &str, host: &str, items: &[(&str, &str)]) -> Option<String> {
    let c = NSURLComponents::new();
    c.setScheme(Some(&NSString::from_str(scheme)));
    c.setHost(Some(&NSString::from_str(host)));
    let qs: Vec<Retained<NSURLQueryItem>> = items
        .iter()
        .map(|(k, v)| NSURLQueryItem::queryItemWithName_value(&NSString::from_str(k), Some(&NSString::from_str(v))))
        .collect();
    c.setQueryItems(Some(&NSArray::from_retained_slice(&qs)));
    c.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_encoding_is_foundations() {
        let u = url_with_query("obsidian", "open", &[("path", "/Users/a b/Ember/01.02.2026/Встреча & план.md")]).unwrap();
        assert!(u.starts_with("obsidian://open?path=/Users/a%20b/"));
        assert!(u.contains("%26"), "& inside a value is encoded: {u}");
        assert_eq!(bundle_id_for_pid(std::process::id() as i32), None, "test binary has no bundle id");
    }
}

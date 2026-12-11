//! `NSApplication` lifecycle, activation, appearance and the default SwiftUI main menu.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationTerminateReply, NSMenu, NSMenuItem,
};
use objc2_foundation::{ns_string, NSNotification, NSObjectProtocol, NSString, NSUserDefaults};

use crate::color::ColorScheme;
use crate::guard::contain;
use crate::events::{KeyEquivalent, Modifiers};
use crate::native::{build_menu, MenuItem};

pub(crate) fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("ember-ui appkit: must run on the main thread")
}

/// `NSApplication.TerminateReply`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminateReply {
    Now,
    Cancel,
    /// Answer later with [`reply_to_terminate`].
    Later,
}

/// `NSApplicationDelegate` callbacks (all optional).
#[derive(Default)]
pub struct AppCallbacks {
    pub should_terminate: Option<Box<dyn Fn() -> TerminateReply>>,
    pub will_terminate: Option<Box<dyn Fn()>>,
    /// `applicationShouldHandleReopen(_:hasVisibleWindows:)` (Dock click).
    pub should_handle_reopen: Option<Box<dyn Fn(bool) -> bool>>,
    pub did_become_active: Option<Box<dyn Fn()>>,
    pub did_resign_active: Option<Box<dyn Fn()>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationPolicy {
    Regular,
    Accessory,
    Prohibited,
}

pub struct DelegateIvars {
    on_launch: RefCell<Option<Box<dyn FnOnce()>>>,
    cb: AppCallbacks,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIAppDelegate"]
    #[ivars = DelegateIvars]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _n: &NSNotification) {
            contain("AppDelegate.applicationDidFinishLaunching", || {
                let f = self.ivars().on_launch.borrow_mut().take();
                if let Some(f) = f {
                    f();
                }
            });
        }

        /// SwiftUI apps with a `MenuBarExtra` keep running after the last window closes.
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last(&self, _app: &NSApplication) -> bool {
            false
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            let reply = contain("AppDelegate.applicationShouldTerminate", || self.ivars().cb.should_terminate.as_ref().map(|f| f()));
            match reply.flatten() {
                None | Some(TerminateReply::Now) => NSApplicationTerminateReply::TerminateNow,
                Some(TerminateReply::Cancel) => NSApplicationTerminateReply::TerminateCancel,
                Some(TerminateReply::Later) => NSApplicationTerminateReply::TerminateLater,
            }
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _n: &NSNotification) {
            if let Some(f) = &self.ivars().cb.will_terminate {
                contain("AppDelegate.applicationWillTerminate", f);
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _app: &NSApplication, visible: bool) -> bool {
            match &self.ivars().cb.should_handle_reopen {
                Some(f) => contain("AppDelegate.applicationShouldHandleReopen", || f(visible)).unwrap_or(true),
                None => true,
            }
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn did_become_active(&self, _n: &NSNotification) {
            if let Some(f) = &self.ivars().cb.did_become_active {
                contain("AppDelegate.applicationDidBecomeActive", f);
            }
        }

        #[unsafe(method(applicationDidResignActive:))]
        fn did_resign_active(&self, _n: &NSNotification) {
            if let Some(f) = &self.ivars().cb.did_resign_active {
                contain("AppDelegate.applicationDidResignActive", f);
            }
        }
    }
);

/// Installs the delegate and runs the AppKit event loop; `on_launch` runs from
/// `applicationDidFinishLaunching`. Never returns.
pub fn run(on_launch: impl FnOnce() + 'static, callbacks: AppCallbacks) -> ! {
    let mtm = mtm();
    let app = NSApplication::sharedApplication(mtm);
    let delegate = AppDelegate::alloc(mtm)
        .set_ivars(DelegateIvars { on_launch: RefCell::new(Some(Box::new(on_launch))), cb: callbacks });
    // SAFETY: NSObject's designated initializer.
    let delegate: Retained<AppDelegate> = unsafe { msg_send![super(delegate), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
    // `run` only returns after `stop:`; the delegate (weakly held by NSApp) lived on this frame.
    drop(delegate);
    std::process::exit(0)
}

pub fn set_activation_policy(p: ActivationPolicy) {
    let policy = match p {
        ActivationPolicy::Regular => NSApplicationActivationPolicy::Regular,
        ActivationPolicy::Accessory => NSApplicationActivationPolicy::Accessory,
        ActivationPolicy::Prohibited => NSApplicationActivationPolicy::Prohibited,
    };
    NSApplication::sharedApplication(mtm()).setActivationPolicy(policy);
}

/// `NSApp.activate(ignoringOtherApps: true)` — Ember's `activateApp()`.
pub fn activate() {
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm()).activateIgnoringOtherApps(true);
}

pub fn terminate() {
    NSApplication::sharedApplication(mtm()).terminate(None);
}

/// Answers a [`TerminateReply::Later`].
pub fn reply_to_terminate(should_terminate: bool) {
    NSApplication::sharedApplication(mtm()).replyToApplicationShouldTerminate(should_terminate);
}

/// `NSAppearance(named: .aqua / .darkAqua)`; `None` = inherit (follow the system / parent).
pub fn ns_appearance(scheme: Option<ColorScheme>) -> Option<Retained<NSAppearance>> {
    // SAFETY: AppKit constant strings.
    let name = match scheme? {
        ColorScheme::Light => unsafe { NSAppearanceNameAqua },
        ColorScheme::Dark => unsafe { NSAppearanceNameDarkAqua },
    };
    NSAppearance::appearanceNamed(name)
}

/// `NSApp.appearance` (SwiftUI `.preferredColorScheme` on the app's windows); `None` follows the system.
pub fn set_appearance(scheme: Option<ColorScheme>) {
    NSApplication::sharedApplication(mtm()).setAppearance(ns_appearance(scheme).as_deref());
}

/// Current system-wide scheme (`AppleInterfaceStyle == "Dark"`), independent of `NSApp.appearance`.
pub fn system_color_scheme() -> ColorScheme {
    let style = NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleInterfaceStyle"));
    scheme_from_interface_style(style.map(|s| s.to_string()).as_deref())
}

pub(crate) fn scheme_from_interface_style(style: Option<&str>) -> ColorScheme {
    if style.is_some_and(|s| s.eq_ignore_ascii_case("dark")) {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// Scheme an `NSAppearance` resolves to (`bestMatch` between aqua and darkAqua).
pub fn scheme_of(appearance: &NSAppearance) -> ColorScheme {
    // SAFETY: AppKit constant strings.
    let names = unsafe { objc2_foundation::NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    match appearance.bestMatchFromAppearancesWithNames(&names) {
        // SAFETY: AppKit constant string.
        Some(n) if &*n == unsafe { NSAppearanceNameDarkAqua } => ColorScheme::Dark,
        _ => ColorScheme::Light,
    }
}

/// Installs the main menu: every top-level item must be a submenu; the one titled
/// `app_name` becomes the application menu, "Window"/"Help" are registered with NSApp and
/// a "Services" submenu becomes `servicesMenu`.
pub fn set_main_menu(items: Vec<MenuItem>) {
    let mtm = mtm();
    let app = NSApplication::sharedApplication(mtm);
    let main = NSMenu::new(mtm);
    for it in &items {
        let top = NSMenuItem::new(mtm);
        top.setTitle(&NSString::from_str(&it.title));
        let sub = build_menu(it.submenu.as_deref().unwrap_or(&[]));
        sub.setTitle(&NSString::from_str(&it.title));
        sub.setAutoenablesItems(true);
        for child in sub.itemArray().iter() {
            if child.title().to_string() == "Services"
                && let Some(s) = child.submenu()
            {
                app.setServicesMenu(Some(&s));
            }
        }
        match it.title.as_str() {
            "Window" => app.setWindowsMenu(Some(&sub)),
            "Help" => app.setHelpMenu(Some(&sub)),
            _ => {}
        }
        top.setSubmenu(Some(&sub));
        main.addItem(&top);
    }
    app.setMainMenu(Some(&main));
}

/// The main menu SwiftUI generates for Ember 1.7.1 (one `Window` scene + `MenuBarExtra`, no
/// `.commands`), dumped from a SwiftUI probe on macOS 26: App / Edit / View / Window / Help.
/// AppKit itself appends the AutoFill, Dictation, Emoji & Symbols, Enter Full Screen and the
/// window list items. Titles are English like SwiftUI's (Ember ships no localized main menu).
/// Window ▸ `window_title` is SwiftUI's own item for the `Window` scene: present even while the
/// window is closed and wired to reopen/front it (`show_main`); the window itself is excluded from
/// AppKit's automatic window list (`MainWindow` sets `isExcludedFromWindowsMenu`, as SwiftUI does).
pub fn default_main_menu(app_name: &str, window_title: &str, show_main: impl Fn() + 'static) -> Vec<MenuItem> {
    let cmd = Modifiers::COMMAND;
    let k = |c: char| KeyEquivalent::Char(c);
    vec![
        MenuItem::submenu(
            app_name,
            vec![
                MenuItem::standard(&format!("About {app_name}"), "orderFrontStandardAboutPanel:"),
                MenuItem::separator(),
                MenuItem::submenu("Services", vec![]),
                MenuItem::separator(),
                MenuItem::standard(&format!("Hide {app_name}"), "hide:").key(k('h'), cmd),
                MenuItem::standard("Hide Others", "hideOtherApplications:").key(k('h'), cmd | Modifiers::OPTION),
                MenuItem::standard("Show All", "unhideAllApplications:"),
                MenuItem::separator(),
                MenuItem::standard(&format!("Quit {app_name}"), "terminate:").key(k('q'), cmd),
            ],
        ),
        MenuItem::submenu(
            "Edit",
            vec![
                MenuItem::standard("Undo", "undo:").key(k('z'), cmd),
                MenuItem::standard("Redo", "redo:").key(k('z'), cmd | Modifiers::SHIFT),
                MenuItem::separator(),
                MenuItem::standard("Cut", "cut:").key(k('x'), cmd),
                MenuItem::standard("Copy", "copy:").key(k('c'), cmd),
                MenuItem::standard("Paste", "paste:").key(k('v'), cmd),
                MenuItem::standard("Delete", "delete:"),
                MenuItem::standard("Select All", "selectAll:").key(k('a'), cmd),
            ],
        ),
        MenuItem::submenu("View", vec![]),
        MenuItem::submenu(
            "Window",
            vec![
                MenuItem::standard("Minimize", "performMiniaturize:").key(k('m'), cmd),
                MenuItem::standard("Zoom", "performZoom:"),
                MenuItem::separator(),
                MenuItem::action(window_title, show_main),
                MenuItem::separator(),
                MenuItem::standard("Bring All to Front", "arrangeInFront:"),
            ],
        ),
        MenuItem::submenu(
            "Help",
            vec![MenuItem::standard(&format!("{app_name} Help"), "showHelp:").key(k('?'), cmd)],
        ),
    ]
}

/// `NSMenu.popUp(positioning: nil, at:, in:)` — context menus; `at` in `view`'s coordinates.
pub fn popup_menu_at(items: &[MenuItem], view: &objc2_app_kit::NSView, at: objc2_foundation::NSPoint) {
    let menu = build_menu(items);
    menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(view));
}

/// Keeps a value alive as long as the Objective-C `owner` (associated object, retain policy).
pub(crate) fn retain_with(owner: &AnyObject, key: &'static u8, value: &AnyObject) {
    unsafe extern "C" {
        fn objc_setAssociatedObject(object: *const AnyObject, key: *const u8, value: *const AnyObject, policy: usize);
    }
    // SAFETY: valid objects; OBJC_ASSOCIATION_RETAIN_NONATOMIC = 1.
    unsafe { objc_setAssociatedObject(owner, key, value, 1) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_style_maps_to_scheme() {
        assert_eq!(scheme_from_interface_style(Some("Dark")), ColorScheme::Dark);
        assert_eq!(scheme_from_interface_style(None), ColorScheme::Light);
        assert_eq!(scheme_from_interface_style(Some("Light")), ColorScheme::Light);
    }

    #[test]
    fn default_menu_matches_swiftui_shape() {
        let m = default_main_menu("Ember", "Ember", || {});
        let titles: Vec<_> = m.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["Ember", "Edit", "View", "Window", "Help"]);
        let app = m[0].submenu.as_ref().unwrap();
        let quit = app.last().unwrap();
        assert_eq!(quit.title, "Quit Ember");
        assert_eq!(quit.selector, Some("terminate:"));
        assert_eq!(quit.key, Some((KeyEquivalent::Char('q'), Modifiers::COMMAND)));
        let edit = m[1].submenu.as_ref().unwrap();
        assert!(edit.iter().any(|i| i.selector == Some("paste:")));
        // SwiftUI probe (window open or closed): Minimize, Zoom, —, Ember, —, Bring All to Front.
        let window: Vec<_> = m[3].submenu.as_ref().unwrap().iter().map(|i| (i.title.as_str(), i.separator, i.action.is_some())).collect();
        assert_eq!(
            window,
            [("Minimize", false, false), ("Zoom", false, false), ("", true, false), ("Ember", false, true), ("", true, false), ("Bring All to Front", false, false)]
        );
    }
}

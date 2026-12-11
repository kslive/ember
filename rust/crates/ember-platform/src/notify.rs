//! Local notifications (`UNUserNotificationCenter`), as used by AppModel.notify
//! (specs/04 §8), UpdaterService.notifyAvailable and the AppDelegate presentation hook
//! (EmberApp.swift:17,39-43).
//!
//! `UNUserNotificationCenter` raises an Objective-C exception in a process without a bundle
//! identifier, so every function here is a no-op (callbacks get "not determined"/false) when
//! the process is not running from an app bundle (unit tests, tools).

use std::sync::LazyLock;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, define_class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationSettings, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthStatus {
    NotDetermined,
    Denied,
    Authorized,
    Provisional,
    Ephemeral,
}

fn available() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

fn center() -> Option<Retained<UNUserNotificationCenter>> {
    available().then(UNUserNotificationCenter::currentNotificationCenter)
}

/// `requestAuthorization(options: [.alert, .sound])`; `done(granted)` runs on an arbitrary thread.
pub fn request_authorization(done: impl Fn(bool) + Send + Sync + 'static) {
    let Some(c) = center() else {
        done(false);
        return;
    };
    let block = RcBlock::new(move |granted: Bool, _err: *mut NSError| done(granted.as_bool()));
    c.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &block,
    );
}

/// `getNotificationSettings { $0.authorizationStatus }`; `done` runs on an arbitrary thread.
pub fn authorization_status(done: impl Fn(AuthStatus) + Send + Sync + 'static) {
    let Some(c) = center() else {
        done(AuthStatus::NotDetermined);
        return;
    };
    let block = RcBlock::new(move |s: std::ptr::NonNull<UNNotificationSettings>| {
        // SAFETY: the settings object is valid for the duration of the callback.
        let s = unsafe { s.as_ref() };
        done(match s.authorizationStatus() {
            UNAuthorizationStatus::Denied => AuthStatus::Denied,
            UNAuthorizationStatus::Authorized => AuthStatus::Authorized,
            UNAuthorizationStatus::Provisional => AuthStatus::Provisional,
            UNAuthorizationStatus::Ephemeral => AuthStatus::Ephemeral,
            _ => AuthStatus::NotDetermined,
        })
    });
    c.getNotificationSettingsWithCompletionHandler(&block);
}

/// Posts a notification now: `title`, `body`, `.default` sound, identifier = new UUID string,
/// trigger nil (immediate). No categories/actions/thread ids (AppModel.swift:146-170,
/// UpdaterService.swift:231-240). Authorization checks are the caller's job.
pub fn post(title: &str, body: &str) {
    let Some(c) = center() else { return };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    let id = NSString::from_str(&uuid::Uuid::new_v4().to_string().to_uppercase());
    let req = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    c.addNotificationRequest_withCompletionHandler(&req, None);
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "EmberPlatformNotificationDelegate"]
    struct PresentDelegate;

    unsafe impl NSObjectProtocol for PresentDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for PresentDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _n: &UNNotification,
            completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::Sound
                | UNNotificationPresentationOptions::List,));
        }
    }
);

// SAFETY: stateless object.
unsafe impl Send for PresentDelegate {}
unsafe impl Sync for PresentDelegate {}

/// `UNUserNotificationCenter.current().delegate = self` with `willPresent → [.banner, .sound,
/// .list]` so notifications show while Ember is frontmost (EmberApp.swift:17,39-43). The
/// delegate is retained for the process lifetime (the center holds it weakly).
pub fn install_foreground_presentation() {
    static DELEGATE: LazyLock<Retained<PresentDelegate>> = LazyLock::new(|| {
        let this = PresentDelegate::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    });
    let Some(c) = center() else { return };
    c.setDelegate(Some(ProtocolObject::from_ref(&**DELEGATE)));
}

//! App lifecycle (EmberApp.swift): startup sequence, app-delegate hooks (notification
//! foreground presentation, did-become-active, quit drain, will-terminate). The app delegate,
//! windows and menu bar (owned by the UI layer) call these functions.

use std::rc::Rc;

use ember_core::{LocaleManager, SettingsStore, ThemeManager};
use ember_store::TemplateStore;
use objc2::MainThreadMarker;

use crate::model::{AppModel, State, UpdaterModel, runtime};
use crate::services::Services;

/// The `@StateObject`s of `EmberApp` (APP:49-55), constructed in declaration order.
pub struct AppContext {
    pub locale: State<LocaleManager>,
    pub theme: State<ThemeManager>,
    pub settings: State<SettingsStore>,
    pub updater: Rc<UpdaterModel>,
    pub templates: Rc<TemplateStore>,
    pub model: Rc<AppModel>,
    /// `@AppStorage("ember.onboarded")`, default false.
    pub onboarded: State<bool>,
}

/// `EmberApp.init` + StateObject construction (specs/04 §3 steps 1-3). Call once on the main
/// thread from `applicationWillFinishLaunching`/before the run loop starts; fonts are the UI's.
///
/// Order: `CI_DISABLE_NETWORK_MONITOR=1`; the one-time Ember 2.0 Chinese removal
/// (`ember_core::chinese_removal`: `ember.language = zh` → `en`, untouched zh starter templates
/// re-seeded); `LocaleManager` (derives + persists `ember.language`);
/// `ThemeManager`; `SettingsStore`; `UpdaterService` (cold-launch check scheduled at +1.5 s);
/// `TemplateStore` (reload = lazy built-in template seeding, folder watcher);
/// `AppModel` (DB open + migrations, call detection, recordings purge, notification
/// authorization, demo purge, degraded toast, launch-at-login default, calendar re-request).
pub fn launch(mtm: MainThreadMarker) -> AppContext {
    launch_with(mtm, Services::system())
}

/// [`launch`] with caller-supplied services (e.g. no-op platform hooks for prompt-free runs).
pub fn launch_with(mtm: MainThreadMarker, services: Services) -> AppContext {
    // SAFETY: called on the main thread before any service thread exists (Swift: setenv in init).
    unsafe { std::env::set_var("CI_DISABLE_NETWORK_MONITOR", "1") };
    if let Some(out) = ember_core::chinese_removal::run()
        && (out.ui_language_reset || !out.reseeded.is_empty() || !out.kept.is_empty())
    {
        ember_platform::log::Logger::new("migration").notice(&format!(
            "Chinese removed: ui→en={} tinyASR→auto={} reseeded={:?} kept(user-edited)={:?}",
            out.ui_language_reset, out.tiny_asr_auto, out.reseeded, out.kept
        ));
    }
    let locale = State::new(LocaleManager::new(None));
    let theme = State::new(ThemeManager::new());
    let mut settings_store = SettingsStore::new();
    settings_store.observe(|_| crate::model::invalidate());
    let settings = State::new(settings_store);
    let updater = UpdaterModel::system();
    let templates = TemplateStore::new(mtm);
    templates.observe(crate::model::invalidate);
    let model = AppModel::new(services);
    let onboarded = State::new(ember_core::prefs::standard().bool(ember_core::settings::keys::ONBOARDED).unwrap_or(false));
    AppContext { locale, theme, settings, updater, templates, model, onboarded }
}

impl AppContext {
    /// `applicationDidFinishLaunching`: `UNUserNotificationCenter.current().delegate = self`
    /// (notifications are shown while the app is frontmost: `[.banner, .sound, .list]`).
    pub fn did_finish_launching(&self) {
        self.model.install_notification_presentation();
    }

    /// `NSApplicationDidBecomeActiveNotification` → `UpdaterService.didBecomeActive()`.
    pub fn did_become_active(&self) {
        self.updater.did_become_active();
    }

    /// Main window `.task { if onboarded { updater.checkInBackground() } }`.
    pub fn main_window_appeared(&self) {
        if self.onboarded.get() {
            self.updater.check_in_background();
        }
    }

    /// `.onChange(of: locale.language) { templates.reload() }`.
    pub fn language_changed(&self) {
        self.templates.reload();
    }

    /// Onboarding `onComplete: { onboarded = true }`.
    pub fn complete_onboarding(&self) {
        ember_core::prefs::standard().set_bool(ember_core::settings::keys::ONBOARDED, true);
        self.onboarded.set(true);
    }

    /// `applicationShouldTerminate`. `Later` → `reply(true)` is called once the drain finished
    /// (map it to `NSApplication.reply(toApplicationShouldTerminate:)`).
    pub fn should_terminate(&self, reply: impl FnOnce(bool) + 'static) -> TerminateReply {
        should_terminate(&self.model, reply)
    }

    /// `applicationWillTerminate`: purge recordings, then apply a staged update.
    pub fn will_terminate(&self) {
        will_terminate(&self.model);
    }
}

/// `NSApplication.TerminateReply` subset used by Ember.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminateReply {
    Now,
    Later,
}

/// `applicationShouldTerminate(_:)` (APP:25-32).
pub fn should_terminate(model: &Rc<AppModel>, reply: impl FnOnce(bool) + 'static) -> TerminateReply {
    if !model.begin_quit_drain() {
        return TerminateReply::Now;
    }
    let m = model.clone();
    runtime::spawn(async move {
        m.await_quit_drain().await;
        reply(true);
    });
    TerminateReply::Later
}

/// `applicationWillTerminate(_:)` (APP:34-37): `RecordingEngine.purgeRecordings()`, then
/// `UpdaterService.applyPendingOnQuit()`.
pub fn will_terminate(model: &AppModel) {
    model.purge_recordings();
    if ember_updater::is_enabled() {
        ember_updater::UpdaterService::apply_pending_on_quit(&ember_updater::SystemHost);
    }
}

//! `@StateObject UpdaterService` (EmberApp.swift:52) as a main-thread view model: mirrors
//! `phase` / `whatsNew` / `autoUpdate` into published state and forwards the actions
//! (ember-updater API.md "App wiring"). `service == None` = updater disabled for this build
//! (dev flavor without `EMBER_UPDATE_FEED`): the UI then behaves as if idle.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use ember_core::AppLanguage;
use ember_platform::main_thread::run_on_main;
use ember_updater::{ReleaseNotes, UpdaterEvent, UpdaterPhase, UpdaterService, WhatsNew};

use super::state::State;

thread_local! {
    static UPDATERS: RefCell<HashMap<u64, Weak<UpdaterModel>>> = RefCell::new(HashMap::new());
}
static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct UpdaterModel {
    service: RefCell<Option<UpdaterService>>,
    phase: State<UpdaterPhase>,
    whats_new: State<Option<WhatsNew>>,
    auto_update: State<bool>,
}

impl UpdaterModel {
    /// `UpdaterService()` — production service (init steps, 30-min timer, 1.5 s cold-launch
    /// check, What's New loading). Main thread.
    pub fn system() -> Rc<UpdaterModel> {
        let key = NEXT.fetch_add(1, Ordering::SeqCst);
        let model = Rc::new(UpdaterModel {
            service: RefCell::new(None),
            phase: State::new(UpdaterPhase::Idle),
            whats_new: State::new(None),
            // Swift `UpdaterService.init`: `autoUpdate = bool(forKey:) ?? true`.
            auto_update: State::new(ember_core::prefs::standard().bool(ember_updater::keys::AUTO_UPDATE).unwrap_or(true)),
        });
        UPDATERS.with(|u| u.borrow_mut().insert(key, Rc::downgrade(&model)));
        let sink = Arc::new(move |ev: UpdaterEvent| {
            run_on_main(move || {
                let m = UPDATERS.with(|u| u.borrow().get(&key).and_then(Weak::upgrade));
                if let Some(m) = m {
                    m.apply(ev);
                }
            });
        });
        if let Some(service) = UpdaterService::system(sink) {
            model.phase.set(service.phase());
            model.whats_new.set(service.whats_new());
            model.auto_update.set(service.auto_update());
            *model.service.borrow_mut() = Some(service);
        }
        model
    }

    fn apply(&self, ev: UpdaterEvent) {
        match ev {
            UpdaterEvent::Phase(p) => self.phase.set(p),
            UpdaterEvent::WhatsNew(w) => self.whats_new.set(w),
            UpdaterEvent::AutoUpdate(b) => self.auto_update.set(b),
        }
    }

    fn with(&self, f: impl FnOnce(&UpdaterService)) {
        if let Some(s) = self.service.borrow().as_ref() {
            f(s);
        }
    }

    /// Updater compiled in and enabled for this build.
    pub fn is_enabled(&self) -> bool {
        self.service.borrow().is_some()
    }
    /// `phase` (Home pill, Settings › Updates).
    pub fn phase(&self) -> UpdaterPhase {
        self.phase.get()
    }
    /// `whatsNew` payload.
    pub fn whats_new(&self) -> Option<WhatsNew> {
        self.whats_new.get()
    }
    /// Release-notes What's New for the UI language (`ReleaseNotes.localizedSection`); `None`
    /// while nothing or the 2.0 showcase is up.
    pub fn whats_new_text(&self, lang: AppLanguage) -> Option<(String, String)> {
        self.whats_new
            .with(|w| w.as_ref().filter(|w| !w.showcase).map(|w| (w.version.clone(), ReleaseNotes::localized_section(&w.body, lang))))
    }
    /// The 2.0 showcase is up.
    pub fn showcase_shown(&self) -> bool {
        self.whats_new.with(|w| w.as_ref().is_some_and(|w| w.showcase))
    }
    /// Settings can reopen the same notes even while offline. The first
    /// upgrade from 1.x still uses the full 2.0 showcase on launch.
    pub(crate) const NOTES_VERSION: &str = "2.1.0";
    pub fn show_whats_new(&self) {
        let wn = WhatsNew {
            version: Self::NOTES_VERSION.into(),
            body: include_str!("../../../../resources/whats-new/2.1.0.md").into(),
            showcase: false,
        };
        self.whats_new.set(Some(wn));
    }
    /// `autoUpdate`.
    pub fn auto_update(&self) -> bool {
        self.auto_update.get()
    }
    /// `autoUpdate = on` (didSet persists `ember.update.autoUpdate`). Without a service (updater
    /// disabled for this build) the key and the published value are still written, like Swift's
    /// always-present `UpdaterService`.
    pub fn set_auto_update(&self, on: bool) {
        if let Some(s) = self.service.borrow().as_ref() {
            s.set_auto_update(on);
            return;
        }
        ember_core::prefs::standard().set_bool(ember_updater::keys::AUTO_UPDATE, on);
        self.auto_update.set(on);
    }
    pub fn current_version(&self) -> String {
        self.service
            .borrow()
            .as_ref()
            .map(|s| s.current_version())
            .or_else(|| ember_platform::workspace::main_bundle_info_string("CFBundleShortVersionString"))
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
    }
    pub fn last_check(&self) -> Option<SystemTime> {
        self.service.borrow().as_ref().and_then(|s| s.last_check())
    }
    /// Main window `.task { if onboarded { updater.checkInBackground() } }`.
    pub fn check_in_background(&self) {
        self.with(|s| s.check_in_background());
    }
    /// Settings "Check for updates".
    pub fn check_now(&self) {
        self.with(|s| s.check_now());
    }
    /// Banner / Settings "Download" (only in `Available`).
    pub fn update(&self) {
        self.with(|s| s.update());
    }
    /// "Restart" (arms the swap helper and terminates).
    pub fn restart(&self) {
        self.with(|s| s.restart());
    }
    /// Button `whatsnew.ok` / backdrop tap / showcase close: records the version as announced.
    pub fn dismiss_whats_new(&self) {
        self.whats_new.set(None);
        self.with(|s| s.dismiss_whats_new());
    }
    /// `NSApplicationDidBecomeActive` observer.
    pub fn did_become_active(&self) {
        self.with(|s| s.did_become_active());
    }
}

//! The real [`SettingsBackend`]: AppModel services, UpdaterModel, TemplateStore and platform.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use ember_audio::devices::{AudioDeviceMonitor, AudioDevices};
use ember_core::models::ModelDownloadState;
use ember_core::summary_templates::SummaryTemplate;
use ember_core::toast::ToastTone;
use ember_platform::{login_item, main_thread, workspace};
use ember_store::{secret_store, TemplateStore};
use ember_ui::appkit::{open_panel, OpenPanelOptions};

use super::{CalendarAccess, DeviceOption, SettingsBackend, UpdaterPhase};
use crate::model::runtime::{run_blocking, spawn};
use crate::model::{AppModel, UpdaterModel};

/// `AudioDevicesModel`: device lists refreshed by the CoreAudio monitor.
struct DevicesModel {
    inputs: Vec<DeviceOption>,
    outputs: Vec<DeviceOption>,
    _monitor: Option<AudioDeviceMonitor>,
}

fn options(v: Vec<ember_audio::devices::AudioDeviceInfo>) -> Vec<DeviceOption> {
    v.into_iter().map(|d| DeviceOption { uid: d.uid, name: d.name }).collect()
}
/// Per-process cache of "is there a DeepSeek key" (the secret store is only written from here).
#[derive(Clone)]
enum KeyCache {
    Unloaded,
    Loading,
    Loaded(Option<String>),
}

pub struct AppBackend {
    model: Rc<AppModel>,
    updater: Rc<UpdaterModel>,
    templates: Rc<TemplateStore>,
    devices: Rc<RefCell<Option<DevicesModel>>>,
    deepseek_key: Rc<RefCell<KeyCache>>,
    data_path: PathBuf,
}

impl AppBackend {
    pub fn new(model: Rc<AppModel>, updater: Rc<UpdaterModel>, templates: Rc<TemplateStore>) -> Rc<AppBackend> {
        Rc::new(AppBackend {
            model,
            updater,
            templates,
            devices: Rc::new(RefCell::new(None)),
            deepseek_key: Rc::new(RefCell::new(KeyCache::Unloaded)),
            data_path: ember_platform::paths::app_support(),
        })
    }

    /// Lazily starts the device monitor (first time the Recording tab renders).
    fn with_devices<R>(&self, f: impl FnOnce(&DevicesModel) -> R) -> R {
        if self.devices.borrow().is_none() {
            let mut monitor = AudioDeviceMonitor::new();
            monitor.set_on_change(Some(Arc::new(|| {
                main_thread::run_on_main(|| DEVICES_DIRTY.with(|d| d.set(true)));
                main_thread::run_on_main(ember_ui::invalidate);
            })));
            monitor.start();
            *self.devices.borrow_mut() = Some(DevicesModel {
                inputs: options(AudioDevices::inputs()),
                outputs: options(AudioDevices::outputs()),
                _monitor: Some(monitor),
            });
        } else if DEVICES_DIRTY.with(|d| d.replace(false))
            && let Some(m) = self.devices.borrow_mut().as_mut() {
                m.inputs = options(AudioDevices::inputs());
                m.outputs = options(AudioDevices::outputs());
            }
        f(self.devices.borrow().as_ref().expect("devices model initialised above"))
    }
}

thread_local! {
    static DEVICES_DIRTY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl SettingsBackend for AppBackend {
    fn transcription_states(&self) -> HashMap<String, ModelDownloadState> {
        self.model.transcription_states()
    }
    fn summary_states(&self) -> HashMap<String, ModelDownloadState> {
        self.model.summary_states()
    }
    fn start_transcription_download(&self, id: &str) {
        self.model.start_transcription_download(id)
    }
    fn cancel_transcription_download(&self, id: &str) {
        self.model.cancel_transcription_download(id)
    }
    fn cancel_all_transcription_downloads(&self) {
        self.model.cancel_all_transcription_downloads()
    }
    fn delete_transcription_model(&self, id: &str) {
        self.model.delete_transcription_model(id)
    }
    fn start_summary_download(&self, id: &str, repo_id: &str) {
        self.model.start_summary_download(id, repo_id)
    }
    fn cancel_summary_download(&self, id: &str, repo_id: &str) {
        self.model.cancel_summary_download(id, repo_id)
    }
    fn cancel_all_summary_downloads(&self) {
        self.model.cancel_all_summary_downloads()
    }
    fn delete_summary_model(&self, id: &str, repo_id: &str) {
        self.model.delete_summary_model(id, repo_id)
    }
    fn show_toast(&self, text: String, tone: ToastTone) {
        self.model.show_toast(text, tone)
    }
    fn updater_phase(&self) -> UpdaterPhase {
        self.updater.phase()
    }
    fn auto_update(&self) -> bool {
        self.updater.auto_update()
    }
    fn set_auto_update(&self, on: bool) {
        self.updater.set_auto_update(on)
    }
    fn check_now(&self) {
        self.updater.check_now()
    }
    fn update(&self) {
        self.updater.update()
    }
    fn restart(&self) {
        self.updater.restart()
    }
    fn app_version(&self) -> String {
        workspace::main_bundle_info_string("CFBundleShortVersionString").unwrap_or_else(|| "1.3.0".into())
    }
    fn templates(&self) -> Vec<SummaryTemplate> {
        self.templates.templates()
    }
    fn reveal_templates_folder(&self) {
        self.templates.reveal_folder()
    }
    fn import_template(&self, from: &Path) -> bool {
        self.templates.import_template(from).is_some()
    }
    fn restore_standard_templates(&self) {
        self.templates.restore_standard()
    }
    fn audio_inputs(&self) -> Vec<DeviceOption> {
        self.with_devices(|d| d.inputs.clone())
    }
    fn audio_outputs(&self) -> Vec<DeviceOption> {
        self.with_devices(|d| d.outputs.clone())
    }
    fn deepseek_key(&self) -> Option<String> {
        let state = self.deepseek_key.borrow().clone();
        match state {
            KeyCache::Loaded(k) => k,
            KeyCache::Loading => None,
            KeyCache::Unloaded => {
                *self.deepseek_key.borrow_mut() = KeyCache::Loading;
                // The cache update invalidates; the next render reads the loaded value.
                self.load_deepseek_key(Box::new(|_| ember_ui::invalidate()));
                None
            }
        }
    }
    fn load_deepseek_key(&self, done: Box<dyn FnOnce(Option<String>)>) {
        let cache = self.deepseek_key.clone();
        let platform = self.model.platform();
        spawn(async move {
            let key = run_blocking("deepseek-key", move || platform.deepseek_key()).await;
            *cache.borrow_mut() = KeyCache::Loaded(key.clone());
            done(key);
        });
    }
    fn set_deepseek_key(&self, key: &str) {
        secret_store::set_deepseek_key(key);
        *self.deepseek_key.borrow_mut() = KeyCache::Loaded(Some(key.to_string()));
    }
    fn delete_deepseek_key(&self) {
        secret_store::delete_deepseek_key();
        *self.deepseek_key.borrow_mut() = KeyCache::Loaded(None);
    }
    fn list_deepseek_models(&self, key: String, done: Box<dyn FnOnce(Result<Vec<String>, ()>)>) {
        spawn(async move {
            let r = run_blocking("deepseek-models", move || {
                ember_summary::DeepSeekClient::default()
                    .list_models(&key, &ember_platform::http::CancelToken::new())
                    .map_err(|_| ())
            })
            .await;
            done(r);
        });
    }
    fn load_launch_at_login(&self, done: Box<dyn FnOnce(bool, bool)>) {
        let platform = self.model.platform();
        spawn(async move {
            let (on, needs) = run_blocking("login-item", move || platform.launch_at_login_state()).await;
            done(on, needs);
        });
    }
    fn set_launch_at_login(&self, on: bool, done: Box<dyn FnOnce(bool, bool)>) {
        let platform = self.model.platform();
        spawn(async move {
            let (on, needs) = run_blocking("login-item", move || {
                let on = platform.set_launch_at_login(on);
                (on, platform.launch_at_login_state().1)
            })
            .await;
            done(on, needs);
        });
    }
    fn open_login_items_settings(&self) {
        login_item::open_system_settings()
    }
    fn load_calendar_access(&self, done: Box<dyn FnOnce(CalendarAccess)>) {
        let platform = self.model.platform();
        spawn(async move {
            done(run_blocking("calendar-access", move || platform.calendar_access()).await);
        });
    }
    fn request_calendar_access(&self, done: Box<dyn FnOnce(CalendarAccess)>) {
        let platform = self.model.platform();
        spawn(async move {
            let access = run_blocking("calendar-request", move || {
                if platform.calendar_access() == CalendarAccess::NotDetermined {
                    let (tx, rx) = std::sync::mpsc::channel();
                    platform.request_calendar_access(Box::new(move |_| {
                        let _ = tx.send(());
                    }));
                    let _ = rx.recv();
                }
                platform.calendar_access()
            })
            .await;
            done(access);
        });
    }
    fn open_calendar_privacy(&self) {
        workspace::open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars");
    }
    fn choose_path(&self, directory: bool, prompt: Option<String>) -> Option<PathBuf> {
        let opts = if directory {
            OpenPanelOptions::folder(prompt.as_deref().unwrap_or_default())
        } else {
            OpenPanelOptions::markdown_file()
        };
        open_panel(&opts).and_then(|v| v.into_iter().next())
    }
    fn data_path(&self) -> String {
        self.data_path.to_string_lossy().into_owned()
    }
    fn open_data_folder(&self) {
        let _ = std::fs::create_dir_all(&self.data_path);
        let db = self.data_path.join("ember.sqlite");
        workspace::reveal(&[if db.exists() { db } else { self.data_path.clone() }]);
    }
}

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
use ember_core::{CloudProvider, CloudRegion};
use ember_platform::http::CancelToken;
use ember_platform::{login_item, main_thread, workspace};
use ember_store::{secret_store, TemplateStore};
use ember_summary::{ClientError, CloudClient, CloudCredential};
use ember_ui::appkit::{open_panel, OpenPanelOptions};

use super::{CalendarAccess, CloudKeyError, DeviceOption, KeyCheckDone, SettingsBackend, UpdaterPhase};
use crate::model::runtime::{run_blocking, spawn};
use crate::model::{AppModel, UpdaterModel};

/// `AudioDevicesModel`: device lists refreshed by the CoreAudio monitor. Enumeration (and the
/// CoreAudio HAL bootstrap of the first call, ~150 ms) runs on a worker thread; the lists are
/// empty (the fields show the system default) until it lands.
#[derive(Default)]
struct DevicesModel {
    inputs: Vec<DeviceOption>,
    outputs: Vec<DeviceOption>,
    monitor: Option<AudioDeviceMonitor>,
    loading: bool,
}

fn options(v: Vec<ember_audio::devices::AudioDeviceInfo>) -> Vec<DeviceOption> {
    v.into_iter().map(|d| DeviceOption { uid: d.uid, name: d.name }).collect()
}

fn key_error(e: ClientError) -> CloudKeyError {
    if e.is_auth() { CloudKeyError::Invalid } else { CloudKeyError::Unreachable }
}

/// Per-process cache of "is there a key" per cloud provider (the secret store is only written
/// from here).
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
    devices: Rc<RefCell<DevicesModel>>,
    cloud_keys: Rc<RefCell<HashMap<CloudProvider, KeyCache>>>,
    data_path: PathBuf,
}

impl AppBackend {
    pub fn new(model: Rc<AppModel>, updater: Rc<UpdaterModel>, templates: Rc<TemplateStore>) -> Rc<AppBackend> {
        Rc::new(AppBackend {
            model,
            updater,
            templates,
            devices: Rc::new(RefCell::new(DevicesModel::default())),
            cloud_keys: Rc::new(RefCell::new(HashMap::new())),
            data_path: ember_platform::paths::app_support(),
        })
    }

    /// Device lists for the Recording tab: the first call (and every change the monitor reports)
    /// reloads them off the main thread; the monitor starts once the HAL is warm.
    fn with_devices<R>(&self, f: impl FnOnce(&DevicesModel) -> R) -> R {
        let needs_load = {
            let d = self.devices.borrow();
            !d.loading && (d.monitor.is_none() || DEVICES_DIRTY.with(|x| x.get()))
        };
        if needs_load {
            DEVICES_DIRTY.with(|x| x.set(false));
            self.devices.borrow_mut().loading = true;
            let devices = self.devices.clone();
            spawn(async move {
                let (inputs, outputs) =
                    run_blocking("audio-devices", || (options(AudioDevices::inputs()), options(AudioDevices::outputs()))).await;
                let mut d = devices.borrow_mut();
                d.inputs = inputs;
                d.outputs = outputs;
                d.loading = false;
                if d.monitor.is_none() {
                    let mut monitor = AudioDeviceMonitor::new();
                    monitor.set_on_change(Some(Arc::new(|| {
                        main_thread::run_on_main(|| {
                            DEVICES_DIRTY.with(|x| x.set(true));
                            ember_ui::invalidate();
                        })
                    })));
                    monitor.start();
                    d.monitor = Some(monitor);
                }
                drop(d);
                ember_ui::invalidate();
            });
        }
        f(&self.devices.borrow())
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
    fn cloud_key(&self, provider: CloudProvider) -> Option<String> {
        let state = self.cloud_keys.borrow().get(&provider).cloned().unwrap_or(KeyCache::Unloaded);
        match state {
            KeyCache::Loaded(k) => k,
            KeyCache::Loading => None,
            KeyCache::Unloaded => {
                self.cloud_keys.borrow_mut().insert(provider, KeyCache::Loading);
                // The cache update invalidates; the next render reads the loaded value.
                self.load_cloud_key(provider, Box::new(|_| ember_ui::invalidate()));
                None
            }
        }
    }
    fn load_cloud_key(&self, provider: CloudProvider, done: Box<dyn FnOnce(Option<String>)>) {
        let cache = self.cloud_keys.clone();
        let platform = self.model.platform();
        spawn(async move {
            let key = run_blocking("cloud-key", move || platform.cloud_key(provider)).await;
            cache.borrow_mut().insert(provider, KeyCache::Loaded(key.clone()));
            done(key);
        });
    }
    fn set_cloud_key(&self, provider: CloudProvider, key: &str) {
        secret_store::set_cloud_key(provider, key);
        self.cloud_keys.borrow_mut().insert(provider, KeyCache::Loaded(Some(key.to_string())));
    }
    fn delete_cloud_key(&self, provider: CloudProvider) {
        secret_store::delete_cloud_key(provider);
        self.cloud_keys.borrow_mut().insert(provider, KeyCache::Loaded(None));
    }
    fn check_cloud_key(
        &self,
        provider: CloudProvider,
        key: String,
        done: KeyCheckDone,
    ) {
        spawn(async move {
            let r = run_blocking("cloud-key-check", move || {
                CloudClient::default().validate_key(provider, &key, &CancelToken::new()).map_err(key_error)
            })
            .await;
            done(r);
        });
    }
    fn list_cloud_models(
        &self,
        provider: CloudProvider,
        key: String,
        region: CloudRegion,
        done: Box<dyn FnOnce(Result<Vec<String>, CloudKeyError>)>,
    ) {
        spawn(async move {
            let r = run_blocking("cloud-models", move || {
                let cred = CloudCredential { provider, key, region };
                CloudClient::default().list_models(&cred, &CancelToken::new()).map_err(key_error)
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
    fn show_whats_new(&self) {
        let updater = self.updater.clone();
        ember_ui::with_animation(ember_ui::prelude::Animation::ease_in_out(0.25), || updater.show_whats_new());
    }
}

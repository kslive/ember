//! `TranscriptionService` (`TranscriptionService.swift:33-759`): downloads local speech models and
//! transcribes recordings into timed segments.
//!
//! Swift's `@MainActor` class becomes a `Clone + Send + Sync` handle whose state sits behind one
//! mutex; `async` methods become blocking calls (call them off the main thread); `@Published`
//! changes are delivered through [`TranscriptionService::set_listener`].

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use ember_core::{
    AppLanguage, GigaAMFiles, ModelDownloadState, SettingsStore, TranscriptSegment, TranscriptionCatalog,
    TranscriptionEngine,
};
use ember_platform::http::{self, CancelToken, HttpError};
use ember_platform::paths;

use crate::audio_file::load_samples_16k;
use crate::cancel::Cancel;
use crate::giga::{GigaBox, transcribe_giga};
use crate::native_work::{self, NativeWork};
use crate::segment::{new_segment, uuid_string};
use crate::tinyasr::{self, TinyASRError};
use crate::tinyasr_live::TinyASRLiveStream;
use crate::whisper::{ChunkingStrategy, DecodingOptions, WhisperKit};

/// `TranscriptionStatus`.
#[derive(Clone, Debug, PartialEq)]
pub enum TranscriptionStatus {
    Idle,
    Loading,
    Ready,
    Transcribing,
    Error(String),
}

/// `@Published` change notifications. Each carries the full new value.
#[derive(Clone, Debug, PartialEq)]
pub enum TranscriptionEvent {
    Status(TranscriptionStatus),
    /// Per-model download state, keyed by catalog id.
    States(HashMap<String, ModelDownloadState>),
}

pub type Listener = Arc<dyn Fn(TranscriptionEvent) + Send + Sync>;

/// Where model folders live. [`ModelLocations::standard`] = `ember_platform::paths` (the Swift
/// `ModelPaths` layout); [`ModelLocations::rooted`] reproduces the same layout under another
/// Application Support root (tests, lab runs).
#[derive(Clone, Debug, Default)]
pub struct ModelLocations {
    root: Option<PathBuf>,
}

impl ModelLocations {
    pub fn standard() -> Self {
        Self { root: None }
    }

    /// `<root>/models/{gigaam,tinyasr,argmaxinc/whisperkit-coreml}/<id>`; Whisper download base = `root`.
    pub fn rooted(root: impl Into<PathBuf>) -> Self {
        Self { root: Some(root.into()) }
    }

    /// WhisperKit `downloadBase`.
    pub fn whisper_download_base(&self) -> PathBuf {
        self.root.clone().unwrap_or_else(paths::whisper_download_base)
    }

    /// Engine-aware on-disk location of a catalog model (`modelDir(_:)`).
    pub fn model_dir(&self, variant: &str) -> PathBuf {
        let engine = TranscriptionCatalog::engine(variant);
        match &self.root {
            None => match engine {
                TranscriptionEngine::GigaAM => paths::gigaam_dir(variant),
                TranscriptionEngine::TinyASR => paths::tinyasr_dir(variant),
                TranscriptionEngine::WhisperKit => paths::whisper_variant_dir(variant),
            },
            Some(root) => {
                let models = root.join("models");
                match engine {
                    TranscriptionEngine::GigaAM => models.join("gigaam").join(variant),
                    TranscriptionEngine::TinyASR => models.join("tinyasr").join(variant),
                    TranscriptionEngine::WhisperKit => models.join("argmaxinc/whisperkit-coreml").join(variant),
                }
            }
        }
    }
}

/// Completion signal of a background task (`await task.value`).
#[derive(Clone, Default)]
struct Done(Arc<(Mutex<bool>, Condvar)>);

impl Done {
    fn signal(&self) {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.0.1.notify_all();
    }

    fn wait(&self) {
        let mut done = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        while !*done {
            done = self.0.1.wait(done).unwrap_or_else(|e| e.into_inner());
        }
    }
}

enum Engine {
    None,
    Whisper(Arc<WhisperKit>),
    Giga(Arc<GigaBox>),
    Tiny(PathBuf),
}

struct Loading {
    model: String,
    request: u64,
    cancel: Cancel,
    done: Done,
}

/// Transfer progress shared between a download thread and its UI poll. Deliberate fix (PLAN.md
/// §9): Swift polls only the model folder, which a file reaches when it is COMPLETE (it is
/// transferred into a temp file and TinyASR stages in `.partial-*`), so the bar froze for the
/// whole transfer of a large file.
#[derive(Default)]
struct TransferProgress {
    /// Bytes of finished files that are not in the polled folder yet (TinyASR stages elsewhere).
    completed: AtomicU64,
    /// Bytes written so far for the file in flight.
    in_flight: AtomicU64,
    /// `Progress.fractionCompleted` of the Whisper hub snapshot, as `f64` bits.
    fraction_bits: AtomicU64,
}

impl TransferProgress {
    fn set_in_flight(&self, bytes: u64) {
        self.in_flight.store(bytes, Ordering::Relaxed);
    }
    fn fraction(&self) -> f64 {
        f64::from_bits(self.fraction_bits.load(Ordering::Relaxed))
    }
}

#[derive(Clone)]
struct DownloadTask {
    id: u64,
    /// `Task.cancel()` — also cancels the in-flight HTTP transfer.
    cancel: CancelToken,
    done: Done,
}

struct State {
    status: TranscriptionStatus,
    states: HashMap<String, ModelDownloadState>,
    engine: Engine,
    loaded_model: Option<String>,
    loading: Option<Loading>,
    tasks: HashMap<String, DownloadTask>,
    next_id: u64,
}

impl State {
    fn is_ready(&self) -> bool {
        !matches!(self.engine, Engine::None)
    }

    /// `kit = nil; giga = nil; tinyDirectory = nil; loadedModel = nil`.
    fn drop_engines(&mut self) {
        self.engine = Engine::None;
        self.loaded_model = None;
    }
}

struct Inner {
    locations: ModelLocations,
    state: Mutex<State>,
    listener: RwLock<Option<Listener>>,
    abort_requested: AtomicBool,
    /// Per-variant Whisper download serialization: a model-card download and a load of the same
    /// variant never write the same Hub files concurrently (Swift's Downloader tolerated it by
    /// writing at explicit offsets; the Rust resume logic appends).
    whisper_downloads: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

/// Guard that publishes `status` / `states` changes when a mutation ends (still under the lock, so
/// events arrive in mutation order).
struct Mutation<'a> {
    inner: &'a Inner,
    guard: MutexGuard<'a, State>,
    before_status: TranscriptionStatus,
    before_states: HashMap<String, ModelDownloadState>,
}

impl std::ops::Deref for Mutation<'_> {
    type Target = State;
    fn deref(&self) -> &State {
        &self.guard
    }
}

impl std::ops::DerefMut for Mutation<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.guard
    }
}

impl Drop for Mutation<'_> {
    fn drop(&mut self) {
        let listener = self.inner.listener.read().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(listener) = listener else { return };
        if self.guard.status != self.before_status {
            listener(TranscriptionEvent::Status(self.guard.status.clone()));
        }
        if self.guard.states != self.before_states {
            listener(TranscriptionEvent::States(self.guard.states.clone()));
        }
    }
}

/// `URLError(.badServerResponse).localizedDescription`.
const BAD_SERVER_RESPONSE: &str = "The operation couldn’t be completed. (NSURLErrorDomain error -1011.)";

/// Swift `localizedDescription` of a failed `URLSession.download`.
fn http_error_message(e: &HttpError) -> String {
    match e {
        HttpError::Status(_) => BAD_SERVER_RESPONSE.into(),
        HttpError::Cancelled => "cancelled".into(),
        HttpError::Network { message, .. } => message.clone(),
        HttpError::Io(m) | HttpError::Url(m) => m.clone(),
    }
}

/// Moves a finished download into place (`FileManager.moveItem`), copying across volumes.
fn move_item(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            if fs::symlink_metadata(from)?.is_dir() {
                return Err(e);
            }
            fs::copy(from, to)?;
            fs::remove_file(from)
        }
        Err(e) => Err(e),
    }
}

/// Downloads local speech models and transcribes recordings into timed segments.
#[derive(Clone)]
pub struct TranscriptionService {
    inner: Arc<Inner>,
}

impl TranscriptionService {
    /// `init()` with the standard model locations.
    pub fn new() -> Self {
        Self::with_locations(ModelLocations::standard())
    }

    /// `init()`: scans disk; when TinyASR is selected and its weights are cached, starts the
    /// TinyASR "download" (upgrades the CLI binary, reuses verified weights).
    pub fn with_locations(locations: ModelLocations) -> Self {
        let service = TranscriptionService {
            inner: Arc::new(Inner {
                locations,
                state: Mutex::new(State {
                    status: TranscriptionStatus::Idle,
                    states: HashMap::new(),
                    engine: Engine::None,
                    loaded_model: None,
                    loading: None,
                    tasks: HashMap::new(),
                    next_id: 0,
                }),
                listener: RwLock::new(None),
                abort_requested: AtomicBool::new(false),
                whisper_downloads: Mutex::new(HashMap::new()),
            }),
        };
        service.refresh_states();
        let tiny_id = TranscriptionCatalog::TINY_ASR_ID;
        if SettingsStore::current_whisper_model_id() == tiny_id
            && tinyasr::has_cached_weights(&service.model_dir(tiny_id))
        {
            service.start_download(tiny_id);
        }
        service
    }

    /// Receives `status` / `states` changes. Called on the mutating thread while the service lock
    /// is held: the listener must not call back into the service synchronously (hop to the main
    /// thread with `run_on_main` and read the payload / getters there).
    pub fn set_listener(&self, listener: Listener) {
        *self.inner.listener.write().unwrap_or_else(|e| e.into_inner()) = Some(listener);
    }

    fn lock(&self) -> Mutation<'_> {
        let guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let (status, states) = (guard.status.clone(), guard.states.clone());
        Mutation { inner: &self.inner, guard, before_status: status, before_states: states }
    }

    fn whisper_download_lock(&self, variant: &str) -> Arc<Mutex<()>> {
        let mut locks = self.inner.whisper_downloads.lock().unwrap_or_else(|e| e.into_inner());
        locks.entry(variant.to_string()).or_default().clone()
    }

    fn model_dir(&self, variant: &str) -> PathBuf {
        self.inner.locations.model_dir(variant)
    }

    pub fn locations(&self) -> &ModelLocations {
        &self.inner.locations
    }

    pub fn status(&self) -> TranscriptionStatus {
        self.lock().status.clone()
    }

    /// Per-model download state (keyed by catalog id). Drives the UI.
    pub fn states(&self) -> HashMap<String, ModelDownloadState> {
        self.lock().states.clone()
    }

    pub fn is_ready(&self) -> bool {
        self.lock().is_ready()
    }

    /// The loaded catalog model, if any.
    pub fn loaded_model(&self) -> Option<String> {
        self.lock().loaded_model.clone()
    }

    /// Re-scans disk and updates `states` for every catalog model not currently downloading.
    pub fn refresh_states(&self) {
        let mut s = self.lock();
        for m in TranscriptionCatalog::ALL {
            if matches!(s.states.get(m.id), Some(ModelDownloadState::Downloading(_))) {
                continue;
            }
            let state = if self.is_downloaded(m.id) { ModelDownloadState::Ready } else { ModelDownloadState::Absent };
            s.states.insert(m.id.to_string(), state);
        }
    }

    /// Presence check per engine (`isDownloaded(_:)`, `:85-100`).
    pub fn is_downloaded(&self, variant: &str) -> bool {
        match TranscriptionCatalog::engine(variant) {
            TranscriptionEngine::TinyASR => tinyasr::installed(&self.model_dir(variant)),
            TranscriptionEngine::GigaAM => {
                let dir = self.model_dir(variant);
                GigaAMFiles::NAMES.iter().all(|n| dir.join(n).exists())
            }
            TranscriptionEngine::WhisperKit => {
                let Ok(rd) = fs::read_dir(self.model_dir(variant)) else { return false };
                let items: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
                let has = |prefix: &str| {
                    items.iter().any(|i| i.starts_with(prefix) && (i.ends_with(".mlmodelc") || i.ends_with(".mlpackage")))
                };
                has("MelSpectrogram") && has("AudioEncoder") && has("TextDecoder")
            }
        }
    }

    /// Any download task running.
    pub fn is_downloading(&self) -> bool {
        self.lock().tasks.values().any(|t| !t.cancel.is_cancelled())
    }

    /// Starts a cancellable background download (`startDownload(_:)`, `:109-117`).
    pub fn start_download(&self, variant: &str) {
        let mut s = self.lock();
        if s.tasks.contains_key(variant) {
            return;
        }
        if self.is_downloaded(variant) {
            s.states.insert(variant.to_string(), ModelDownloadState::Ready);
            return;
        }
        s.states.insert(variant.to_string(), ModelDownloadState::Downloading(0.0));
        let id = s.next_id;
        s.next_id += 1;
        let task = DownloadTask { id, cancel: CancelToken::new(), done: Done::default() };
        s.tasks.insert(variant.to_string(), task.clone());
        drop(s);
        let service = self.clone();
        let variant = variant.to_string();
        std::thread::Builder::new()
            .name(format!("ember-asr-download-{variant}"))
            .spawn(move || {
                service.run_download(&variant, &task.cancel);
                if !task.cancel.is_cancelled() {
                    let mut s = service.lock();
                    if s.tasks.get(&variant).is_some_and(|t| t.id == task.id) {
                        s.tasks.remove(&variant);
                    }
                }
                task.done.signal();
            })
            .expect("spawn download thread");
    }

    /// Cancels a download; non-TinyASR models lose their (partial) directory.
    pub fn cancel_download(&self, variant: &str) {
        let mut s = self.lock();
        if let Some(t) = s.tasks.remove(variant) {
            t.cancel.cancel();
        }
        if TranscriptionCatalog::engine(variant) != TranscriptionEngine::TinyASR {
            let _ = fs::remove_dir_all(self.model_dir(variant));
        }
        let state = if self.is_downloaded(variant) { ModelDownloadState::Ready } else { ModelDownloadState::Absent };
        s.states.insert(variant.to_string(), state);
    }

    pub fn cancel_all_downloads(&self) {
        let mut s = self.lock();
        let tasks: Vec<(String, DownloadTask)> = s.tasks.drain().collect();
        for (id, t) in tasks {
            t.cancel.cancel();
            if TranscriptionCatalog::engine(&id) != TranscriptionEngine::TinyASR {
                let _ = fs::remove_dir_all(self.model_dir(&id));
            }
            let state = if self.is_downloaded(&id) { ModelDownloadState::Ready } else { ModelDownloadState::Absent };
            s.states.insert(id, state);
        }
    }

    /// `runDownload(_:)` (`:139-170`), with byte-accurate progress during each transfer.
    fn run_download(&self, variant: &str, cancel: &CancelToken) {
        let expected = TranscriptionCatalog::spec(variant).map_or(1, |s| s.size_mb) * 1_000_000;
        let dir = self.model_dir(variant);
        let engine = TranscriptionCatalog::engine(variant);
        let progress = Arc::new(TransferProgress::default());
        let poll = Cancel::new();
        {
            let (service, dir, variant, stop, progress) = (self.clone(), dir.clone(), variant.to_string(), poll.clone(), progress.clone());
            std::thread::spawn(move || {
                let mut shown = 0.0f64;
                while stop.sleep(Duration::from_millis(500)) {
                    let on_disk = if engine == TranscriptionEngine::TinyASR {
                        progress.completed.load(Ordering::Relaxed)
                    } else {
                        paths::dir_size(&dir)
                    };
                    let bytes = on_disk + progress.in_flight.load(Ordering::Relaxed);
                    let by_bytes = if expected > 0 { bytes as f64 / expected as f64 } else { 0.0 };
                    // Never step back: a finished file leaves `in_flight` a moment before it lands.
                    shown = shown.max(by_bytes.max(progress.fraction()).min(0.99));
                    let mut s = service.lock();
                    if matches!(s.states.get(&variant), Some(ModelDownloadState::Downloading(_))) {
                        s.states.insert(variant.clone(), ModelDownloadState::Downloading(shown));
                    }
                }
            });
        }
        let result = match engine {
            TranscriptionEngine::GigaAM => download_giga_files(&dir, cancel, &progress),
            TranscriptionEngine::TinyASR => self.download_tiny_files(&dir, cancel, &progress),
            TranscriptionEngine::WhisperKit => {
                let lock = self.whisper_download_lock(variant);
                let _serial = lock.lock().unwrap_or_else(|e| e.into_inner());
                if cancel.is_cancelled() {
                    Err("cancelled".into())
                } else {
                    let on_fraction = |f: f64| progress.fraction_bits.store(f.to_bits(), Ordering::Relaxed);
                    crate::whisper::download(variant, &self.inner.locations.whisper_download_base(), &on_fraction, Some(cancel))
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
            }
        };
        poll.cancel();
        if cancel.is_cancelled() {
            return;
        }
        let mut s = self.lock();
        // Re-check under the lock: a cancel_download racing the end must win (Swift: main actor).
        if cancel.is_cancelled() {
            return;
        }
        let state = match result {
            _ if self.is_downloaded(variant) => ModelDownloadState::Ready,
            Ok(()) => ModelDownloadState::Failed("incomplete".into()),
            Err(message) => ModelDownloadState::Failed(message),
        };
        s.states.insert(variant.to_string(), state);
    }

    /// Stages and verifies every TinyASR file before making the model visible (`:190-220`).
    fn download_tiny_files(&self, dir: &Path, cancel: &CancelToken, progress: &TransferProgress) -> Result<(), String> {
        const CANCELLED: &str = "cancelled";
        let parent = dir.parent().unwrap_or(dir);
        let stage = parent.join(format!(".partial-{}", uuid_string()));
        fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(stage.clone());
        let mut completed_bytes: u64 = 0;
        for asset in tinyasr::assets() {
            if cancel.is_cancelled() {
                return Err(CANCELLED.into());
            }
            let reused = tinyasr::reuse_verified(&asset, dir, &stage).map_err(|e| e.to_string())?;
            if cancel.is_cancelled() {
                return Err(CANCELLED.into());
            }
            if reused {
                continue;
            }
            let result = http::download(&asset.url, &[], &|written, _| progress.set_in_flight(written), cancel);
            progress.set_in_flight(0);
            let tmp = result.map_err(|e| http_error_message(&e))?;
            struct RemoveFile(PathBuf);
            impl Drop for RemoveFile {
                fn drop(&mut self) {
                    let _ = fs::remove_file(&self.0);
                }
            }
            let _tmp = RemoveFile(tmp.clone());
            if cancel.is_cancelled() {
                return Err(CANCELLED.into());
            }
            let file_size = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
            tinyasr::prepare(&asset, &tmp, &stage).map_err(|e| e.to_string())?;
            if cancel.is_cancelled() {
                return Err(CANCELLED.into());
            }
            completed_bytes += file_size;
            progress.completed.store(completed_bytes, Ordering::Relaxed);
        }
        if cancel.is_cancelled() {
            return Err(CANCELLED.into());
        }
        if dir.exists() {
            fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        fs::rename(&stage, dir).map_err(|e| e.to_string())
    }

    /// Cancels a download, removes the model folder and unloads it if loaded (`:222-238`).
    pub fn delete(&self, variant: &str) {
        self.cancel_download(variant);
        let _ = fs::remove_dir_all(self.model_dir(variant));
        let mut s = self.lock();
        s.states.insert(variant.to_string(), ModelDownloadState::Absent);
        if s.loading.as_ref().is_some_and(|l| l.model == variant) {
            if let Some(l) = s.loading.take() {
                l.cancel.cancel();
            }
            s.status = if s.is_ready() { TranscriptionStatus::Ready } else { TranscriptionStatus::Idle };
        }
        if s.loaded_model.as_deref() == Some(variant) {
            s.drop_engines();
            s.status = TranscriptionStatus::Idle;
        }
    }

    /// Loads (downloading on first use) the given catalog model on its engine. Blocks until the
    /// load finishes or is superseded (`ensureLoaded(model:)`, `:241-261`).
    pub fn ensure_loaded(&self, model: &str) {
        let mut s = self.lock();
        if let Some(loading) = &s.loading
            && loading.model == model
        {
            let done = loading.done.clone();
            drop(s);
            done.wait();
            return;
        }
        if let Some(l) = s.loading.take() {
            l.cancel.cancel();
        }
        if s.loaded_model.as_deref() == Some(model) && s.is_ready() {
            if s.status != TranscriptionStatus::Transcribing {
                s.status = TranscriptionStatus::Ready;
            }
            return;
        }
        s.status = TranscriptionStatus::Loading;
        let request = s.next_id;
        s.next_id += 1;
        let (cancel, done) = (Cancel::new(), Done::default());
        s.loading = Some(Loading { model: model.to_string(), request, cancel: cancel.clone(), done: done.clone() });
        drop(s);
        self.load_model(model, &cancel);
        let mut s = self.lock();
        if s.loading.as_ref().is_some_and(|l| l.request == request) {
            s.loading = None;
        }
        let (status, ready) = (s.status.clone(), s.is_ready());
        drop(s);
        crate::diag::log().notice(&format!("ensure_loaded model={model} status={status:?} ready={ready}"));
        done.signal();
    }

    fn load_model(&self, model: &str, cancel: &Cancel) {
        match TranscriptionCatalog::engine(model) {
            TranscriptionEngine::GigaAM => self.ensure_giga_loaded(model, cancel),
            TranscriptionEngine::TinyASR => self.ensure_tiny_loaded(model, cancel),
            TranscriptionEngine::WhisperKit => {
                let http_cancel = CancelToken::new();
                let _handler = {
                    let c = http_cancel.clone();
                    cancel.on_cancel(move || c.cancel())
                };
                let result = {
                    let lock = self.whisper_download_lock(model);
                    let _serial = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if cancel.is_cancelled() {
                        return;
                    }
                    WhisperKit::new_cancellable(model, &self.inner.locations.whisper_download_base(), &http_cancel)
                };
                let mut s = self.lock();
                if cancel.is_cancelled() {
                    return;
                }
                match result {
                    Ok(kit) => {
                        s.engine = Engine::Whisper(Arc::new(kit));
                        s.loaded_model = Some(model.to_string());
                        s.states.insert(model.to_string(), ModelDownloadState::Ready);
                        s.status = TranscriptionStatus::Ready;
                    }
                    Err(e) => {
                        s.drop_engines();
                        s.status = TranscriptionStatus::Error(e.to_string());
                    }
                }
            }
        }
    }

    fn ensure_tiny_loaded(&self, model: &str, cancel: &Cancel) {
        if !self.is_downloaded(model) {
            self.start_download(model);
            let task = self.lock().tasks.get(model).cloned();
            if let Some(task) = task {
                task.done.wait();
            }
        }
        if cancel.is_cancelled() {
            return;
        }
        let mut s = self.lock();
        if cancel.is_cancelled() {
            return;
        }
        if !self.is_downloaded(model) {
            s.drop_engines();
            s.status = match s.states.get(model) {
                Some(ModelDownloadState::Failed(message)) => TranscriptionStatus::Error(message.clone()),
                _ => TranscriptionStatus::Idle,
            };
            return;
        }
        s.engine = Engine::Tiny(self.model_dir(model));
        s.loaded_model = Some(model.to_string());
        s.states.insert(model.to_string(), ModelDownloadState::Ready);
        s.status = TranscriptionStatus::Ready;
    }

    /// Builds the sherpa-onnx recognizer (downloads the files first when missing, `:322-371`).
    fn ensure_giga_loaded(&self, model: &str, cancel: &Cancel) {
        let dir = self.model_dir(model);
        if !self.is_downloaded(model) {
            let http_cancel = CancelToken::new();
            let _handler = {
                let c = http_cancel.clone();
                cancel.on_cancel(move || c.cancel())
            };
            if let Err(message) = download_giga_files(&dir, &http_cancel, &TransferProgress::default()) {
                if cancel.is_cancelled() {
                    return;
                }
                let mut s = self.lock();
                if cancel.is_cancelled() {
                    return;
                }
                s.drop_engines();
                s.status = TranscriptionStatus::Error(message);
                return;
            }
        }
        if cancel.is_cancelled() {
            return;
        }
        let gbox = GigaBox::load(&dir);
        if cancel.is_cancelled() {
            return;
        }
        let mut s = self.lock();
        if cancel.is_cancelled() {
            return;
        }
        match gbox {
            Some(gbox) => {
                s.engine = Engine::Giga(Arc::new(gbox));
                s.loaded_model = Some(model.to_string());
                s.states.insert(model.to_string(), ModelDownloadState::Ready);
                s.status = TranscriptionStatus::Ready;
            }
            None => {
                s.drop_engines();
                s.status = TranscriptionStatus::Error("gigaam load failed".into());
            }
        }
    }

    /// Deferred-processing interrupt: INTERRUPTIBLE passes (the final re-pass) stop mid-flight —
    /// Whisper via its per-window callback, GigaAM between chunks, TinyASR by terminating the
    /// helper. Live calls never honor it. Cleared explicitly at job start.
    pub fn abort_requested(&self) -> bool {
        self.inner.abort_requested.load(Ordering::SeqCst)
    }

    pub fn request_abort(&self) {
        self.inner.abort_requested.store(true, Ordering::SeqCst);
    }

    pub fn clear_abort(&self) {
        self.inner.abort_requested.store(false, Ordering::SeqCst);
    }

    /// Native decodes (sherpa-onnx / CoreML / TinyASR helper) in flight. Quit must wait for false.
    pub fn has_in_flight_work() -> bool {
        native_work::has_in_flight_work()
    }

    /// Frees the loaded model; no-op while `.transcribing` (`:418-427`).
    pub fn unload(&self) {
        let mut s = self.lock();
        if s.status == TranscriptionStatus::Transcribing {
            return;
        }
        if let Some(l) = s.loading.take() {
            l.cancel.cancel();
        }
        s.drop_engines();
        s.status = TranscriptionStatus::Idle;
    }

    fn engine_snapshot(&self) -> Engine {
        match &self.lock().engine {
            Engine::None => Engine::None,
            Engine::Whisper(k) => Engine::Whisper(k.clone()),
            Engine::Giga(g) => Engine::Giga(g.clone()),
            Engine::Tiny(d) => Engine::Tiny(d.clone()),
        }
    }

    fn abort_check(&self, interruptible: bool) -> impl Fn() -> bool + Sync + '_ {
        move || interruptible && self.abort_requested()
    }

    /// Transcribes 16 kHz mono samples; does not change `status` (`transcribeSamples`, `:435-473`).
    /// `language` is the Whisper language (TinyASR reads its own setting, GigaAM is Russian-only).
    pub fn transcribe_samples(
        &self,
        samples: &[f32],
        meeting_id: &str,
        language: Option<&str>,
        strict: bool,
        interruptible: bool,
    ) -> Vec<TranscriptSegment> {
        if samples.is_empty() {
            return Vec::new();
        }
        let engine = self.engine_snapshot();
        if matches!(engine, Engine::None) {
            crate::diag::log().error(&format!("transcribe_samples: no model loaded ({} samples dropped)", samples.len()));
        }
        match engine {
            Engine::Tiny(dir) => {
                let beam = if interruptible || strict { 4 } else { 1 };
                self.transcribe_tiny(samples, meeting_id, &dir, beam, interruptible)
            }
            Engine::Giga(gbox) => transcribe_giga(&gbox, samples, meeting_id, &self.abort_check(interruptible)),
            Engine::Whisper(kit) => {
                let _work = NativeWork::begin();
                let should_abort = self.abort_check(interruptible);
                let stop = |_: &crate::whisper::TranscriptionProgress| if should_abort() { Some(false) } else { None };
                let callback: crate::whisper::TranscriptionCallback<'_> =
                    if interruptible { Some(&stop) } else { None };
                match kit.transcribe_audio_array(samples, &Self::decode_options(language, strict), callback) {
                    Ok(results) => Self::collapse_repeats(whisper_segments(&results, meeting_id)),
                    Err(_) => Vec::new(),
                }
            }
            Engine::None => Vec::new(),
        }
    }

    /// Opens a TinyASR live stream for one channel; `Ok(None)` when TinyASR is not the loaded engine.
    pub fn make_tinyasr_live_stream(&self, meeting_id: &str) -> Result<Option<TinyASRLiveStream>, TinyASRError> {
        let Engine::Tiny(dir) = self.engine_snapshot() else { return Ok(None) };
        let language = SettingsStore::current_tiny_asr_language();
        tinyasr::live_stream(&dir, meeting_id, language, AppLanguage::current().raw_value()).map(Some)
    }

    fn transcribe_tiny(&self, samples: &[f32], meeting_id: &str, dir: &Path, beam: i32, interruptible: bool) -> Vec<TranscriptSegment> {
        let _work = NativeWork::begin();
        let language = SettingsStore::current_tiny_asr_language();
        let should_abort = self.abort_check(interruptible);
        let log = crate::diag::log();
        let started = std::time::Instant::now();
        log.notice(&format!(
            "tinyasr file: {} samples ({:.1}s) peak={:.4} beam={beam} language={language:?} interruptible={interruptible} abort={}",
            samples.len(),
            samples.len() as f64 / 16000.0,
            crate::diag::peak(samples),
            self.abort_requested()
        ));
        match tinyasr::transcribe(samples, meeting_id, language, dir, beam, &should_abort) {
            Ok(segments) => {
                log.notice(&format!(
                    "tinyasr file: {} segs in {:.2}s (abort={})",
                    segments.len(),
                    started.elapsed().as_secs_f64(),
                    self.abort_requested()
                ));
                Self::collapse_repeats(segments)
            }
            Err(TinyASRError::Cancelled) => {
                log.notice("tinyasr file: cancelled");
                Vec::new()
            }
            Err(e) => {
                log.error(&format!("tinyasr file failed: {e}"));
                let mut s = self.lock();
                if matches!(&s.engine, Engine::Tiny(d) if d == dir) {
                    s.status = TranscriptionStatus::Error(format!("TinyASR: {e}"));
                }
                Vec::new()
            }
        }
    }

    /// WhisperKit `DecodingOptions` (`:508-520`): defaults + `skipSpecialTokens`; `strict` adds the
    /// no-speech / log-prob / compression thresholds, VAD chunking and 2 fallbacks.
    pub fn decode_options(language: Option<&str>, strict: bool) -> DecodingOptions {
        let mut o = DecodingOptions { skip_special_tokens: true, ..DecodingOptions::default() };
        if strict {
            o.no_speech_threshold = Some(0.6);
            o.log_prob_threshold = Some(-1.0);
            o.compression_ratio_threshold = Some(2.4);
            o.chunking_strategy = Some(ChunkingStrategy::Vad);
            o.temperature_fallback_count = 2;
        }
        if let Some(language) = language {
            o.language = Some(language.to_string());
        }
        o
    }

    /// Transcribes an audio file (mixed-file fallback, `:723-758`).
    pub fn transcribe_url(&self, url: &Path, meeting_id: &str, language: Option<&str>, strict: bool) -> Vec<TranscriptSegment> {
        match self.engine_snapshot() {
            Engine::Tiny(dir) => {
                let samples = load_samples_16k(url);
                crate::diag::log().notice(&format!(
                    "transcribe_url: {} → {} samples",
                    url.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default(),
                    samples.len()
                ));
                self.transcribe_tiny(&samples, meeting_id, &dir, 4, false)
            }
            Engine::Giga(gbox) => {
                let samples = load_samples_16k(url);
                transcribe_giga(&gbox, &samples, meeting_id, &|| false)
            }
            Engine::Whisper(kit) => {
                let _work = NativeWork::begin();
                self.lock().status = TranscriptionStatus::Transcribing;
                match kit.transcribe_audio_path(url, &Self::decode_options(language, strict), None) {
                    Ok(results) => {
                        let segments = whisper_segments(&results, meeting_id);
                        self.lock().status = TranscriptionStatus::Ready;
                        Self::collapse_repeats(segments)
                    }
                    Err(e) => {
                        self.lock().status = TranscriptionStatus::Error(e.to_string());
                        Vec::new()
                    }
                }
            }
            Engine::None => Vec::new(),
        }
    }
}

impl Default for TranscriptionService {
    fn default() -> Self {
        Self::new()
    }
}

/// `results.flatMap(\.segments)` → cleanText → drop `!hasSpeech || isHallucination`.
fn whisper_segments(results: &[crate::whisper::TranscriptionResult], meeting_id: &str) -> Vec<TranscriptSegment> {
    results
        .iter()
        .flat_map(|r| r.segments.iter())
        .filter_map(|s| {
            let text = TranscriptionService::clean_text(&s.text);
            if !TranscriptionService::has_speech(&text) || TranscriptionService::is_hallucination(&text) {
                return None;
            }
            Some(new_segment(meeting_id, &text, s.start as f64, s.end as f64))
        })
        .collect()
}

/// Plain sequential HuggingFace downloads of the GigaAM files; present files are skipped
/// (`downloadGigaFiles(to:)`, `:174-187`).
fn download_giga_files(dir: &Path, cancel: &CancelToken, progress: &TransferProgress) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for name in GigaAMFiles::NAMES {
        let dest = dir.join(name);
        if dest.exists() {
            continue;
        }
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let result = http::download(&GigaAMFiles::url(name), &[], &|written, _| progress.set_in_flight(written), cancel);
        progress.set_in_flight(0);
        let tmp = result.map_err(|e| http_error_message(&e))?;
        let _ = fs::remove_file(&dest);
        move_item(&tmp, &dest).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_options_strict_sets_thresholds() {
        let options = TranscriptionService::decode_options(Some("ru"), true);
        assert!(options.skip_special_tokens);
        assert_eq!(options.language.as_deref(), Some("ru"));
        assert!((options.no_speech_threshold.unwrap_or(0.0) - 0.6).abs() < 0.0001);
        assert!((options.compression_ratio_threshold.unwrap_or(0.0) - 2.4).abs() < 0.0001);
    }

    #[test]
    fn decode_options_lenient_keeps_basics() {
        let options = TranscriptionService::decode_options(None, false);
        assert!(options.skip_special_tokens);
        assert!(options.language.is_none());
    }

    #[test]
    fn catalog_engine_mapping() {
        assert_eq!(TranscriptionCatalog::engine("gigaam-v3-rnnt"), TranscriptionEngine::GigaAM);
        assert_eq!(TranscriptionCatalog::engine("openai_whisper-large-v3_turbo"), TranscriptionEngine::WhisperKit);
        assert_eq!(TranscriptionCatalog::engine("unknown-id"), TranscriptionEngine::WhisperKit);
        assert_eq!(TranscriptionCatalog::engine(TranscriptionCatalog::TINY_ASR_ID), TranscriptionEngine::TinyASR);
        assert_eq!(GigaAMFiles::NAMES.len(), 4);
    }

    #[test]
    fn rooted_locations_mirror_model_paths_layout() {
        let l = ModelLocations::rooted("/r");
        assert_eq!(l.model_dir("gigaam-v3-rnnt"), Path::new("/r/models/gigaam/gigaam-v3-rnnt"));
        assert_eq!(l.model_dir("tinyasr-en-ru-uk"), Path::new("/r/models/tinyasr/tinyasr-en-ru-uk"));
        assert_eq!(
            l.model_dir("openai_whisper-small"),
            Path::new("/r/models/argmaxinc/whisperkit-coreml/openai_whisper-small")
        );
        assert_eq!(l.whisper_download_base(), Path::new("/r"));
    }
}

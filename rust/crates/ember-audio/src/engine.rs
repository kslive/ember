//! Port of `Services/Audio/Sources/RecordingEngine.swift`: mic (AUHAL) + system (process tap)
//! to separate 48 kHz CAF files, live 16 kHz accumulators on one host-clock timeline, levels,
//! elapsed ticker, pause/resume/stop/reset, purge of transient audio.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime};

use ember_core::RecordingStatus;

use crate::av::{AudioFile, Converter, Format, PcmBuffer};
use crate::devices::{AudioDeviceID, AudioDevices};
use crate::level::{AudioLevel, LEVEL_BARS};
use crate::mic::MicCapture;
use crate::tap::SystemAudioTap;
use crate::timeline::{LiveTimeline, slice_from};

/// Mic start retries after the first attempt (`startMic(retry: 8)`).
pub const MIC_RETRIES: u32 = 8;
/// Delay between mic start retries.
pub const MIC_RETRY_DELAY: Duration = Duration::from_millis(400);
/// `elapsed` ticker period.
pub const TICK_INTERVAL: Duration = Duration::from_millis(200);
/// UserDefaults key of the preferred mic UID (`SettingsStore.preferredMicUID()`; "" = default).
pub const MIC_DEVICE_KEY: &str = "ember.micDevice";

/// Published-state change notifications (Swift `@Published status/levels/elapsed`).
/// Delivered on arbitrary threads (RT audio thread for `Levels`) — hop to main in the app.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    Status(RecordingStatus),
    Levels([f64; LEVEL_BARS]),
    Elapsed(f64),
}

pub type OnEngineEvent = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// `start(meetingId:)` failure (only directory or mic-file creation can fail).
#[derive(Debug)]
pub enum EngineError {
    CreateDir(std::io::Error),
    MicFile(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::CreateDir(e) => write!(f, "{e}"),
            EngineError::MicFile(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EngineError {}

struct State {
    status: RecordingStatus,
    elapsed: f64,
    start_date: Option<SystemTime>,
    paused_accumulated: f64,
    pinned_input_id: Option<AudioDeviceID>,
    mic_url: Option<PathBuf>,
    system_url: Option<PathBuf>,
}

struct Levels {
    levels: [f64; LEVEL_BARS],
    last_system_level: f64,
}

/// `converter` + `converterFormatKey` (RT thread).
#[derive(Default)]
struct LiveConv {
    key: String,
    converter: Option<Converter>,
}

/// `fileConverter` + `micFile` (guarded by `micFileLock`).
#[derive(Default)]
struct MicFile {
    converter: Option<Converter>,
    file: Option<AudioFile>,
}

struct Inner {
    state: Mutex<State>,
    levels: Mutex<Levels>,
    mic: Mutex<MicCapture>,
    tap: Mutex<SystemAudioTap>,
    live: Mutex<LiveTimeline>,
    conv: Mutex<LiveConv>,
    mic_file: Mutex<MicFile>,
    on_event: Mutex<Option<OnEngineEvent>>,
    live_format: Format,
    mic_format: Format,
    /// Generation of the pending mic retry (`micRetryWork`); bump = cancel.
    retry_gen: AtomicU64,
    /// Serial queue running every AUHAL start/stop in request order, so the main thread never
    /// waits on `AudioOutputUnitStart` (see `start_mic_locked`).
    mic_queue: DispatchRetained<DispatchQueue>,
    /// Bumped synchronously by pause/stop/start-failure. Mic starts queued before a bump are
    /// skipped, and buffers are accepted only while `accept_epoch == mic_epoch`, so no buffer
    /// lands after `pause()`/`stop()` return even though the unit stops on the mic queue.
    mic_epoch: AtomicU64,
    /// Epoch of the last mic start (`u64::MAX` = none).
    accept_epoch: AtomicU64,
    /// Mic buffers since the last start (diagnostic logging of the first buffers).
    mic_buffers: AtomicU64,
    /// Generation of the ticker (`ticker`); bump = invalidate.
    ticker_gen: AtomicU64,
    /// Source of the preferred mic UID (default: `ember.micDevice` in NSUserDefaults).
    preferred_mic_uid: Mutex<Arc<dyn Fn() -> Option<String> + Send + Sync>>,
}

/// Clone + Send + Sync handle (Swift `@MainActor final class RecordingEngine`).
#[derive(Clone)]
pub struct RecordingEngine {
    inner: Arc<Inner>,
}

impl Default for RecordingEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// `SettingsStore.preferredMicUID()`: `ember.micDevice`, nil when missing or "".
pub fn preferred_mic_uid_from_defaults() -> Option<String> {
    let s = ember_platform::prefs::string(MIC_DEVICE_KEY)?;
    (!s.is_empty()).then_some(s)
}

impl RecordingEngine {
    pub fn new() -> Self {
        let live_format = Format::float32(16000.0, 1).expect("16 kHz format");
        let mic_format = Format::float32(48000.0, 1).expect("48 kHz format");
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    status: RecordingStatus::Idle,
                    elapsed: 0.0,
                    start_date: None,
                    paused_accumulated: 0.0,
                    pinned_input_id: None,
                    mic_url: None,
                    system_url: None,
                }),
                levels: Mutex::new(Levels { levels: [0.0; LEVEL_BARS], last_system_level: 0.0 }),
                mic: Mutex::new(MicCapture::new()),
                tap: Mutex::new(SystemAudioTap::new()),
                live: Mutex::new(LiveTimeline::default()),
                conv: Mutex::new(LiveConv::default()),
                mic_file: Mutex::new(MicFile::default()),
                on_event: Mutex::new(None),
                live_format,
                mic_format,
                retry_gen: AtomicU64::new(0),
                mic_queue: DispatchQueue::new("com.kslff.ember.mic", None),
                mic_epoch: AtomicU64::new(0),
                accept_epoch: AtomicU64::new(u64::MAX),
                mic_buffers: AtomicU64::new(0),
                ticker_gen: AtomicU64::new(0),
                preferred_mic_uid: Mutex::new(Arc::new(preferred_mic_uid_from_defaults)),
            }),
        }
    }

    /// Subscribe to published-state changes.
    pub fn set_on_event(&self, f: Option<OnEngineEvent>) {
        *self.inner.on_event.lock().unwrap() = f;
    }

    /// Override where the preferred mic UID comes from (tests / app wiring).
    pub fn set_preferred_mic_uid_source(&self, f: Arc<dyn Fn() -> Option<String> + Send + Sync>) {
        *self.inner.preferred_mic_uid.lock().unwrap() = f;
    }

    // MARK: published state

    pub fn status(&self) -> RecordingStatus {
        self.inner.state.lock().unwrap().status
    }

    pub fn levels(&self) -> [f64; LEVEL_BARS] {
        self.inner.levels.lock().unwrap().levels
    }

    pub fn elapsed(&self) -> f64 {
        self.inner.state.lock().unwrap().elapsed
    }

    pub fn mic_url(&self) -> Option<PathBuf> {
        self.inner.state.lock().unwrap().mic_url.clone()
    }

    pub fn system_url(&self) -> Option<PathBuf> {
        self.inner.state.lock().unwrap().system_url.clone()
    }

    // MARK: permissions

    pub fn mic_authorized() -> bool {
        crate::permission::mic_authorized()
    }

    /// Blocking; may show the TCC prompt (`.notDetermined`). Never call on the main thread.
    pub fn request_mic_permission() -> bool {
        crate::permission::request_mic_permission()
    }

    // MARK: lifecycle

    /// Start a session (RecordingEngine.swift:73-88). No-op unless idle/completed.
    pub fn start(&self, meeting_id: &str) -> Result<(), EngineError> {
        {
            let mut st = self.inner.state.lock().unwrap();
            if !(st.status == RecordingStatus::Idle || st.status == RecordingStatus::Completed) {
                return Ok(());
            }
            st.status = RecordingStatus::Starting;
        }
        self.emit(EngineEvent::Status(RecordingStatus::Starting));
        match self.start_throwing(meeting_id) {
            Ok(()) => Ok(()),
            Err(e) => {
                self.cancel_retry_and_stop_mic();
                self.inner.tap.lock().unwrap().stop();
                self.inner.mic_file.lock().unwrap().file = None;
                self.inner.ticker_gen.fetch_add(1, Ordering::SeqCst);
                {
                    let mut st = self.inner.state.lock().unwrap();
                    st.start_date = None;
                    st.status = RecordingStatus::Idle;
                }
                self.emit(EngineEvent::Status(RecordingStatus::Idle));
                Err(e)
            }
        }
    }

    fn start_throwing(&self, meeting_id: &str) -> Result<(), EngineError> {
        let dir = Self::recordings_dir();
        std::fs::create_dir_all(&dir).map_err(EngineError::CreateDir)?;

        let mic = dir.join(format!("{meeting_id}-mic.caf"));
        self.inner.state.lock().unwrap().mic_url = Some(mic.clone());
        let file = AudioFile::create(&mic, &self.inner.mic_format).map_err(EngineError::MicFile)?;
        self.inner.mic_file.lock().unwrap().file = Some(file);
        self.inner.live.lock().unwrap().begin();
        self.inner.conv.lock().unwrap().key.clear();

        let pinned = self.resolve_pin();
        self.inner.state.lock().unwrap().pinned_input_id = pinned;
        {
            let mut mic = self.inner.mic.lock().unwrap();
            let weak = Arc::downgrade(&self.inner);
            mic.on_buffer = Some(Arc::new(move |buf: &PcmBuffer, host: u64| {
                if let Some(inner) = weak.upgrade() {
                    RecordingEngine { inner }.on_mic_buffer(buf, host);
                }
            }));
            let weak = Arc::downgrade(&self.inner);
            mic.on_device_lost = Some(Arc::new(move || {
                if let Some(inner) = weak.upgrade() {
                    RecordingEngine { inner }.on_device_lost();
                }
            }));
        }
        crate::logger("audio").info(&format!("mic pin → device id {}", pinned.unwrap_or(0)));
        // Synchronous on the mic queue: as in Swift the mic is up before the tap exists.
        let engine = self.clone();
        let epoch = self.inner.mic_epoch.load(Ordering::SeqCst);
        self.inner.mic_queue.exec_sync(move || engine.start_mic_op(MIC_RETRIES, epoch));

        let sys = dir.join(format!("{meeting_id}-sys.caf"));
        let tap_ok = {
            let mut tap = self.inner.tap.lock().unwrap();
            let weak: Weak<Inner> = Arc::downgrade(&self.inner);
            tap.set_on_level(Some(Arc::new(move |level: f64| {
                if let Some(inner) = weak.upgrade() {
                    inner.levels.lock().unwrap().last_system_level = level;
                }
            })));
            let weak: Weak<Inner> = Arc::downgrade(&self.inner);
            tap.set_on_live_samples(Some(Arc::new(move |samples: Vec<f32>, host: u64| {
                if let Some(inner) = weak.upgrade() {
                    inner.live.lock().unwrap().append_system(&samples, host);
                }
            })));
            match tap.start(&sys) {
                Ok(()) => true,
                Err(_) => false,
            }
        };
        {
            let mut st = self.inner.state.lock().unwrap();
            st.system_url = tap_ok.then_some(sys);
            st.start_date = Some(SystemTime::now());
            st.paused_accumulated = 0.0;
            st.elapsed = 0.0;
            st.status = RecordingStatus::Recording;
        }
        self.emit(EngineEvent::Elapsed(0.0));
        self.emit(EngineEvent::Status(RecordingStatus::Recording));
        self.start_ticker();
        Ok(())
    }

    fn resolve_pin(&self) -> Option<AudioDeviceID> {
        let src = self.inner.preferred_mic_uid.lock().unwrap().clone();
        AudioDevices::hardware_input_id(src().as_deref())
    }

    /// `onDeviceLost` (main): only while recording — re-resolve the pin, restart the mic.
    fn on_device_lost(&self) {
        if self.status() != RecordingStatus::Recording {
            return;
        }
        let pinned = self.resolve_pin();
        self.inner.state.lock().unwrap().pinned_input_id = pinned;
        let engine = self.clone();
        let epoch = self.inner.mic_epoch.load(Ordering::SeqCst);
        self.inner.mic_queue.exec_async(move || {
            if engine.inner.mic_epoch.load(Ordering::SeqCst) != epoch {
                return;
            }
            let mut mic = engine.inner.mic.lock().unwrap();
            mic.stop();
            engine.start_mic_locked(&mut mic, MIC_RETRIES, epoch);
        });
    }

    /// `startMic(retry:)` requested from the main thread: queued, never blocks the caller.
    fn start_mic(&self, retry: u32) {
        let engine = self.clone();
        let epoch = self.inner.mic_epoch.load(Ordering::SeqCst);
        self.inner.mic_queue.exec_async(move || engine.start_mic_op(retry, epoch));
    }

    /// Skipped when pause/stop happened after it was requested (the queued stop follows).
    fn start_mic_op(&self, retry: u32, epoch: u64) {
        if self.inner.mic_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let mut mic = self.inner.mic.lock().unwrap();
        self.start_mic_locked(&mut mic, retry, epoch);
    }

    /// Swift `micCapture.stop()`: reject further buffers now, stop the unit on the mic queue
    /// (after any queued start).
    fn stop_mic(&self) {
        self.inner.mic_epoch.fetch_add(1, Ordering::SeqCst);
        let engine = self.clone();
        self.inner.mic_queue.exec_async(move || engine.inner.mic.lock().unwrap().stop());
    }

    /// `micRetryWork?.cancel()` + `micCapture.stop()` (`stop()`, `start()`'s error path).
    fn cancel_retry_and_stop_mic(&self) {
        self.inner.retry_gen.fetch_add(1, Ordering::SeqCst);
        self.stop_mic();
    }

    /// `startMic` body (RecordingEngine.swift:152-167), run on the mic queue with the `mic` lock
    /// held; retries re-check `retry_gen` under the same lock. Lock order: mic → tap → state.
    ///
    /// The unit is started via [`SystemAudioTap::while_not_waiting`]: while this process owns
    /// a tap that is still "waiting for writers" (nothing played since it was built),
    /// coreaudiod defers our AUHAL start until audio plays or a ~30 s timeout (macOS 26).
    fn start_mic_locked(&self, mic: &mut MicCapture, retry: u32, epoch: u64) {
        let pinned = self.inner.state.lock().unwrap().pinned_input_id;
        self.inner.mic_buffers.store(0, Ordering::SeqCst);
        self.inner.accept_epoch.store(epoch, Ordering::SeqCst);
        let res = self.inner.tap.lock().unwrap().while_not_waiting(|| mic.start(pinned));
        match res {
            Ok(()) => crate::logger("audio").info(&format!("mic started on device {}", pinned.unwrap_or(0))),
            Err(e) => {
                crate::logger("audio").error(&format!("mic start failed (retry {retry}): {e}"));
                let status = self.status();
                if retry == 0 || !(status == RecordingStatus::Starting || status == RecordingStatus::Recording) {
                    return;
                }
                let my_gen = self.inner.retry_gen.fetch_add(1, Ordering::SeqCst) + 1;
                let weak = Arc::downgrade(&self.inner);
                if let Ok(when) = DispatchTime::try_from(MIC_RETRY_DELAY) {
                    let _ = self.inner.mic_queue.after(when, move || {
                        let Some(inner) = weak.upgrade() else { return };
                        let engine = RecordingEngine { inner };
                        let mut mic = engine.inner.mic.lock().unwrap();
                        if engine.inner.retry_gen.load(Ordering::SeqCst) == my_gen {
                            // Not cancelled by pause() (Swift quirk): a retry after pause
                            // restarts the mic, which then records again.
                            let epoch = engine.inner.mic_epoch.load(Ordering::SeqCst);
                            engine.start_mic_locked(&mut mic, retry - 1, epoch);
                        }
                    });
                }
            }
        }
    }

    /// Mic RT path: converters → 48 kHz file → 16 kHz timeline → level push.
    /// Public so the timeline/conversion chain can be driven with synthetic buffers.
    pub fn on_mic_buffer(&self, buf: &PcmBuffer, host: u64) {
        if self.inner.accept_epoch.load(Ordering::SeqCst) != self.inner.mic_epoch.load(Ordering::SeqCst) {
            return;
        }
        let n = self.inner.mic_buffers.fetch_add(1, Ordering::Relaxed);
        let diag = crate::should_log_cycle(n);
        self.ensure_converters(&buf.format());
        self.write_mic(buf);
        let live = self.accumulate_live(buf, host, diag);
        let mic_level = buf.channel(0).map_or(0.0, |ch| AudioLevel::meter(AudioLevel::rms(ch)));
        if diag {
            let f = buf.format();
            crate::logger("audio").notice(&format!(
                "mic buffer #{n}: {}ch {}Hz | ch0 {} | 16k {} | meter={mic_level:.3}",
                f.channel_count(),
                f.sample_rate(),
                buf.channel(0).map(crate::level_summary).unwrap_or_default(),
                live.unwrap_or_default(),
            ));
        }
        let levels = {
            let mut l = self.inner.levels.lock().unwrap();
            let v = mic_level.max(l.last_system_level);
            l.levels.rotate_left(1);
            l.levels[LEVEL_BARS - 1] = v;
            l.levels
        };
        self.emit(EngineEvent::Levels(levels));
    }

    /// Feed 16 kHz system samples (what the tap's IO block does) — for synthetic tests.
    pub fn append_system_live(&self, samples: &[f32], host: u64) {
        self.inner.live.lock().unwrap().append_system(samples, host);
    }

    fn ensure_converters(&self, format: &Format) {
        let key = format!("{:?}-{}", format.sample_rate(), format.channel_count());
        let mut conv = self.inner.conv.lock().unwrap();
        if key == conv.key && conv.converter.is_some() {
            return;
        }
        conv.key = key;
        conv.converter = Converter::new(format, &self.inner.live_format);
        self.inner.mic_file.lock().unwrap().converter = Converter::new(format, &self.inner.mic_format);
    }

    fn write_mic(&self, buf: &PcmBuffer) {
        let mf = self.inner.mic_file.lock().unwrap();
        let (Some(conv), Some(file)) = (mf.converter.as_ref(), mf.file.as_ref()) else { return };
        let ratio = self.inner.mic_format.sample_rate() / buf.format().sample_rate();
        let cap = (buf.frame_length() as f64 * ratio + 32.0) as u32;
        if cap == 0 {
            return;
        }
        let Some(out) = PcmBuffer::new(&self.inner.mic_format, cap) else { return };
        if conv.convert_streaming(&out, buf) {
            let _ = file.write(&out);
        }
    }

    /// Returns a level summary of the 16 kHz output when `diag`.
    fn accumulate_live(&self, buf: &PcmBuffer, host: u64, diag: bool) -> Option<String> {
        let conv = self.inner.conv.lock().unwrap();
        let converter = conv.converter.as_ref()?;
        let ratio = self.inner.live_format.sample_rate() / buf.format().sample_rate();
        let capacity = (buf.frame_length() as f64 * ratio + 16.0) as u32;
        let out = PcmBuffer::new(&self.inner.live_format, capacity)?;
        if !converter.convert_streaming(&out, buf) {
            return None;
        }
        let ch = out.channel(0)?;
        if ch.is_empty() {
            return None;
        }
        self.inner.live.lock().unwrap().append_mic(ch, host);
        diag.then(|| crate::level_summary(ch))
    }

    /// Only from recording: stop the mic (system tap keeps running), freeze elapsed.
    pub fn pause(&self) {
        {
            let st = self.inner.state.lock().unwrap();
            if st.status != RecordingStatus::Recording {
                return;
            }
        }
        // Swift `micCapture.stop()` (no retry cancellation — kept).
        self.stop_mic();
        {
            let mut st = self.inner.state.lock().unwrap();
            st.paused_accumulated = st.elapsed;
            st.start_date = None;
            st.status = RecordingStatus::Paused;
        }
        self.inner.ticker_gen.fetch_add(1, Ordering::SeqCst);
        self.emit(EngineEvent::Status(RecordingStatus::Paused));
    }

    /// Only from paused: restart the mic (retry 8), resume the ticker.
    pub fn resume(&self) {
        {
            let mut st = self.inner.state.lock().unwrap();
            if st.status != RecordingStatus::Paused {
                return;
            }
            st.status = RecordingStatus::Recording;
        }
        self.emit(EngineEvent::Status(RecordingStatus::Recording));
        self.start_mic(MIC_RETRIES);
        self.inner.state.lock().unwrap().start_date = Some(SystemTime::now());
        self.start_ticker();
    }

    /// Stop capture; returns `(mic, system)` file URLs (current URLs if not recording/paused).
    pub fn stop(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        {
            let st = self.inner.state.lock().unwrap();
            if !(st.status == RecordingStatus::Recording || st.status == RecordingStatus::Paused) {
                return (st.mic_url.clone(), st.system_url.clone());
            }
        }
        self.cancel_retry_and_stop_mic();
        self.inner.tap.lock().unwrap().stop();
        self.inner.mic_file.lock().unwrap().file = None;
        self.inner.ticker_gen.fetch_add(1, Ordering::SeqCst);
        {
            let mut l = self.inner.levels.lock().unwrap();
            l.last_system_level = 0.0;
            l.levels = [0.0; LEVEL_BARS];
        }
        let urls = {
            let mut st = self.inner.state.lock().unwrap();
            st.start_date = None;
            st.status = RecordingStatus::Completed;
            (st.mic_url.clone(), st.system_url.clone())
        };
        self.emit(EngineEvent::Levels([0.0; LEVEL_BARS]));
        self.emit(EngineEvent::Status(RecordingStatus::Completed));
        urls
    }

    /// Back to idle: clear URLs, levels, converters, file, accumulators, anchor.
    pub fn reset(&self) {
        {
            let mut st = self.inner.state.lock().unwrap();
            st.status = RecordingStatus::Idle;
            st.elapsed = 0.0;
            st.mic_url = None;
            st.system_url = None;
        }
        self.inner.levels.lock().unwrap().levels = [0.0; LEVEL_BARS];
        *self.inner.conv.lock().unwrap() = LiveConv::default();
        *self.inner.mic_file.lock().unwrap() = MicFile::default();
        self.inner.live.lock().unwrap().clear();
        self.emit(EngineEvent::Status(RecordingStatus::Idle));
        self.emit(EngineEvent::Elapsed(0.0));
        self.emit(EngineEvent::Levels([0.0; LEVEL_BARS]));
    }

    fn start_ticker(&self) {
        let my_gen = self.inner.ticker_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let weak = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(TICK_INTERVAL);
                let Some(inner) = weak.upgrade() else { return };
                if inner.ticker_gen.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                objc2::rc::autoreleasepool(|_| RecordingEngine { inner }.tick());
            }
        });
    }

    fn tick(&self) {
        let elapsed = {
            let mut st = self.inner.state.lock().unwrap();
            let Some(start) = st.start_date else { return };
            let since = SystemTime::now().duration_since(start).map_or(0.0, |d| d.as_secs_f64());
            st.elapsed = st.paused_accumulated + since;
            st.elapsed
        };
        self.emit(EngineEvent::Elapsed(elapsed));
    }

    fn emit(&self, e: EngineEvent) {
        let f = self.inner.on_event.lock().unwrap().clone();
        if let Some(f) = f {
            f(e);
        }
    }

    // MARK: live access (copies, under liveLock)

    /// Accumulated 16 kHz mono MIC samples.
    pub fn live_samples(&self) -> Vec<f32> {
        self.inner.live.lock().unwrap().mic.clone()
    }

    /// Accumulated 16 kHz mono SYSTEM samples.
    pub fn system_samples(&self) -> Vec<f32> {
        self.inner.live.lock().unwrap().system.clone()
    }

    pub fn live_mic_count(&self) -> usize {
        self.inner.live.lock().unwrap().mic.len()
    }

    pub fn live_mic_slice(&self, from: isize) -> Vec<f32> {
        slice_from(&self.inner.live.lock().unwrap().mic, from)
    }

    pub fn live_system_count(&self) -> usize {
        self.inner.live.lock().unwrap().system.len()
    }

    pub fn live_system_slice(&self, from: isize) -> Vec<f32> {
        slice_from(&self.inner.live.lock().unwrap().system, from)
    }

    // MARK: files

    /// Transient session audio: `ember_platform::paths::rec_dir()` (`~/Library/Caches/<dir>/rec`).
    pub fn recordings_dir() -> PathBuf {
        ember_platform::paths::rec_dir()
    }

    /// Delete everything inside the rec dir and the legacy `Application Support/<dir>/recordings`
    /// (directories kept). Call on launch and on terminate. The legacy dir is only touched in
    /// the prod flavor (dev never shares paths with the installed Ember anyway).
    pub fn purge_recordings() {
        let mut dirs = vec![Self::recordings_dir()];
        if ember_platform::flavor::flavor() == ember_platform::flavor::Flavor::Prod {
            dirs.push(ember_platform::paths::legacy_recordings_dir());
        }
        for dir in dirs {
            purge_dir(&dir);
        }
    }
}

/// Remove every item of `dir` (files and subdirectories), keeping `dir` itself.
pub(crate) fn purge_dir(dir: &Path) {
    let Ok(items) = std::fs::read_dir(dir) else { return };
    for item in items.flatten() {
        let p = item.path();
        let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let _ = if is_dir { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::av::host_time_for_seconds;
    use crate::mixer::AudioMixer;

    impl RecordingEngine {
        /// What a successful mic start does for buffer acceptance.
        fn accept_mic_now(&self) {
            self.inner.accept_epoch.store(self.inner.mic_epoch.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }

    fn lab() -> PathBuf {
        let d = PathBuf::from("/Users/kslff/ember-rs-lab/Audio").join(format!("engine-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sine(n: usize, rate: f64, hz: f64, amp: f32) -> Vec<f32> {
        (0..n).map(|i| (2.0 * std::f64::consts::PI * hz * i as f64 / rate).sin() as f32 * amp).collect()
    }

    /// Drives the real mic chain with synthetic 48 kHz stereo buffers: 48 kHz CAF written and
    /// read back, 16 kHz stream == a reference AVAudioConverter run, timeline + levels.
    #[test]
    fn synthetic_mic_chain() {
        let dir = lab();
        let engine = RecordingEngine::new();
        let mic_path = dir.join("TEST-mic.caf");
        engine.inner.mic_file.lock().unwrap().file = Some(AudioFile::create(&mic_path, &engine.inner.mic_format).unwrap());
        engine.inner.live.lock().unwrap().begin();
        engine.accept_mic_now();

        let in_fmt = Format::float32(48000.0, 2).unwrap();
        let signal = sine(48000, 48000.0, 440.0, 0.5);
        let right = sine(48000, 48000.0, 220.0, 0.25);
        let base = 500.0;
        for (k, (l, r)) in signal.chunks(512).zip(right.chunks(512)).enumerate() {
            let buf = PcmBuffer::from_channels(&in_fmt, &[l, r]).unwrap();
            // Constant host → offset 0 → never padded: isolates the conversion chain.
            let _ = k;
            engine.on_mic_buffer(&buf, host_time_for_seconds(base));
        }
        engine.inner.mic_file.lock().unwrap().file = None; // finalize CAF

        // Reference: an independent AVAudioConverter fed the same chunks with the same pattern.
        let reference = {
            let conv = Converter::new(&in_fmt, &Format::float32(16000.0, 1).unwrap()).unwrap();
            let mut out = Vec::new();
            for (l, r) in signal.chunks(512).zip(right.chunks(512)) {
                let buf = PcmBuffer::from_channels(&in_fmt, &[l, r]).unwrap();
                let o = PcmBuffer::new(&Format::float32(16000.0, 1).unwrap(), (512.0 / 3.0 + 16.0) as u32).unwrap();
                assert!(conv.convert_streaming(&o, &buf));
                out.extend_from_slice(o.channel(0).unwrap());
            }
            out
        };
        let live = engine.live_samples();
        assert_eq!(live, reference, "16 kHz stream must equal AVAudioConverter bit-for-bit");
        assert!((15800..=16200).contains(&live.len()), "len {}", live.len());

        // 48 kHz CAF: Float32 mono, ~1 s, read back.
        let f = AudioFile::open(&mic_path).unwrap();
        assert_eq!(f.file_format().sample_rate(), 48000.0);
        assert_eq!(f.file_format().channel_count(), 1);
        assert!((47000..=48100).contains(&f.length()), "len {}", f.length());
        let back16 = AudioMixer::decode_16k_mono(&mic_path).unwrap();
        assert!((15900..=16100).contains(&back16.len()));

        // Levels: 15-slot FIFO of meter(rms(ch0)).
        let lv = engine.levels();
        let expect = AudioLevel::meter(AudioLevel::rms(&signal[signal.len() - 512..]));
        assert!(lv.iter().all(|&v| v > 0.0));
        assert!((lv[LEVEL_BARS - 1] - expect).abs() < 0.05);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mic_and_system_share_timeline() {
        let engine = RecordingEngine::new();
        engine.inner.live.lock().unwrap().begin();
        engine.accept_mic_now();
        let in_fmt = Format::float32(48000.0, 1).unwrap();
        // System first (anchor), mic buffer 2 s later → mic padded with 32000 zeros.
        engine.append_system_live(&[0.3; 1600], host_time_for_seconds(100.0));
        let buf = PcmBuffer::from_channels(&in_fmt, &[&sine(4800, 48000.0, 300.0, 0.4)]).unwrap();
        engine.inner.mic_file.lock().unwrap().file = None;
        engine.on_mic_buffer(&buf, host_time_for_seconds(102.0));
        assert_eq!(engine.live_system_count(), 1600);
        let n = engine.live_mic_count();
        assert!(n > 32000 && n <= 32000 + 1616, "n={n}");
        assert!(engine.live_mic_slice(0)[..32000].iter().all(|&s| s == 0.0));
        assert_eq!(engine.live_mic_slice(32000).len(), n - 32000);
        assert!(engine.live_system_slice(1600).is_empty());
    }

    /// After pause/stop no mic buffer is accepted any more, although the unit stops on the
    /// mic queue asynchronously; queued mic ops run in request order.
    #[test]
    fn mic_buffers_dropped_after_stop_request() {
        let engine = RecordingEngine::new();
        engine.inner.live.lock().unwrap().begin();
        let fmt = Format::float32(48000.0, 1).unwrap();
        let buf = PcmBuffer::from_channels(&fmt, &[&[0.25; 480]]).unwrap();
        // Nothing started yet → rejected.
        engine.on_mic_buffer(&buf, host_time_for_seconds(10.0));
        assert_eq!(engine.live_mic_count(), 0);
        engine.accept_mic_now();
        engine.on_mic_buffer(&buf, host_time_for_seconds(10.0));
        let n = engine.live_mic_count();
        assert!(n > 0);
        let gen_before = engine.inner.retry_gen.load(Ordering::SeqCst);
        engine.cancel_retry_and_stop_mic();
        assert_eq!(engine.inner.retry_gen.load(Ordering::SeqCst), gen_before + 1);
        engine.on_mic_buffer(&buf, host_time_for_seconds(10.01));
        assert_eq!(engine.live_mic_count(), n);
        // The queued stop has run once a later sync op returns (serial queue order).
        let probe = engine.clone();
        engine.inner.mic_queue.exec_sync(move || assert!(!probe.inner.mic.lock().unwrap().is_running()));
        // A start requested before that stop (older epoch) is skipped without touching CoreAudio.
        let stale = engine.inner.mic_epoch.load(Ordering::SeqCst) - 1;
        engine.start_mic_op(MIC_RETRIES, stale);
        assert!(!engine.inner.mic.lock().unwrap().is_running());
        assert_ne!(
            engine.inner.accept_epoch.load(Ordering::SeqCst),
            engine.inner.mic_epoch.load(Ordering::SeqCst),
            "buffers stay rejected"
        );
    }

    #[test]
    fn state_machine_without_capture() {
        let engine = RecordingEngine::new();
        assert_eq!(engine.status(), RecordingStatus::Idle);
        assert_eq!(engine.levels(), [0.0; LEVEL_BARS]);
        // Not recording → stop returns current URLs, pause/resume are no-ops.
        assert_eq!(engine.stop(), (None, None));
        engine.pause();
        engine.resume();
        assert_eq!(engine.status(), RecordingStatus::Idle);
        engine.reset();
        assert_eq!(engine.elapsed(), 0.0);
    }

    #[test]
    fn purge_dir_keeps_directory() {
        let dir = PathBuf::from("/Users/kslff/ember-rs-lab/Audio").join(format!("purge-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a-mic.caf"), b"x").unwrap();
        std::fs::write(dir.join("sub/b"), b"x").unwrap();
        purge_dir(&dir);
        assert!(dir.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

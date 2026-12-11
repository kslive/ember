//! Dev-flavor-only memory-bench hooks (`rust/scripts/mem-bench.sh`), compiled out of `prod`:
//! * `EMBER_BENCH_MARKS=<file>` — bench mode: the `mark:<label>` dev action (and every processing
//!   stage change seen by `wait:idle`) appends `<label> <unix seconds>`; the real call detector
//!   runs but its events are dropped, so a call on the bench Mac can never auto-start a recording.
//! * `EMBER_BENCH_AUDIO="<mic.wav>|<sys.wav>"` — the recorder plays these 16 kHz WAVs as the mic and
//!   system tracks at `EMBER_BENCH_SPEED`× real time (default 4) instead of opening the microphone /
//!   process tap, so record → transcribe → summarize cycles run unattended and prompt-free.
//! * `EMBER_BENCH_DEEPSEEK="http://127.0.0.1:<port>"` — DeepSeek requests go to that (mock) server
//!   with a placeholder key; never the real API.

use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ember_app::model::AppModel;
use ember_app::services::{CallDetectApi, Listener, PlatformApi, RecorderApi, Services};
use ember_audio::{AudioLevel, AudioMixer, CallEvent, EngineEvent, LEVEL_BARS};
use ember_core::{RecordingStatus, TranscriptSource};
use ember_platform::calendar::Access;
use ember_platform::notify::AuthStatus;
use ember_summary::{CloudClient, CloudProvider, SummaryService};

/// Applies the `EMBER_BENCH_*` overrides to the startup services.
pub fn apply(services: &mut Services) {
    if std::env::var_os("EMBER_BENCH_MARKS").is_some() {
        let real = std::mem::replace(&mut services.call_detect, Arc::new(MutedCallDetect(None)));
        services.call_detect = Arc::new(MutedCallDetect(Some(real)));
    }
    if let Ok(spec) = std::env::var("EMBER_BENCH_AUDIO") {
        let (mic, sys) = spec.split_once('|').unwrap_or((spec.as_str(), spec.as_str()));
        let speed = std::env::var("EMBER_BENCH_SPEED").ok().and_then(|s| s.parse().ok()).filter(|s: &f64| *s > 0.0).unwrap_or(4.0);
        services.recorder = Arc::new(BenchRecorder::new(
            ember_asr::load_samples_16k(mic.as_ref()),
            ember_asr::load_samples_16k(sys.as_ref()),
            speed,
        ));
    }
    if let Ok(base) = std::env::var("EMBER_BENCH_DEEPSEEK") {
        services.summary = Arc::new(SummaryService::with_client(CloudClient::with_base(base)));
        services.platform = Arc::new(BenchPlatform);
    }
}

/// `mark:<label>` → one line in `$EMBER_BENCH_MARKS`.
pub fn mark(label: &str) {
    let Some(path) = std::env::var_os("EMBER_BENCH_MARKS") else { return };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{label} {now:.3}");
    }
}

/// `relief` dev action: `malloc_zone_pressure_relief(NULL, 0)` (what the system runs under memory
/// pressure) — measures how much of the footprint is free-but-dirty malloc pages.
pub fn relieve() -> usize {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: NULL zone = all zones; goal 0 = release as much as possible.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) }
}

thread_local! {
    static LAST_STAGES: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Marks `stage:<stages>` whenever the set of processing stages changes (`wait:idle` polls this).
pub fn note_stages(model: &AppModel) {
    let mut stages: Vec<&str> = model.processing_stages().values().map(|p| p.stage.raw_value()).collect();
    stages.sort_unstable();
    let now = if stages.is_empty() { "none".to_string() } else { stages.join("+") };
    let changed = LAST_STAGES.with(|l| {
        let mut l = l.borrow_mut();
        let changed = *l != now;
        *l = now.clone();
        changed
    });
    if changed {
        mark(&format!("stage:{now}"));
    }
}

/// The real call detector with its events dropped (bench runs must never auto-record a call).
struct MutedCallDetect(Option<Arc<dyn CallDetectApi>>);

impl CallDetectApi for MutedCallDetect {
    fn set_listener(&self, _listener: Listener<CallEvent>) {
        if let Some(real) = &self.0 {
            real.set_listener(Arc::new(|_| {}));
        }
    }
    fn start(&self) {
        if let Some(real) = &self.0 {
            real.start();
        }
    }
    fn stop(&self) {
        if let Some(real) = &self.0 {
            real.stop();
        }
    }
    fn call_active(&self) -> bool {
        false
    }
}

/// Prompt-free platform with a placeholder DeepSeek key (only ever sent to the bench mock).
struct BenchPlatform;

impl PlatformApi for BenchPlatform {
    fn notification_status(&self, done: Box<dyn FnOnce(AuthStatus) + Send>) {
        done(AuthStatus::Denied);
    }
    fn request_notification_authorization(&self, done: Box<dyn FnOnce(bool) + Send>) {
        done(false);
    }
    fn post_notification(&self, _title: &str, _body: &str) {}
    fn install_notification_presentation(&self) {}
    fn calendar_access(&self) -> Access {
        Access::Denied
    }
    fn request_calendar_access(&self, done: Box<dyn FnOnce(bool) + Send>) {
        done(false);
    }
    fn launch_at_login_state(&self) -> (bool, bool) {
        (false, false)
    }
    fn calendar_event_title(&self, _at: SystemTime) -> Option<String> {
        None
    }
    fn set_launch_at_login(&self, _on: bool) -> bool {
        false
    }
    fn cloud_key(&self, provider: CloudProvider) -> Option<String> {
        (provider == CloudProvider::DeepSeek).then(|| "sk-bench-mock".into())
    }
}

/// Capture from two in-memory 16 kHz tracks, released at `speed` × real time; stop writes the
/// CAF files the real engine would. While recording, a 50 ms ticker feeds the equalizer like the
/// engine's mic callback: FIFO of `meter(rms)` of the last 50 ms (max of mic and system).
struct BenchRecorder(Arc<Rec>);

struct Rec {
    mic: Vec<f32>,
    sys: Vec<f32>,
    speed: f64,
    rec_dir: PathBuf,
    state: Mutex<RecState>,
    levels: Mutex<[f64; LEVEL_BARS]>,
    /// Bumped by start/stop/reset: a ticker exits once its generation is stale.
    ticker_gen: AtomicU64,
    listener: Mutex<Option<Listener<EngineEvent>>>,
}

#[derive(Default)]
struct RecState {
    status: Option<RecordingStatus>,
    meeting_id: Option<String>,
    started: Option<Instant>,
    paused_total: Duration,
    paused_at: Option<Instant>,
    frozen_elapsed: Option<f64>,
}

impl RecState {
    fn elapsed(&self) -> f64 {
        if let Some(f) = self.frozen_elapsed {
            return f;
        }
        let Some(start) = self.started else { return 0.0 };
        let paused = self.paused_total + self.paused_at.map(|p| p.elapsed()).unwrap_or_default();
        start.elapsed().saturating_sub(paused).as_secs_f64()
    }
}

const LEVEL_TICK: Duration = Duration::from_millis(50);

impl BenchRecorder {
    fn new(mic: Vec<f32>, sys: Vec<f32>, speed: f64) -> Self {
        BenchRecorder(Arc::new(Rec {
            mic,
            sys,
            speed,
            rec_dir: ember_platform::paths::rec_dir(),
            state: Mutex::new(RecState::default()),
            levels: Mutex::new([0.0; LEVEL_BARS]),
            ticker_gen: AtomicU64::new(0),
            listener: Mutex::new(None),
        }))
    }
}

impl Rec {
    fn emit(&self, e: EngineEvent) {
        let l = self.listener.lock().unwrap().clone();
        if let Some(l) = l {
            l(e);
        }
    }

    fn set_status(&self, st: RecordingStatus) {
        self.state.lock().unwrap().status = Some(st);
        self.emit(EngineEvent::Status(st));
    }

    fn available(&self, source: TranscriptSource) -> &[f32] {
        let s = self.state.lock().unwrap();
        if s.meeting_id.is_none() {
            return &[];
        }
        let n = (s.elapsed() * self.speed * 16000.0) as usize;
        let track = if source == TranscriptSource::System { &self.sys } else { &self.mic };
        &track[..n.min(track.len())]
    }

    /// `meter(rms)` of the last `LEVEL_TICK` of released audio of `source`.
    fn recent_meter(&self, source: TranscriptSource) -> f64 {
        let a = self.available(source);
        let n = (LEVEL_TICK.as_secs_f64() * self.speed * 16000.0) as usize;
        AudioLevel::meter(AudioLevel::rms(&a[a.len().saturating_sub(n)..]))
    }

    fn clear_levels(&self) {
        *self.levels.lock().unwrap() = [0.0; LEVEL_BARS];
        self.emit(EngineEvent::Levels([0.0; LEVEL_BARS]));
    }

    fn start_ticker(self: &Arc<Self>) {
        let my_gen = self.ticker_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            for tick in 1u64.. {
                std::thread::sleep(LEVEL_TICK);
                let Some(rec) = weak.upgrade() else { return };
                if rec.ticker_gen.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                let elapsed = {
                    let s = rec.state.lock().unwrap();
                    if s.status != Some(RecordingStatus::Recording) {
                        continue;
                    }
                    s.elapsed()
                };
                let v = rec.recent_meter(TranscriptSource::Mic).max(rec.recent_meter(TranscriptSource::System));
                let levels = {
                    let mut l = rec.levels.lock().unwrap();
                    l.rotate_left(1);
                    l[LEVEL_BARS - 1] = v;
                    *l
                };
                rec.emit(EngineEvent::Levels(levels));
                // The engine's 200 ms ticker (`RecordingEngine::tick`).
                if tick % 4 == 0 {
                    rec.emit(EngineEvent::Elapsed(elapsed));
                }
            }
        });
    }
}

impl RecorderApi for BenchRecorder {
    fn set_listener(&self, listener: Listener<EngineEvent>) {
        *self.0.listener.lock().unwrap() = Some(listener);
    }
    fn request_mic_permission(&self) -> bool {
        true
    }
    fn start(&self, meeting_id: &str) -> Result<(), String> {
        *self.0.state.lock().unwrap() =
            RecState { meeting_id: Some(meeting_id.to_string()), started: Some(Instant::now()), ..Default::default() };
        self.0.set_status(RecordingStatus::Recording);
        self.0.start_ticker();
        Ok(())
    }
    fn pause(&self) {
        self.0.state.lock().unwrap().paused_at = Some(Instant::now());
        self.0.set_status(RecordingStatus::Paused);
    }
    fn resume(&self) {
        {
            let mut s = self.0.state.lock().unwrap();
            if let Some(p) = s.paused_at.take() {
                s.paused_total += p.elapsed();
            }
        }
        self.0.set_status(RecordingStatus::Recording);
    }
    fn stop(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        let r = &self.0;
        let id = {
            let mut s = r.state.lock().unwrap();
            if !matches!(s.status, Some(RecordingStatus::Recording | RecordingStatus::Paused)) {
                return (None, None);
            }
            s.frozen_elapsed = Some(s.elapsed());
            s.meeting_id.clone().unwrap_or_default()
        };
        r.ticker_gen.fetch_add(1, Ordering::SeqCst);
        let _ = std::fs::create_dir_all(&r.rec_dir);
        let mic = AudioMixer::write_samples_16k(r.available(TranscriptSource::Mic), &r.rec_dir.join(format!("{id}-mic.caf")));
        let sys = AudioMixer::write_samples_16k(r.available(TranscriptSource::System), &r.rec_dir.join(format!("{id}-sys.caf")));
        r.clear_levels();
        r.set_status(RecordingStatus::Completed);
        (mic, sys)
    }
    fn reset(&self) {
        self.0.ticker_gen.fetch_add(1, Ordering::SeqCst);
        *self.0.state.lock().unwrap() = RecState::default();
        self.0.clear_levels();
        self.0.set_status(RecordingStatus::Idle);
    }
    fn status(&self) -> RecordingStatus {
        self.0.state.lock().unwrap().status.unwrap_or(RecordingStatus::Idle)
    }
    fn elapsed(&self) -> f64 {
        self.0.state.lock().unwrap().elapsed()
    }
    fn levels(&self) -> [f64; LEVEL_BARS] {
        *self.0.levels.lock().unwrap()
    }
    fn live_samples(&self) -> Vec<f32> {
        self.0.available(TranscriptSource::Mic).to_vec()
    }
    fn system_samples(&self) -> Vec<f32> {
        self.0.available(TranscriptSource::System).to_vec()
    }
    fn live_count(&self, source: TranscriptSource) -> usize {
        self.0.available(source).len()
    }
    fn live_slice(&self, source: TranscriptSource, from: usize) -> Vec<f32> {
        self.0.available(source).get(from..).map(<[f32]>::to_vec).unwrap_or_default()
    }
    fn recordings_dir(&self) -> PathBuf {
        self.0.rec_dir.clone()
    }
    fn purge_recordings(&self) {
        let _ = std::fs::remove_dir_all(&self.0.rec_dir);
    }
}

# ember-audio — API (T12, owner: Audio)

Port of `Services/Audio/*`, `Core/Audio/*`, `Services/CallDetect/*` (Ember 1.7.1). Spec: `docs/rust-port/specs/05-audio-calldetect.md`.
All handles are `Clone + Send + Sync`; callbacks fire on audio/worker threads — hop to main with `ember_platform::main_thread::run_on_main`.

## RecordingEngine (`ember_audio::RecordingEngine`)
```rust
let engine = RecordingEngine::new();
engine.set_on_event(Some(Arc::new(|e: EngineEvent| { /* run_on_main → update UI */ })));
// EngineEvent::Status(RecordingStatus) | Levels([f64; 15]) | Elapsed(f64 seconds)

RecordingEngine::mic_authorized() -> bool                 // no prompt
RecordingEngine::request_mic_permission() -> bool         // BLOCKING, may prompt; call off main
engine.start(meeting_id: &str) -> Result<(), EngineError> // only from Idle/Completed (else no-op Ok)
engine.pause(); engine.resume();                          // pause stops ONLY the mic; system tap keeps running
engine.stop() -> (Option<PathBuf> /*mic*/, Option<PathBuf> /*sys*/) // Completed; levels zeroed; elapsed kept
engine.reset();                                           // Idle, elapsed 0, URLs/accumulators cleared
engine.status() -> RecordingStatus; engine.levels() -> [f64; 15]; engine.elapsed() -> f64
engine.mic_url() / engine.system_url() -> Option<PathBuf>  // system_url None = tap failed → mic-only session
// live 16 kHz mono, one shared host-clock timeline (copies):
engine.live_samples() / system_samples() -> Vec<f32>
engine.live_mic_count() / live_system_count() -> usize
engine.live_mic_slice(from: isize) / live_system_slice(from: isize) -> Vec<f32> // empty if out of range
RecordingEngine::recordings_dir() -> PathBuf  // ember_platform::paths::rec_dir()
RecordingEngine::purge_recordings()           // call on launch AND applicationWillTerminate
```
- Files: `<rec_dir>/<meetingId>-mic.caf`, `<meetingId>-sys.caf` (CAF LPCM Float32 48 kHz mono). `meetingId` = uppercase UUID string, as Swift.
- `start` fails only on dir creation / mic-file creation (`EngineError::{CreateDir, MicFile}`); status returns to Idle and the app shows `toast.recFailed`. Mic start failures are retried 8 × 0.4 s silently.
- Mic device: `ember.micDevice` (NSUserDefaults, "" = default) → default input → first non-aggregate input. Override source: `set_preferred_mic_uid_source(Arc<dyn Fn() -> Option<String>>)`.
- Threading: `start()` blocks only for its own mic start (~50 ms; the first ever start can also block on the System-Audio-Recording TCC prompt inside `AudioDeviceStart`, as in Swift). `pause/resume/stop`/device-lost never wait on CoreAudio: the AUHAL start/stop runs on the serial queue `com.kslff.ember.mic`. After `pause()`/`stop()` return no further mic samples are appended.
- System audio arrives only once something has played since the tap was built (the timeline pads the gap with zeros).
- `Levels` fire on the mic RT thread at the mic callback rate (~94 Hz); no updates while the mic is not running.
- `Elapsed` fires every 0.2 s while recording (excludes paused time).
- Test hooks (also used by synthetic tests): `on_mic_buffer(&PcmBuffer, host)`, `append_system_live(&[f32], host)`.

## CallDetectService (`ember_audio::CallDetectService`)
```rust
let cd = CallDetectService::new();
cd.set_on_event(Some(Arc::new(|e: CallEvent| { /* run_on_main */ })));
// CallEvent::CallActive(bool) | CallStart | CallEnd
cd.start();   // idempotent; 1 s polling thread (always on, started at AppModel init)
cd.stop();
cd.call_active() -> bool
CallDetectService::step(&CallDetectState, &BTreeSet<pid_t>, start, stop) -> (CallDetectState, CallDetectEvent) // pure
CallDetectService::{external_input_pids, process_name, is_process_alive, ignores_bundle_id}
consts: START_DEBOUNCE_SECONDS = 3, STOP_DEBOUNCE_SECONDS = 8, PHANTOM_AUTO_SECONDS = 25.0
```
App reactions (AppModel.swift:179-187, 471-541), to implement in ember-app:
- `CallStart` → if status ∉ {Starting, Recording, Paused} → `startRecording(auto: true)`; set `autoStarted` only after `engine.start` succeeds.
- `CallEnd` → only if recording-active AND `autoStarted` → stop with discardIfPhantom: if `engine.elapsed() < PHANTOM_AUTO_SECONDS` → delete mic+sys files, `engine.reset()`, clear ids/title, unload transcription, toast `toast.autoDiscarded`; else normal stop.
- The detector's `CallEnd` also fires for sessions the app ignored (manual recording) — the guard above handles it.

## Devices / levels / mixer
```rust
AudioDevices::{all, inputs, outputs, device_id_for_uid, is_real_hardware_input, hardware_input_id(Option<&str>),
               resolve_pin, default_input_id, default_output_id, default_input_uid, default_output_uid}
AudioDeviceInfo { id: u32, uid: String, name: String, has_input: bool, has_output: bool }
AudioDeviceMonitor::new(); m.set_on_change(Some(Arc<dyn Fn()>)); m.start(); m.stop();   // fires on main queue
// Settings pickers (AudioDevicesModel): reload inputs()/outputs() on every on_change. `ember.systemDevice` has NO capture effect (1:1).
AudioLevel::{rms, peak, meter /* min(1, 3·√rms) */, leading_silence(samples, threshold, lead_in), DEFAULT_LEAD_IN}; LEVEL_BARS = 15
AudioMixer::{mix(mic, sys, out_m4a) -> Option<PathBuf> /*blocking*/, mix_samples, write_samples_16k, decode_16k_mono, encode_m4a}
```
## Low level
`av::{Format, PcmBuffer, Converter, AudioFile}` (AVFAudio wrappers; resampling is AVAudioConverter only), `mic::MicCapture`, `tap::{SystemAudioTap, is_available, AGGREGATE_NAME, key}`, `timeline::LiveTimeline`.

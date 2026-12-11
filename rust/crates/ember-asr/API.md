# ember-asr — API (for app agents)

Ports `Modules/Services/Transcription/*` and the transcription parts of `App/Sources/AppModel.swift`
(live loops, final pass). Swift `async` → blocking calls: **never call them on the main thread**.
Whisper internals: [`src/whisper/API.md`](src/whisper/API.md) (owner: Whisper agent); the app only needs
the service below.

Build: links sherpa-onnx statically from `SHERPA_ONNX_LIB_DIR` (set in `rust/.cargo/config.toml`),
prepared by `crates/ember-asr/scripts/prepare-sherpa-libs.sh` (Ember's own sha256-pinned libs).

## TranscriptionService (`ember_asr::TranscriptionService`, `Clone + Send + Sync`)

| Swift | Rust |
|---|---|
| `init()` | `TranscriptionService::new()` (standard paths) / `with_locations(ModelLocations::rooted(dir))` |
| `@Published status` | `status() -> TranscriptionStatus { Idle, Loading, Ready, Transcribing, Error(String) }` |
| `@Published states` | `states() -> HashMap<String, ModelDownloadState>` |
| change notifications | `set_listener(Arc<dyn Fn(TranscriptionEvent)>)`; `TranscriptionEvent::{Status(s), States(map)}` — called under the service lock: hop to main (`run_on_main`), never call the service synchronously from the listener |
| `isReady` | `is_ready()`; also `loaded_model()` |
| `refreshStates()` / `isDownloaded(_)` / `isDownloading` | `refresh_states()` / `is_downloaded(id)` / `is_downloading()` |
| `startDownload` / `cancelDownload` / `cancelAllDownloads` / `delete` | same names, snake_case; non-blocking (download runs on its own thread) |
| `ensureLoaded(model:)` | `ensure_loaded(id)` — blocks until loaded / failed / superseded |
| `unload()` | `unload()` (no-op while `Transcribing`) |
| `requestAbort` / `clearAbort` / `abortRequested` | `request_abort()` / `clear_abort()` / `abort_requested()` |
| `hasInFlightWork` (static) | `TranscriptionService::has_in_flight_work()` / `ember_asr::has_in_flight_work()` — quit drain: poll until false (Swift: ≤ 80 polls) before `exit` |
| `transcribeSamples(_:meetingId:language:strict:interruptible:)` | `transcribe_samples(&[f32], meeting_id, Option<&str>, strict, interruptible) -> Vec<TranscriptSegment>` |
| `transcribe(url:meetingId:language:strict:)` | `transcribe_url(&Path, meeting_id, Option<&str>, strict)` (mixed-file fallback) |
| `makeTinyASRLiveStream(meetingId:)` | `make_tinyasr_live_stream(meeting_id) -> Result<Option<TinyASRLiveStream>, TinyASRError>` |
| static filters | `clean_text`, `has_speech`, `is_hallucination`, `collapse_repeats`, `decode_options`, `giga_chunks`, `giga_utterances` |

Segments carry `source = Unknown`; callers set `source`.

## Live transcription (`ember_asr::live`)

Implement `LiveHost` (capture counts/slices from `RecordingEngine`, `is_recording_active`,
`is_capturing` = `engine.status == .recording`, `is_current_recording(id)`, `set_live_segments`,
`update_live_overlay`, `report_tinyasr_live_failure` → private log + `toast.tinyASRLiveFailed`).

`startLiveLoop`: set `liveSegments = []`, then on a worker thread
`live::run_live_loop(&service, &host, meeting_id, &cancel)`; stop = `cancel.cancel()` and join
(`ember_asr::Cancel` = Swift task cancellation). It loads the selected model, then runs the growing
window loop (Whisper/GigaAM: 1.8–4 s adaptive tick, peak gate 0.02, 30 s force-confirm) or the
TinyASR streaming loop (two helper processes, 3200-sample blocks every 100 ms, overlay every 1.8 s).
Helpers: `live::advance_live`, `LiveState`, `whisper_lang()`, `peak`, `leading_silence`, `SILENCE_PEAK`.

## Final pass (`ember_asr::final_pass`) — inside `AppModel.process`

1. `let (mic, sys) = final_pass::transcribe_channels(&service, &mic16k, &sys16k, id, &lang)`
   (ensureLoaded + clearAbort + concurrent per-channel interruptible passes).
2. requeue check (`service.abort_requested()` etc. — app logic).
3. `final_pass::choose_final(engine, live_with_speech, &mic, &sys) -> FinalChoice { segments, final_source, live_len, repass_len }`.
4. If empty: mix (ember-audio `AudioMixer`) → `service.transcribe_url(..., strict: false)`.
5. `final_pass::tinyasr_error_toast(&service) -> Option<String>` → error toast with the raw message.
6. save, cleanup, summary, `service.unload()` if not recording.

## TinyASR (`ember_asr::tinyasr`, `TinyASRLiveStream`)

`assets()`, `installed(dir)`, `has_cached_weights(dir)`, `reuse_verified`, `prepare`, `segments`,
`live_updates`, `model_arguments`, `live_stream`, `transcribe` (file mode).
`TinyASRLiveStream::{new, push(&[f32]) (≤ 5120 samples, blocking ≤ 8 s), stop(), pcm_frame}`;
`TinyASRLiveUpdate { committed, partial }`.

## Audio

`ember_asr::load_samples_16k(&Path) -> Vec<f32>` — AVAudioConverter path, bit-identical to Swift.

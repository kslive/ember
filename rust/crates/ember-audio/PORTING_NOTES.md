# ember-audio — porting notes

## Quirks kept as-is
- Mic: AUHAL HALOutput only, no hog mode / nominal-rate change, client format only on output scope bus 1, output bus disabled; device = `ember.micDevice` → default input → first non-aggregate input (excludes ALL aggregates); 8 retries × 0.4 s; no reaction to default-input changes while pinned; device-lost listener on the main queue, re-pin + retry only while Recording.
- System tap delivers nothing until some process plays audio (then continuous buffers, zeros in silence) — the timeline pads the gap; "system first samples @ N s" is the time of the first played sound.
- System tap: `CATapDescription(stereoGlobalTapButExcludeProcesses: [])`, private, unmuted; aggregate dict has exactly `name, uid, private, stacked, tapautostart, taps[{uid, drift}]` — no `master`/`subdevices` (unit test `tap::tests::aggregate_dict_keys`). Rebuild 0.4 s after a default-output change on serial queue `com.kslff.ember.systemtap`, same file; failed rebuild silently ends system capture; converter tails lost on rebuild. If `AVAudioConverter(tap→48k)` cannot be created the tap still runs with a nil converter (IO block returns early → empty -sys.caf, `system_url` set), as Swift.
- Converters: AVAudioConverter, one-shot input block then `.noDataNow` (streaming state kept), capacities `+32` (48 k file) / `+16` (16 k live); converter key `"<rate as Double>-<channels>"`. Verified bit-exact vs an independent AVAudioConverter run (`engine::tests::synthetic_mic_chain`).
- Timeline: first buffer of either channel anchors; `Int(max(0, sec·16000))` truncation via `AVAudioTime.seconds(forHostTime:)`; zero-fill only when `0 < gap < 16000·3600`; never trims.
- Pause stops only the mic (system file + accumulator keep running; 48 k mic file has no gap, 16 k mic timeline is zero-padded). Levels frozen on pause, zeroed on stop; `elapsed` kept until `reset`.
- `start` throws only on dir/mic-file creation; tap failure → `system_url = None`.
- Mic level = meter(rms(channel 0 of raw device buffer)); system level = meter(rms(48 k mono converted)); push `max(mic, lastSystem)` per mic buffer.
- Call detect: 1 s ticks, start 3 / stop 8, arming, pid continuity, speech-daemon names, empty helper list, `kill(pid,0)` liveness, self pid.
- `ember.systemDevice` is not read by capture.

## Deliberate, behavior-neutral deviations
- Threads instead of MainActor: the engine is a `Clone+Send+Sync` handle with internal locks; the 0.2 s ticker, 0.4 s mic retries (on the mic queue) and the 1 s call-detect poll run on small worker threads (cancel = generation bump; the mic retry checks its generation and starts the unit under the `mic` lock, and `stop()` bumps it under the same lock; worker-thread iterations run inside an autorelease pool) instead of main-run-loop timers. The call-detect thread keeps ticking during menu tracking, same as the Swift `.common` mode timer. Events are delivered via callbacks; the app hops to main.
- Swift's `push(level:)` hops to main asynchronously; here levels are updated under their own lock on the RT thread and an `EngineEvent::Levels` is emitted.
- The mic render target is a preallocated `AVAudioPCMBuffer` (4096 frames, regrown if a cycle needs more) instead of one allocation per callback; converter output buffers are still allocated per cycle like Swift.
- Call-detect own-app filter uses `ember_platform::flavor::identity()` (prod: bundle id == `com.kslff.ember`; dev: any `com.kslff.ember*`) instead of `Bundle.main.bundleIdentifier` (identical in the bundled prod app).
- `purge_recordings()` touches the legacy `Application Support/<dir>/recordings` only in the prod flavor.
- `AudioDevicesModel` (SwiftUI ObservableObject) is not ported here: the app reloads `AudioDevices::inputs()/outputs()` on `AudioDeviceMonitor` changes.
- `tap::is_available()` guards the 14.4 API (class lookup) and returns `TapError::Message` if missing.
- `AudioMixer::mix` is blocking (Swift `async`).

## Deliberate fixes (not parity)
- **Mic start/stop off the main thread.** Every AUHAL start/stop runs on the serial queue `com.kslff.ember.mic` in request order; `pause()`/`stop()`/`resume()` and device-lost never wait on CoreAudio (the initial `start()` waits for its own mic start via `exec_sync`, so the mic is still up before the tap exists, as in Swift). Ordering safety: `retry_gen` (cancel retries, checked under the `mic` lock) + `mic_epoch` (bumped synchronously by pause/stop/start-failure; queued starts from an older epoch are skipped and buffers are accepted only while `accept_epoch == mic_epoch`, so nothing lands after `stop()` returns). The Swift quirk "pause does not cancel a pending retry" is kept.
- **Pending tap vs. mic start (macOS 26).** A global tap aggregate with `tapautostart` stays pending in coreaudiod ("Starting tap after waiting for writers") until some process plays audio; while it is pending, coreaudiod defers the start of any other IO context of the process (our AUHAL mic on resume / device-lost / retry) until audio plays or a ~30 s timeout — observed as a 30 s main-thread freeze and a mic missing after resume. The mic start therefore runs inside `SystemAudioTap::while_not_waiting`: a tap whose IOProc never ran is torn down for the start and rebuilt into the same file (it had delivered nothing, so no data is lost). A running tap is untouched.
- Diagnostics: os_log notice (category `audio`) with frame count / RMS / peak of the first 3 and every 1000th mic buffer and system IO cycle, incl. the 16 kHz output (levels only).

## Not verifiable without permissions (verify in the bundled app)
Live AUHAL capture, process tap + aggregate creation, device-lost and output-change rebuild, TCC prompts. Code reviewed line-by-line against MicCapture.swift / SystemAudioTap.swift / RecordingEngine.swift.

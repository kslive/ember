# 05 — Audio capture, mixing, files, level metering, call detection

Source of truth: `native/` @ release/1.7.1. Paths below are relative to `native/`.
Files: `Modules/Services/Audio/Sources/{MicCapture,SystemAudioTap,RecordingEngine,AudioMixer,AudioService}.swift`,
`Modules/Core/Core/Sources/Audio/{AudioLevel,AudioDeviceMonitor,AudioDevices}.swift`,
`Modules/Services/CallDetect/Sources/CallDetectService.swift`, `Tests/{AudioMixerTests,CallDetectTests}.swift`,
plus consumers in `App/Sources/AppModel.swift`, `App/Sources/EmberApp.swift`, `Modules/Core/DesignSystem/Sources/Components/Equalizer.swift`.

`AudioService.swift` is a stub (`moduleName = "AudioService"`) and needs no port.

---

## 0. Overview / architecture

```
             ┌─ MicCapture (AUHAL HALOutput, input-only, device-pinned) ── RT thread ─┐
             │     each render: AVAudioPCMBuffer(float32 non-interleaved, HW rate/ch) │
RecordingEngine (MainActor)                                                          │
             │   onBuffer(buf, hostTime):                                            │
             │     ensureConverters → writeMic (→48k mono → <id>-mic.caf)            │
             │                      → accumulateLive (→16k mono → liveAccumulator)   │
             │                      → level = meter(rms(ch0)) → main: push(max(mic, lastSystemLevel))
             │                                                                       │
             └─ SystemAudioTap (CATapDescription global stereo tap → private aggregate → IOProc block) ─┐
                   each IO cycle: tap buf → 48k mono → <id>-sys.caf                                    │
                                          → level → main: lastSystemLevel                              │
                                          → 16k mono → engine.appendSystemLive(samples, host)          │
                                                                                                        │
liveAccumulator / systemAccumulator: two 16 kHz mono Float arrays on ONE timeline (shared host-clock anchor)
```

- Mic and system are **never mixed for the final transcript** — each is transcribed separately and merged
  (see transcription spec). `AudioMixer.mixSamples` (ducking mix) is used for the legacy file path
  `AudioMixer.mix` (AppModel.swift:755-758 fallback when no live samples) — comment says "LIVE transcript only"
  but in 1.7.1 the live loop transcribes mic and system separately too (AppModel.swift:283-289).
- No AVAudioEngine anywhere. No ScreenCaptureKit. No AVCaptureSession for capture (AVCaptureDevice is used
  only for the mic TCC authorization).
- Deployment target macOS 14.4 (Project.swift:16) — required by the process-tap API.

---

## 1. Permissions / entitlements

| Item | Value | Source |
|---|---|---|
| `NSMicrophoneUsageDescription` | "Ember needs access to your microphone to record meeting audio." | App/Resources/Info.plist:37-38 |
| `NSAudioCaptureUsageDescription` | "Ember needs to capture system audio to record what the other participants say." | Info.plist:27-28 |
| Entitlements | app-sandbox **false**; `device.audio-input` true; `device.microphone` true; cs.disable-library-validation; cs.allow-jit; network.client; personal-information.calendars | App/Resources/Ember.entitlements |

Mic permission (RecordingEngine.swift:58-71), AVFoundation:
- `micAuthorized()` = `AVCaptureDevice.authorizationStatus(for: .audio) == .authorized`.
- `requestMicPermission()`: `.authorized` → true; `.notDetermined` → `AVCaptureDevice.requestAccess(for: .audio, completionHandler:)` result; anything else (denied/restricted) → false.
- Called at every recording start (AppModel.swift:202). False → toast `toast.micDenied` (tone error), `autoStarted=false`, no recording.

System-audio permission: **no explicit request/check API is called.** The TCC prompt (kTCCServiceAudioCapture,
"System Audio Recording Only") is triggered implicitly by the first `AudioHardwareCreateProcessTap`/aggregate start.
If denied, the tap typically still creates but delivers silence (zeros) [INFERENCE: Apple behaviour, not handled in code].
If tap creation throws, recording proceeds mic-only (`systemURL = nil`, RecordingEngine.swift:136-141).
Rust port: the bundle must carry the same Info.plist keys; process must be the app bundle (TCC attributes by bundle id
`com.kslff.ember`; an ad-hoc signed Rust binary with a different code identity will get its own TCC entry).

---

## 2. Device enumeration — `AudioDevices` (Core/Sources/Audio/AudioDevices.swift)

All via CoreAudio `AudioObjectGetPropertyData` / `AudioObjectGetPropertyDataSize` on `kAudioObjectSystemObject`,
scope `kAudioObjectPropertyScopeGlobal`, element `kAudioObjectPropertyElementMain` unless noted.

- `all()` (:18-31): `kAudioHardwarePropertyDevices` → `[AudioDeviceID]`; map `info(for:)`, dropping nils.
- `info(for:)` (:107-114): name = `kAudioObjectPropertyName` (CFString), uid = `kAudioDevicePropertyDeviceUID` (CFString);
  either missing → skip. Channel counts = sum of `mNumberChannels` over the `AudioBufferList` returned by
  `kAudioDevicePropertyStreamConfiguration` with scope `kAudioObjectPropertyScopeInput` / `...ScopeOutput` (:127-137).
  Both 0 → skip. `AudioDeviceInfo{id, uid, name, hasInput: in>0, hasOutput: out>0}`.
- `inputs()` = hasInput; `outputs()` = hasOutput (order = HAL order). `deviceID(forUID:)`.
- `transportType` = `kAudioDevicePropertyTransportType` (UInt32, 0 on error).
- `isRealHardwareInput(id)` = transport != `kAudioDeviceTransportTypeAggregate` ('grup'). Purpose: never pin the mic
  to Ember's own private tap aggregate (would record silence). Note: excludes ALL aggregates incl. user-made ones.
- `hardwareInputID(preferUID:)` (:65-70): `real = inputs().filter(isRealHardwareInput)`;
  1) preferUID non-empty and found in real → its id; 2) default input (`kAudioHardwarePropertyDefaultInputDevice`)
  if contained in real; 3) `real.first`; else nil.
- `defaultInputID/defaultOutputID` return nil on error or `kAudioObjectUnknown` (0).
  `defaultInputUID/defaultOutputUID` exist (`defaultOutputUID` documented as aggregate main sub-device) but are
  **unused** in 1.7.1 (the aggregate dict does not set main/subdevices — see §4).

`AudioDeviceMonitor` (AudioDeviceMonitor.swift:8-44): `AudioObjectAddPropertyListenerBlock` on the system object for
`kAudioHardwarePropertyDevices`, `kAudioHardwarePropertyDefaultInputDevice`, `kAudioHardwarePropertyDefaultOutputDevice`,
queue = main; block dispatches `onChange` async on main. Only successfully-added listeners are remembered;
`stop()` removes with the same (addr, queue, block); deinit → stop.
`AudioDevicesModel` (:48-64): published `inputs`/`outputs`, reload on init and on every change (feeds Settings pickers).

Settings (SettingsStore.swift:30-31, 76-82, 126-127, 222-225):
- `ember.micDevice` (String, default "" = system default) — `preferredMicUID()` returns nil for "".
- `ember.systemDevice` (String, default "") — **stored and shown in Settings but never read by capture** (global tap
  always captures the full system mix). Port must keep the picker + key but no capture effect (1:1).
- Settings UI: `settings.recording.microphone` (default label `settings.recording.micDefault`) lists `devices.inputs`
  (includes aggregates!); `settings.recording.systemAudio` (`settings.recording.systemDefault`) lists outputs;
  note `settings.recording.micNote` (SettingsView.swift:809-815).

---

## 3. Microphone capture — `MicCapture` (MicCapture.swift)

API: AudioToolbox AUHAL. Equivalent to cpal's macOS input path.

### 3.1 Invariants (do NOT break — "passive / non-hijacking", :14-21)
- Use `kAudioUnitSubType_HALOutput`, NEVER `kAudioUnitSubType_VoiceProcessingIO`.
- NEVER set `kAudioDevicePropertyHogMode`; NEVER change `kAudioDevicePropertyNominalSampleRate`.
- Set client format ONLY on output scope of bus 1; never touch the hardware input scope.
- Output bus (0) disabled. Unit bound to INPUT device only ⇒ survives default-output changes (AirPods), unlike AVAudioEngine.

### 3.2 `start(deviceID: AudioDeviceID?)` (:49-106)
1. If a unit exists → `stop()`. Reset `didLogFirstBuffer`.
2. `AudioComponentFindNext(nil, {type: kAudioUnitType_Output, subType: kAudioUnitSubType_HALOutput, manuf: kAudioUnitManufacturer_Apple, flags 0, mask 0})` → nil ⇒ `Err.noComponent`.
3. `AudioComponentInstanceNew`.
4. `AudioUnitSetProperty(kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, element 1, UInt32 1)`;
   `(kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, element 0, UInt32 0)`.
5. `dev = deviceID ?? defaultInputID() ?? 0`; if dev != 0 → `kAudioOutputUnitProperty_CurrentDevice`, Global, 0.
   (If 0 the unit uses the system default input implicitly.) Log `start on device id N`.
6. Read HW format: `AudioUnitGetProperty(kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, element 1)` → ASBD.
   `rate = hw.mSampleRate > 0 ? hw.mSampleRate : 48000`; `ch = max(1, hw.mChannelsPerFrame)`.
7. Client format = Float32, **non-interleaved**, `rate`, `ch` channels (AVAudioFormat standard → ASBD:
   kAudioFormatLinearPCM, flags Float|Packed|NonInterleaved (native endian), bytesPerFrame=bytesPerPacket=4,
   framesPerPacket 1, bitsPerChannel 32). Set via `kAudioUnitProperty_StreamFormat`, `kAudioUnitScope_Output`, element 1.
   No resampling in the AU: delivered at device rate/channel count.
8. Input callback: `kAudioOutputUnitProperty_SetInputCallback`, Global, 0, `AURenderCallbackStruct{micRenderCallback, refCon=self}`.
9. `AudioUnitInitialize`, `AudioOutputUnitStart`. Install alive listener.
10. Any error in 4–9: `AudioUnitUninitialize`, `AudioComponentInstanceDispose`, unit=nil, format=nil, rethrow
    (`Err.os(stepName, OSStatus)` — names: new, enableInput, disableOutput, setDevice, getHWFormat, setClientFormat,
    setInputCallback, initialize, start).
- Buffer size: not set (device default IO buffer size; typically 512 frames @48k — [INFERENCE]).

### 3.3 Render callback (RT thread, :141-153, :162-170)
- Allocates a fresh `AVAudioPCMBuffer(format, frameCapacity: inNumberFrames)` per callback (Rust: preallocate an
  `AudioBufferList` of `ch` buffers sized to `kAudioDevicePropertyBufferFrameSize`/max frames; avoid RT allocation).
- `AudioUnitRender(au, flags, ts, bus 1, frames, abl)`; on `noErr`:
  - first time log `first mic buffer frames=N`;
  - `host = (ts.mFlags has kAudioTimeStampHostTimeValid && ts.mHostTime != 0) ? ts.mHostTime : mach_absolute_time()`;
  - `onBuffer(buf, host)`.
- Callback always returns `noErr`; render errors silently drop that cycle.

### 3.4 Device-lost handling (:117-138)
- After start, if dev != 0: `AudioObjectAddPropertyListenerBlock(dev, {kAudioDevicePropertyDeviceIsAlive, Global, Main}, main queue, block)`.
- Block: read `DeviceIsAlive` (UInt32); if read fails OR value 0 → `onDeviceLost()` (main thread).
- `stop()`: remove listener (same dev/addr/queue/block), then `AudioOutputUnitStop`, `AudioUnitUninitialize`, `AudioComponentInstanceDispose`.
- AUHAL does not auto-migrate; the engine rebuilds (§5.3).
- No listener for default-input change: a pinned mic stays on its device even if the user changes system default mid-recording.

---

## 4. System audio — `SystemAudioTap` (SystemAudioTap.swift)

CoreAudio process tap API (macOS 14.2+/14.4): `CATapDescription`, `AudioHardwareCreateProcessTap`,
`AudioHardwareCreateAggregateDevice`, `AudioDeviceCreateIOProcIDWithBlock`, `AudioDeviceStart`.

### 4.1 Formats
- `canonical` = Float32 non-interleaved, **48000 Hz, 1 ch** (on-disk file format; fixed so tap rebuilds don't change file format).
- `live16k` = Float32 non-interleaved, 16000 Hz, 1 ch.

### 4.2 `start(url:)` (:60-67)
1. `file = AVAudioFile(forWriting: url, settings: canonical.settings)` — `.caf` → CAF, LPCM float32 48k mono
   (settings dict: AVFormatIDKey=kAudioFormatLinearPCM, AVSampleRateKey=48000, AVNumberOfChannelsKey=1,
   AVLinearPCMBitDepthKey=32, AVLinearPCMIsFloatKey=true, AVLinearPCMIsNonInterleaved=true, BigEndian=false). Throws → caller treats as no system audio.
2. Under `stateLock`: `buildCoreAudio()`; then `installOutputListener()`.

### 4.3 `buildCoreAudioBody()` (:117-194)
1. `CATapDescription(stereoGlobalTapButExcludeProcesses: [])` — global stereo mixdown of ALL processes,
   **nothing excluded** (Ember itself plays no audio). `isPrivate = true`; `muteBehavior = .unmuted` (CATapMuteBehavior.unmuted — audio still plays to speakers).
   Rust/objc2: `CATapDescription` is an ObjC class in CoreAudio.framework (`initStereoGlobalTapButExcludeProcesses:` takes
   NSArray<NSNumber> of AudioObjectIDs; `setPrivate:`, `setMuteBehavior:` (0 = unmuted), `UUID` property).
2. `AudioHardwareCreateProcessTap(desc, &tapID)`; error → `TapError.os("create process tap", st)`.
3. Tap format: `AudioObjectGetPropertyData(tapID, {kAudioTapPropertyFormat, Global, Main})` → ASBD → AVAudioFormat
   (typically 48k/2ch float — [INFERENCE]; actual = default output's rate). Unsupported → `TapError.message("unsupported tap format")`.
   Create `converter` (tap→canonical) and `liveConverter` (tap→live16k) = `AVAudioConverter` (AudioToolbox `AudioConverterNew` equivalent; stereo→mono downmix + SRC).
4. Aggregate dict (CFDictionary; literal string keys = `kAudioAggregateDevice*Key` values):
   ```
   "name"          : "Ember System Tap"                 // kAudioAggregateDeviceNameKey
   "uid"           : <fresh UUID string>                // kAudioAggregateDeviceUIDKey
   "private"       : true                               // kAudioAggregateDeviceIsPrivateKey
   "stacked"       : false                              // kAudioAggregateDeviceIsStackedKey
   "tapautostart"  : true                               // kAudioAggregateDeviceTapAutoStartKey
   "taps"          : [ { "uid": <desc.uuid string>,     // kAudioAggregateDeviceTapListKey / kAudioSubTapUIDKey
                         "drift": true } ]              // kAudioSubTapDriftCompensationKey
   ```
   NOT set: `"master"` (main subdevice) and `"subdevices"` — keys are declared (`Key.main`, `Key.subDeviceList`) but unused.
   `AudioHardwareCreateAggregateDevice(dict, &aggregateID)`.
5. IOProc: `AudioDeviceCreateIOProcIDWithBlock(&procID, aggregateID, queue=nil, block)`; `AudioDeviceStart(aggregateID, procID)`.
6. On any throw: `teardownCoreAudio()` then rethrow.

### 4.4 IO block (RT HAL thread, :153-189)
For each cycle with `inInputData`:
1. `inBuf = AVAudioPCMBuffer(pcmFormat: tapFormat, bufferListNoCopy: inInputData)` (zero copy). Missing → skip.
2. `host` = inInputTime host time if `kAudioTimeStampHostTimeValid` && != 0 else `mach_absolute_time()`.
3. File path: out capacity = `frames * 48000/tapRate + 32`; one-shot converter input block (first call `.haveData` + buffer,
   subsequent `.noDataNow` — streaming converter keeps state across cycles); err → return (skip level+live as well).
   `file.write(from: out)` (errors ignored).
4. Level: if out.frameLength>0 → `onLevel(meter(rms(out ch0)))` (computed on the 48k MONO converted signal).
5. Live: if liveConverter & onLiveSamples: cap = `frames * 16000/tapRate + 16`, same one-shot pattern; if ok and n>0 →
   `onLiveSamples(Array(n samples), host)`.
- Note: the system tap is NOT paused by `RecordingEngine.pause()` — it keeps writing the file and the accumulator during pause.
- Silence: global tap delivers buffers continuously (zeros when nothing plays) in typical operation; the engine also tolerates
  bursty/gappy delivery via host-time padding (§5.4).

### 4.5 Output-device change → rebuild (:86-111)
- Listener: `AudioObjectAddPropertyListenerBlock(kAudioObjectSystemObject, {kAudioHardwarePropertyDefaultOutputDevice, Global, Main}, rebuildQueue, block)`;
  `rebuildQueue` = serial `DispatchQueue("com.kslff.ember.systemtap")`.
- Debounce: each notification cancels the pending work item and schedules a new one at **+0.4 s** on rebuildQueue.
- `performRebuild`: under stateLock; skip if `file == nil` or `isBuilding`; teardown + `try? build` (failure ⇒ system audio silently stops for rest of session). Same file stays open → file continues seamlessly (converters recreated; tail samples in old converter lost).

### 4.6 `stop()` / teardown (:69-84, :196-212)
- Remove output listener; `rebuildQueue.sync { cancel pending rebuild }`; under lock: teardown; `file = nil` (closes/finalizes CAF).
- Teardown order: `AudioDeviceStop(agg, proc)`, `AudioDeviceDestroyIOProcID`; `AudioHardwareDestroyAggregateDevice`; `AudioHardwareDestroyProcessTap`; drop converters.
- `deinit` calls stop (no orphan aggregates/taps — orphans could make call detection false-positive).

---

## 5. RecordingEngine (RecordingEngine.swift) — MainActor ObservableObject

### 5.1 Published state
- `status: RecordingStatus` = idle | starting | recording | paused | completed (Core/Models/RecordingStatus.swift). Initial idle.
- `levels: [CGFloat]` length **15**, initial zeros.
- `elapsed: TimeInterval`.
- `micURL`, `systemURL` (read-only public).

### 5.2 Internal formats/state
- `liveFormat` = Float32 16 kHz mono non-interleaved; `micFormat` = Float32 **48 kHz mono** non-interleaved (file).
- `converter` (mic→16k), `fileConverter` (mic→48k), keyed by `"\(sampleRate)-\(channelCount)"`; rebuilt when the mic format changes (e.g. after device switch). `fileConverter`/`micFile` guarded by `micFileLock`; accumulators + `anchorHost` by `liveLock`.
- Accumulators reserve `16000*60*30` (30 min) each.

### 5.3 Lifecycle
`start(meetingId:)` (:73-88): only from idle/completed (else no-op). status=starting; on error: cancel mic retry, stop mic, stop tap, close mic file, stop ticker, startDate=nil, status=idle, rethrow.

`startThrowing` (:90-148):
1. `dir = recordingsDir()` = `~/Library/Caches/Ember/rec/` (fallback tmp) — `createDirectory(withIntermediateDirectories:true)`. (App is unsandboxed, so real ~/Library/Caches.)
2. Mic file `<meetingId>-mic.caf` (meetingId = UUID string, uppercase from `UUID().uuidString`), opened with micFormat.settings (CAF LPCM float32 48k mono). Throw → start fails.
3. Clear accumulators, anchorHost=0, converterFormatKey="", log flags reset.
4. `pinnedInputID = hardwareInputID(preferUID: ember.micDevice)`.
5. `onBuffer(buf, host)` (RT): `ensureConverters(buf.format)` → `writeMic` → `accumulateLive` → `micLevel = meter(rms(ch0 of raw mic buffer))` → main: `push(max(micLevel, lastSystemLevel))`.
6. `onDeviceLost` (main): only if status == recording: re-resolve `pinnedInputID` (same rule), `micCapture.stop()`, `startMic(retry: 8)`.
7. `startMic(retry: 8)` — mic failure does NOT fail the recording (errors are logged + retried).
8. System file `<meetingId>-sys.caf`; `systemTap.onLevel` → main `lastSystemLevel = level`; `onLiveSamples` → `appendSystemLive`. `systemTap.start` throws → `systemURL=nil` (mic-only), not an error.
9. startDate=now, pausedAccumulated=0, elapsed=0, status=recording, start ticker.

So `start` can only throw on dir creation or mic file creation. A recording with no working mic AND no tap still "records".

`startMic(retry:)` (:152-167): `micCapture.start(deviceID: pinnedInputID)`; on error log, and if retry>0 and status ∈ {starting, recording}: cancel previous retry, schedule `startMic(retry-1)` on main after **0.4 s**. Max 9 attempts (~3.2 s).

`pause()` (:180-187): only from recording: stop mic unit (system tap keeps running!), `pausedAccumulated = elapsed`, startDate=nil, stop ticker, status=paused. Levels array is NOT reset (frozen; Equalizer shows paused style).
`resume()` (:189-195): only from paused: status=recording, `startMic(retry:8)`, startDate=now, restart ticker. Mic gap is zero-filled in the 16k accumulator by host-time padding; the 48k mic file has NO gap (plain concatenation).

`stop()` (:198-211): if not recording/paused → return current URLs. Cancel retry; stop mic; stop tap; close mic file (`micFile=nil` → CAF finalized); stop ticker; startDate=nil; lastSystemLevel=0; levels=15 zeros; status=completed; return (micURL, systemURL). `elapsed` keeps its last value until `reset()`.

`reset()` (:213-223): status=idle, elapsed=0, URLs nil, levels zero, converters nil, key "", fileConverter/micFile nil, accumulators emptied, anchorHost=0.

Ticker (:225-234): `Timer.scheduledTimer(0.2 s, repeats)` (default run-loop mode) → `elapsed = pausedAccumulated + now - startDate`.

### 5.4 Timeline alignment (clock drift / sync) (:265-310)
- Both channels converted to 16 kHz mono; positioned by **capture host time** on the shared mach clock.
- `offsetSamples(host)`: if `anchorHost == 0` → anchorHost = host, return 0 (first buffer of EITHER channel anchors t=0).
  Else `sec = AVAudioTime.seconds(forHostTime: host) - seconds(forHostTime: anchor)`; return `Int(max(0, sec*16000))`
  (truncation). Rust: seconds = `host * timebase.numer / timebase.denom / 1e9` (`mach_timebase_info`; on Apple Silicon 125/3).
- `padSilence(acc, offset)`: `gap = offset - acc.count`; if `0 < gap < 16000*3600` append `gap` zeros. Never trims/overwrites:
  if a buffer arrives "early" (offset < count) it is just appended (accumulator drifts ahead, never back). Gaps ≥ 1 h ignored.
- Append converted samples. Log first offset per channel ("mic first samples @ X.XXs", "system first samples @ ...").
- No explicit drift resampling between mic and tap clocks: alignment re-snaps at every gap; continuous streams that run fast relative to host time simply accumulate (drift-compensation for the tap is delegated to the aggregate `"drift": true`).
- Mic 16k conversion: cap = `frames*16000/rate + 16`; one-shot input block, `.noDataNow` after first; stateful converter.
- Mic file conversion: cap = `frames*48000/rate + 32`, same pattern; write errors ignored.

### 5.5 Live access API (all under liveLock, return copies)
`liveSamples()`, `systemSamples()`, `liveMicCount()`, `liveSystemCount()`, `liveMicSlice(from:)`, `liveSystemSlice(from:)` (empty if index out of range). Consumed by the live transcription loop (AppModel.swift:283-350) and at stop.

### 5.6 Files & cleanup
| File | Format | Written by | Lifetime |
|---|---|---|---|
| `~/Library/Caches/Ember/rec/<id>-mic.caf` | CAF LPCM Float32 48 kHz mono, no host-time gaps | engine | deleted after processing / on phantom discard / purge |
| `.../<id>-sys.caf` | CAF LPCM Float32 48 kHz mono (incl. paused span) | tap | same |
| `.../<id>-mic16k.caf`, `<id>-sys16k.caf` | CAF LPCM Float32 16 kHz mono, ALIGNED accumulators | `AudioMixer.writeSamples16k` in deferred mode (AppModel.swift:555-563); then the 48k files are deleted | until deferred drain |
| `.../<id>.m4a` | AAC 16 kHz mono, quality medium | `AudioMixer.mix` fallback path (AppModel.swift:755-758) | deleted right after transcription |

`purgeRecordings()` (:371-383): delete every item in `recordingsDir()` and legacy `~/Library/Application Support/Ember/recordings/`
(directories themselves kept). Called on launch (AppModel.swift:115) and `applicationWillTerminate` (EmberApp.swift:35).
Audio is never kept long-term.

---

## 6. AudioMixer (AudioMixer.swift)

Constants: `sr = 16000`, `duckThreshold = 0.01`, `duckGain = 0.6`, window = **1600 samples (100 ms)**.

`mixSamples(mic, system)` (:28-56):
```
n = max(len(mic), len(sys)); if n==0 → []
for each window [i, min(i+1600,n)):
   micRMS = sqrt(mean(mic[j]^2 over j<len(mic) in window))   (0 if no mic samples in window)
   gain = micRMS > 0.01 ? 0.6 : 1.0
   out[j] = clamp(mic[j]?0 + sys[j]?0 * gain, -1, 1)
```
Float32 arithmetic. Tests: empty→[]; [0.5×3]+[]→0.5; lengths 10/25→25; 0.9+0.9→1.0; mic 0 → no duck; mic 0.2 sys 0.5 → 0.2+0.3.

`mix(mic:system:output:)` (:13-20): decode each (nil-tolerant); both nil → nil; mixed empty → return `mic ?? system`;
encode m4a → output, else fall back to `mic ?? system`.

`decode16kMono(url)` (:92-139): file must exist; `AVAudioFile(forReading:)`; processingFormat (float32 deinterleaved);
read ALL frames in a loop of 65536-frame chunks until framePosition ≥ length (single read can return short);
converter to 16k mono; capacity = `frames*16000/inRate + 1024`; convert loop: input block gives the whole buffer once
then `.endOfStream`; keep calling until status endOfStream/error or 0 frames (flushes resampler tail, ~40 ms).
Any error → nil. Rust: must also flush resampler tail; channel downmix behaviour of AVAudioConverter for 2→1 =
average? [INFERENCE: AVAudioConverter default channel map for stereo→mono drops to channel 0 unless downmix=true;
inputs here are mono files, so moot except for arbitrary imports].

`writeSamples16k(samples, url)` (:63-89): empty → nil; remove existing; CAF Float32 16k mono non-interleaved; write 65536-frame chunks; error → nil. Round-trip test: identical length, |Δ| < 0.001.

`encodeM4A` (:141-170): remove existing; settings `AVFormatIDKey=kAudioFormatMPEG4AAC, AVSampleRateKey=16000, AVNumberOfChannelsKey=1, AVEncoderAudioQualityKey=AVAudioQuality.medium (0x40)`; write 16000-frame chunks.
Rust: ExtAudioFile (AudioToolbox `ExtAudioFileCreateWithURL` kAudioFileCAFType / kAudioFileM4AType + client format) reproduces AVAudioFile exactly.

---

## 7. Level metering (AudioLevel.swift, Equalizer.swift)

- `rms(p,n) = sqrt(Σp²/n)` (0 for n=0); `peak = max|p|`.
- `meter(rms) = min(1, sqrt(rms) * 3)` (as CGFloat). Same for mic and system.
- Mic level: rms over channel 0 of the raw device-rate mic buffer (only first channel). System: rms of the 48k mono converted buffer.
- Combined: on each mic buffer, `push(max(micLevel, lastSystemLevel))` onto a 15-slot FIFO (removeFirst + append).
  → Update rate = mic callback rate (~93.75 Hz for 512@48k) [INFERENCE]; **no smoothing** beyond the UI animation.
  If the mic is not running (paused, failed), levels do not update at all (system level alone doesn't push).
- `leadingSilence(samples, threshold, leadIn=1600)`: index of first |s|>threshold minus 1600, floor 0 (count if all silent). Used with `silencePeak = 0.02` (AppModel.swift:262).
- Equalizer: 15 capsules width 3, spacing 3, frame height 40; bar height = `6 + clamp(level,0,1)*34`; color accent (paused: `EmberColor.warn`, height 4, opacity 0.6). RecordingView animates `.linear(duration: 0.12)` on levels (RecordingView.swift:101-102).

---

## 8. Call detection — CallDetectService (CallDetectService.swift)

Always on (no setting): `callDetect.start()` at AppModel init (AppModel.swift:112-114). No app/bundle-id whitelist, no
browser/URL heuristics: ANY other live process capturing audio input counts (Zoom, Meet in Chrome/Safari helpers, Telegram, …).

### 8.1 Polling
- `Timer(1.0 s, repeats)` added to `RunLoop.main` in **`.common`** mode (keeps ticking while menus open/scrolling). Tick on MainActor.
- `start()` idempotent; `stop()` invalidates.
- Each tick: `pids = externalInputPids()`; `callActive = !pids.isEmpty` (published; UI use only);
  log rising edge (`input rising edge: pid:name ...`) when pids non-empty and activeSeconds==0; run `step`; on `.start` log + `onCallStart`; `.end` log + `onCallEnd`.

### 8.2 `externalInputPids()` (:126-178) — mic-in-use detection API
1. `kAudioHardwarePropertyProcessObjectList` on system object (size → count of AudioObjectIDs).
2. For each process object: `kAudioProcessPropertyIsRunningInput` (UInt32) — skip if error or 0.
3. `kAudioProcessPropertyPID` (pid_t) — skip on error.
4. Filters, in order: pid == own pid; pid ≤ 0; not alive (`kill(pid,0)==0 || errno==EPERM`; ESRCH → dead);
   `NSRunningApplication(processIdentifier:)?.bundleIdentifier == Bundle.main.bundleIdentifier` (other Ember instance);
   speech daemon: `proc_name(pid)` lowercased ∈ {`corespeechd`, `assistantd`, `heard`, `localspeechrecognitiond`, `siriactationd`};
   helper fragments: empty list ⇒ no-op (do NOT add "ember").
5. Result = Set<pid_t>.
- `processName(pid)`: `proc_name(pid, buf[4*MAXCOMLEN=64])` > 0 → string; else `NSRunningApplication.localizedName`; else `"pid<N>"`.
- Ember's own AUHAL mic is in-process ⇒ excluded by self pid; its tap aggregate does not count as input running for another process.

### 8.3 Debounce state machine `step` (pure, :99-123)
State: `activeSeconds=0, inactiveSeconds=0, autoSession=false, armed=false, activePids=∅`. Production constants:
**startDebounce = 3**, **stopDebounce = 8** (tests use 5/8).
```
if pids non-empty:
   continues = activeSeconds==0 || activePids ∩ pids ≠ ∅
   activeSeconds = continues ? activeSeconds+1 : 1
   activePids = pids; inactiveSeconds = 0
   if armed && activeSeconds >= startDebounce && !autoSession: autoSession = true; event = start
else:
   armed = true; activeSeconds = 0; activePids = ∅; inactiveSeconds += 1
   if autoSession && inactiveSeconds >= stopDebounce: autoSession = false; event = end
```
- Arming: no start until at least one inactive tick has been observed (input active at launch never auto-starts).
- PID continuity: a disjoint pid set restarts the count at 1 (blips from different processes can't chain).
- Start ≈ 3 s of sustained input (+ ≤1 s tick phase) → recording at ~4-5 s into a call.
- End after 8 consecutive inactive ticks. `autoSession` here is detector-internal; it flips true even if the app ignores the start (e.g. user already recording manually), so the later `.end` also fires — AppModel guards it.

### 8.4 App reactions (AppModel.swift:179-187, 196-234, 471-541)
- `onCallStart` → if not recording-active (status ∈ starting/recording/paused) → `startRecording(auto: true)`.
- `onCallEnd` → only if recording-active AND `autoStarted` → `stopRecording(language: .current, discardIfPhantom: true)`.
  Manual recordings are never auto-stopped. `autoStarted` is set only after `engine.start` succeeds.
- Phantom fix ("push notifications"): `phantomAutoSeconds = 25`. On detector stop, if `autoStarted && engine.elapsed < 25 s` →
  delete mic+sys files, `engine.reset()`, clear ids/calendar title, `transcription.unload()`, toast `toast.autoDiscarded` (info); nothing saved.
  Combined with daemon filter + PID continuity + arming = the full phantom-recording fix.
- User stop always saves. Start toasts: `toast.recReminder` (warn) if notify-on-start setting on, else `toast.recStarted`;
  plus system notification "Recording started" (localized). Start failure → `toast.recFailed` (error).
- Stop: `toast.recStopped` or deferred `toast.recQueued`. Menu bar: pause/resume (`menubar.pause`/`menubar.resume`), stop (EmberApp.swift:110-116).

---

## 9. Threading summary
| Context | Work |
|---|---|
| AUHAL input RT thread | mic render, converters, file write (under micFileLock), accumulator append (liveLock), level compute; hops to main for `push` |
| HAL IOProc thread (aggregate) | tap conversions, sys file write, live samples append (liveLock), level hop to main |
| serial queue `com.kslff.ember.systemtap` | output-change listener + 0.4 s debounced rebuild (stateLock) |
| main | engine state, ticker 0.2 s, mic retries 0.4 s, device-alive listener, device monitor, call-detect 1 s timer |

The original does file I/O and allocations on RT threads (tolerated). A Rust port may move file writing to a ring-buffer worker but must keep host-time stamps per buffer.

---

## 10. Rust mapping
- CoreAudio/AudioToolbox: `objc2-core-audio`, `objc2-audio-toolbox`, `objc2-core-audio-types` (AudioUnit, AudioObject*, AudioHardwareCreateProcessTap, AudioHardwareCreateAggregateDevice, AudioDeviceCreateIOProcIDWithBlock (needs `block2`), ExtAudioFile, AudioConverter). `CATapDescription` via objc2 class msg_send.
- Resampling: use `AudioConverterNew` (same SRC as AVAudioConverter, quality default) for 1:1 numeric parity; a pure-Rust resampler (rubato) changes sample values slightly.
- Mic TCC: `AVCaptureDevice authorizationStatusForMediaType:/requestAccessForMediaType:completionHandler:` (objc2-av-foundation).
- `proc_name`, `kill`, `mach_absolute_time`, `mach_timebase_info` via libc. `NSRunningApplication runningApplicationWithProcessIdentifier:` via objc2-app-kit.

## 11. Port risks / hard parts
1. Process tap + private aggregate from a Rust binary: TCC "System Audio Recording" attribution depends on bundle/code identity; ad-hoc signed rebuilt app = new TCC entry, user re-prompted; denial yields silent zeros with no error.
2. `CATapDescription` has no C API — objc2 bindings needed; key strings must match exactly (`"master"` intentionally absent).
3. Real-time safety: original allocates per callback; port should preallocate but keep identical conversion semantics (stateful converters, one-shot input + `.noDataNow`, +16/+32 capacities).
4. Host-time alignment quirks must be reproduced (anchor by first buffer of either channel, truncation, never-trim, 1 h gap cap) or live/final timecodes drift.
5. Tap rebuild on output change loses the converter tail and may produce a small gap; rebuild failure silently ends system capture.
6. AUHAL device-lost → re-resolve + retry 8×0.4 s; no reaction to default-input changes while pinned.
7. Pause leaves the system tap running (system file/accumulator include paused period) while mic is padded with zeros — counterintuitive but must match.
8. Call detection depends on `kAudioProcessPropertyIsRunningInput` (macOS 14.2+) semantics; browsers report helper pids.
9. `ember.systemDevice` setting has no effect — keep 1:1, don't "fix".

## 12. Open questions
- Exact mic IO buffer size / callback rate on the user's devices (affects level update rate) — measure with a prototype.
- Whether `AVAudioConverter` stereo→mono (tap 2ch → 1ch) averages or takes channel 0 — verify empirically vs `AudioConverter` with explicit channel map before claiming numeric parity.
- Does the tap emit buffers during total system silence on all output types (Bluetooth idle)? The code tolerates both.
- `callActive` published flag — consumers outside this module? (none found in Audio; check UI specs.)

## 13. Behavioral test checklist
- [ ] Mic permission notDetermined → system prompt; denied → `toast.micDenied`, no recording.
- [ ] First recording triggers System Audio Recording prompt; denied → recording continues with silent system channel.
- [ ] Start creates `~/Library/Caches/Ember/rec/<UUID>-mic.caf` and `-sys.caf`, both CAF float32 48k mono.
- [ ] Mic pinned to `ember.micDevice` UID if present & non-aggregate; else default input; else first real input.
- [ ] Choosing an aggregate device as mic → falls back (never pins aggregate).
- [ ] Other party in Zoom/Meet still hears the user while Ember records (no hijack, no sample-rate change, no HFP switch caused by Ember).
- [ ] Connect AirPods mid-recording: mic continues; system tap rebuilds ~0.4 s after output change; system audio continues in same file.
- [ ] Unplug USB mic mid-recording: device-lost → re-pin to fallback, retries up to 8×0.4 s.
- [ ] Equalizer: 15 bars, height 6+34·level, level = min(1, 3·√rms) of max(mic, system); paused → amber 4 pt bars at 60 % opacity.
- [ ] Elapsed ticks every 0.2 s, excludes paused time.
- [ ] Pause stops mic only; resume restarts mic; 16k mic timeline has zeros for the paused span.
- [ ] Live accumulators: mic & system aligned (a sound heard via speakers and mic appears at same offset ±buffer).
- [ ] Stop finalizes files; levels reset to zero; status completed; then reset → idle.
- [ ] Deferred mode writes `<id>-mic16k.caf`/`-sys16k.caf` and deletes 48k files.
- [ ] Launch and quit purge everything in Caches/Ember/rec and legacy AppSupport/Ember/recordings.
- [ ] AudioMixer unit tests (6 mix cases + 16k round trip + empty→nil) pass in Rust.
- [ ] Call detection unit tests (all 13 cases in CallDetectTests.swift with start=5, stop=8) pass.
- [ ] Join a Zoom/Meet(browser) call → auto-start ~4-5 s later; toast/notification shown.
- [ ] App already using mic when Ember launches → no auto-start until input goes idle once.
- [ ] Siri announce / dictation (corespeechd/assistantd/heard/...) never triggers.
- [ ] Two different apps blipping mic sequentially (2 s + 2 s) → no start.
- [ ] Brief input drop (<8 s) mid-call → no stop; 8 s silence → auto-stop + processing.
- [ ] Auto session ending (detector) before 25 s → discarded, `toast.autoDiscarded`, no meeting saved.
- [ ] User stop of a short auto session → saved.
- [ ] Call end during a MANUAL recording → recording continues.
- [ ] Call detection keeps working while a menu is open (common run-loop mode).
- [ ] Back-to-back calls → second call auto-starts a new session.

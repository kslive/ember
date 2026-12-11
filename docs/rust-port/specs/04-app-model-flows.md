# 04 — App model, orchestration & flows (AppModel, LiveContextEngine, Core logic)

Source of truth: `native/` @ release/1.7.1. Paths below are relative to `native/`.
`AM` = `App/Sources/AppModel.swift`, `LCE` = `App/Sources/LiveContextEngine.swift`,
`APP` = `App/Sources/EmberApp.swift`, `Core` = `Modules/Core/Core/Sources`.

Neighbouring specs own: audio capture internals (SpecAudio), ASR engines (SpecTranscription), summary
prompts/MLX/DeepSeek (SpecSummary), DB schema/OTA (SpecDataOTA), screens/overlay visuals (SpecShellScreens,
SpecMeetingsSettings). This doc owns **orchestration**: who calls what, when, in which order, with which guards.

---

## 1. Concurrency model

- `AppModel` is `@MainActor final class … ObservableObject` (AM:21). **Every field below is main-thread only**;
  all mutable pipeline state (queues, flags, dictionaries) is protected solely by main-actor confinement.
  Rust: a single UI/main-thread executor (e.g. a `!Send` state struct driven from the main run loop, or a
  single-threaded async runtime pinned to main) — do NOT put these flags behind independent mutexes; ordering
  semantics (check-then-set like `isDraining`, `isStarting`) depend on no interleaving between awaits.
- Swift `Task { … }` created from main inherits MainActor: code between `await`s runs on main, awaits may
  interleave other main work. Re-entrancy points are exactly the `await`s listed in the flows.
- Off-main work: `Task.detached(priority: .utility)` for writing/decoding 16 kHz spill files (AM:558, AM:610);
  MLX generation in `Task.detached(.utility)` inside `container.perform` (LiveLLM.swift:131); ASR internals
  (own threads; `TranscriptionService.hasInFlightWork` is a lock-guarded static counter of jobs inside
  sherpa-onnx/WhisperKit, TranscriptionService.swift:400).
- Cancellation: Swift cooperative cancel. `liveTask`, `drainTask`, `toastTask` are cancellable handles.
  Heavy compute uses explicit **abort flags** (`summary.requestAbort()`, `transcription.requestAbort()`,
  `llm.requestAbort()`) because detached tasks don't receive parent cancellation. `transcription.clearAbort()` is
  called before the final re-pass (AM:716); `summary.abortRequested` is reset at start of every `summarize`.
- Combine forwarding: `store`, `engine`, `transcription`, `summary` `objectWillChange` are forwarded to
  AppModel's (AM:97-100) → any change in those re-renders AppModel observers.
- `engine.$status.removeDuplicates()` sink: on `.idle` or `.completed` → `Task{@MainActor in drainIfIdle()}`
  (AM:105-111). This is how the deferred queue resumes after a call.

## 2. Published state (AppModel)

| field | type | init | meaning |
|---|---|---|---|
| route | enum AppRoute {home, meetings, settings} | .home | main window route |
| selectedMeetingId | String? | nil | sidebar selection |
| renaming / deleting | Meeting? | nil | modal triggers |
| liveSegments | [TranscriptSegment] | [] | live transcript (merged mic+system) |
| toast | ToastInfo? (tone: info/good/warn/error) | nil | auto-dismiss after **2.6 s** (AM:174); new toast cancels previous timer |
| processingIds | Set<String> (private set) | ∅ | meetings with pipeline work (incl. queued) |
| processingStages | [id: ProcessingProgress] | [:] | stage + step N/total |
| revision | Int | 0 | bumped to force detail view reload |

Private: `recordingId`, `recordingStartedAt` (meeting createdAt = START time, AM:46), `recordingCalendarTitle`,
`calendarMeetingTitles: [id:String]` (session-scoped, not persisted), `isStarting`, `isSummarizing`,
`autoStarted`, `deferredQueue: [QueuedJob]`, `isDraining`, `drainTask`, `drainingJob`, `interruptedIds`,
`liveTask`, `isQuitting`.
`QueuedWork = .full(mic16k: URL?, sys16k: URL?, lang: String) | .summaryOnly` (AM:60-63).
`deferredActive = SettingsStore.deferredProcessingOn() && SettingsStore.autoSummaryOn()` (AM:86) — re-read every time.
`isRecordingActive = engine.status ∈ {recording, paused, starting}` (AM:189).

`RecordingStatus` (Core/Models/RecordingStatus.swift): idle, starting, recording, paused, completed.
`ProcessingStage` (Core/Models/ProcessingStage.swift): queued, transcribe, summarize; `titleKey =
"processing.stage.<raw>"`; `plan(summarize:)` = `[transcribe] + (summarize ? [summarize] : [])`.
`ProcessingProgress {stage, step, total}`.

## 3. Startup sequence

Process start (APP):
1. `EmberApp.init`: `setenv("CI_DISABLE_NETWORK_MONITOR","1",1)`; `EmberFonts.register()` (APP:57-60).
2. StateObjects constructed in declaration order: `LocaleManager`, `ThemeManager`, `SettingsStore`,
   `UpdaterService`, `TemplateStore`, `AppModel` (APP:49-54). `@AppStorage("ember.onboarded")` default false.
   - `LocaleManager.init`: `ember.language` if valid; else from `Locale.preferredLanguages.first`
     (`ru*`→ru, `zh*`→zh, else en) and **writes it back** (Localization.swift:52-64). `AppLanguage.current`
     reads `ember.language`, default `"en"`.
3. `AppModel.init` (AM:96-137), in order:
   1. construct `MeetingStore()` (opens DB: disk → temp file → in-memory; sets `persistenceDegraded`; runs migrations; reload),
      `RecordingEngine`, `TranscriptionService`, `SummaryService`, `SummaryEditorModel`, `CallDetectService`,
      `LiveContextEngine`, `OverlayController`.
   2. wire objectWillChange forwarding; `summaryEditor.onSave = saveEditedSummary`; `liveContext.onCloudError =
      showToast("DeepSeek: \(reason)", .warn)`; engine status sink (§1).
   3. `callDetect.onCallStart = autoStartFromCall`, `onCallEnd = autoStopFromCall`; `callDetect.start()`
      (1.0 s repeating Timer, 3-tick debounce — CallDetectService.swift:46,56; details SpecAudio).
   4. `RecordingEngine.purgeRecordings()` — deletes all transient audio in `~/Library/Caches/Ember/rec/` and legacy
      `~/Library/Application Support/Ember/recordings/` (RecordingEngine.swift:362-380).
   5. `UNUserNotificationCenter.current().requestAuthorization([.alert,.sound])` (result ignored).
   6. Demo purge once: if `!bool("ember.purgedDemo")` → set true, then `store.purgeDemo()` =
      `DELETE FROM segment WHERE meetingId LIKE 'demo-%'`, same for `summary`, `meeting WHERE id LIKE 'demo-%'`; reload.
   7. If `store.persistenceDegraded` → toast `toast.persistenceDegraded` (.error).
   8. Launch-at-login default once: if `!bool("ember.launchAtLoginDefaulted")` → set true, `LaunchAtLogin.setEnabled(true)`.
   9. If `calendarTitlesOn()` and EventKit status `.notDetermined` → `Task{ await CalendarTitles.requestAccess() }`.
   10. `AppDelegate.model = self` (weak static).
4. `applicationDidFinishLaunching`: `UNUserNotificationCenter.current().delegate = self` (APP:17).
5. Scene: `Window("Ember", id:"main")`, `.hiddenTitleBar`, `.contentMinSize`, min 920×600; content =
   `AppShell` if onboarded else `OnboardingView(onComplete: onboarded = true)`. `.task { if onboarded {
   updater.checkInBackground() } }`. `.onChange(locale.language) → templates.reload()`.
   `.preferredColorScheme(theme)`, `.id(theme.accentId)` (accent change rebuilds the tree).
6. `MenuBarExtra` icon: SF Symbol `waveform.circle.fill` when `isRecordingActive`, else `waveform` (APP:89).
   Menu (not onboarded): only `menubar.quit`. Onboarded: if recording → `menubar.resume` (when paused) or
   `menubar.pause`; `menubar.stop` (stopRecording(language: locale.language) + activate); else `menubar.start`
   (activate, startRecording()). Divider, `menubar.settings` (route=.settings + activate), `menubar.show`,
   divider, `menubar.quit` (`NSApp.terminate`). activate = `openWindow(id:"main")` +
   `NSApplication.shared.activate(ignoringOtherApps:true)` (window may have been deallocated by close).

Migrations: only GRDB migrations inside `MeetingStore.init` (see SpecDataOTA). Template seeding is **lazy**:
`SummaryTemplates.all()` calls `seedBuiltins(for: AppLanguage.current)` on every listing (§12).
Note: CallDetect runs and auto-recording can start even before onboarding completes (no guard in AM).

## 4. Recording state machine

States (derived): `Idle` (engine idle/completed, not starting) → `Starting` (`isStarting` or engine `.starting`)
→ `Recording` ⇄ `Paused` → back to Idle via stop/phantom-discard/quit. Orthogonal per-meeting post states:
`Queued(k/n)`, `Transcribe(step/total)`, `Summarize(step/total)`, done (not in processingIds).

| Event | Guard | Action |
|---|---|---|
| user Start (button/menubar/shortcut) | `!isStarting && !isRecordingActive` | startRecording(auto:false) |
| callDetect.onCallStart | `!isRecordingActive` | startRecording(auto:true) |
| callDetect.onCallEnd | `isRecordingActive && autoStarted` | stopRecording(.current, discardIfPhantom:true) |
| user Stop | — | stopRecording(language: UI lang) |
| Pause/Resume | engine status recording/paused | `engine.pause()` / `engine.resume()` (no AppModel logic; live loop just skips ticks while not `.recording`) |
| Quit | — | §9 |
| Sleep/wake | — | **no handling anywhere** (no NSWorkspace will/didSleep observers in the codebase). Behaviour on sleep = whatever audio units do. |

### 4.1 startRecording(auto) — AM:196-234
1. Guard; `route = .home`; `isStarting = true` (reset in `defer` at Task end).
2. `await RecordingEngine.requestMicPermission()` (AVCaptureDevice.authorizationStatus(for:.audio) /
   requestAccess). Denied → `autoStarted=false`, toast `toast.micDenied` (.error), return.
3. `id = UUID().uuidString`; `recordingId = id`; `try engine.start(meetingId:id)`; throws → `recordingId=nil`,
   `autoStarted=false`, toast `toast.recFailed` (.error), return.
4. `autoStarted = auto` (set ONLY after a successful start).
5. If `deferredActive`: `drainTask?.cancel()`, `summary.requestAbort()`, `transcription.requestAbort()`,
   `interruptDraining()` (§6.4).
6. `recordingStartedAt = Date()`; `recordingCalendarTitle = calendarTitlesOn() ? CalendarTitles.eventTitle(at: now) : nil`.
7. `startLiveLoop(id)` (§5), `syncLiveOverlay()` (§7.1).
8. `notify("Recording started","Запись началась","开始录音")`.
9. Toast: `notifyOnStartOn()` (default true) → `toast.recReminder` (.warn) else `toast.recStarted` (.info).

### 4.2 stopRecording(language, discardIfPhantom=false) — AM:480-541
1. `overlayController.end()` (hide + re-arm ✕), `liveContext.stop()`.
2. Capture `live = liveTask`; cancel it; `liveTask=nil`; `liveFinal = liveSegments`; `liveSegments=[]`.
3. `(mic, system) = engine.stop()` (URLs of 48k CAF files `<id>-mic.caf` / system); `elapsed = engine.elapsed`.
4. **Phantom**: if `discardIfPhantom && autoStarted && elapsed < 25 s` → delete both files, `engine.reset()`,
   clear recordingId/StartedAt/CalendarTitle, `autoStarted=false`, `transcription.unload()`, toast
   `toast.autoDiscarded` (.info), return. (Manual stop never discards.)
5. `micSamples = engine.liveSamples()`, `systemSamples = engine.systemSamples()` (aligned 16 kHz mono accumulators).
6. `id = recordingId ?? UUID`; take `recordingCalendarTitle` (clear it); if present `calendarMeetingTitles[id]=title`.
7. `store.upsert(Meeting(id, title: calendarTitle ?? defaultTitle(language), createdAt: recordingStartedAt ?? now,
   durationSeconds: engine.elapsed))`. defaultTitle: ru "Новая запись", zh "新录音", en "New recording" (AM:1039).
   NB: the `language` parameter here is the UI language passed by caller (auto-stop passes `AppLanguage.current`).
8. `engine.reset()`; clear recordingId/StartedAt; `autoStarted=false`; `route=.home`.
9. If both URLs nil → `transcription.unload()`, return (meeting row stays, no transcript).
10. `processingIds.insert(id)`.
11. Deferred: notify("Recording queued — processing after your calls","Запись в очереди — обработаю после звонков",
    "录音已排队——通话结束后处理"), toast `toast.recQueued` (.info); `Task{ await live?.value; await
    enqueueDeferred(...); drainIfIdle() }`.
    Else: notify("Recording stopped — processing…","Запись остановлена — обработка…","录音已停止——处理中…"),
    toast `toast.recStopped` (.info); `Task{ await live?.value; await process(...) }`.
    (`await live?.value` = wait for the cancelled live loop to unwind before final ASR.)

## 5. Live transcription loop — AM:236-445

`startLiveLoop(meetingId)`: `liveSegments=[]`, cancel old, new `liveTask`:
1. `model = currentWhisperModelId()`; `await transcription.ensureLoaded(model)`; bail if cancelled or not recording.
2. If engine(model) == `.tinyASR` → `runTinyASRLiveLoop` (§5.2), return.
3. Whisper/GigaAM loop (§5.1).

### 5.1 Growing-window loop (WhisperKit / GigaAM)
Constants: `silencePeak = 0.02` (peak |x|), sample rate 16000, base tick `1.8 s`, min new samples `16000` (1 s),
force-confirm window `480_000` samples (30 s).
Per channel state `LiveState{confirmed:[Seg], confirmedSamples:Int, live:[Seg], lastTotal:Int, settled:Bool}`.
Loop while `!cancelled && isRecordingActive`:
1. sleep `sleepNs` (initially 1.8 s).
2. skip tick unless `engine.status == .recording && transcription.isReady`.
3. `mic = advanceLive(mic, source:.mic, total: engine.liveMicCount(), tailFrom: engine.liveMicSlice(from:))`,
   then same for system (sequential, mic first).
4. `liveSegments = TranscriptMerge.merge(mic: mic.live, system: sys.live)`; `updateLiveOverlay()`.
5. Adaptive pacing: `sleep = clamp(cycleDuration, 1.8, 4.0)` seconds.

`advanceLive` (AM:407-445):
1. If `total - confirmedSamples <= 16000` → unchanged.
2. `deltaLoud = total > lastTotal && peak(slice(from: max(confirmedSamples,lastTotal))) > 0.02`.
3. If `!deltaLoud && settled` → `lastTotal=total`, return (no decode during pauses).
4. `rawTail = slice(from: confirmedSamples)`; if `peak(rawTail) <= 0.02` → `lastTotal=total; settled=true`; return.
5. `lead = leadingSilence(rawTail, 0.02, leadIn:1600)` = index of first |x|>0.02 minus 1600, floored at 0
   (AudioLevel.swift:56). `tail = rawTail[lead...]`; `base = (confirmedSamples+lead)/16000`.
6. `segs = await transcription.transcribeSamples(tail, meetingId, language: AppLanguage.current.rawValue)`.
7. `lastTotal = total; settled = !deltaLoud`; if empty return.
8. Offset each seg by `base`, tag `source`.
9. `LiveMerge.apply(confirmed, fresh, confirmedSamples, totalSamples: total)`:
   empty fresh → (conf, conf, cs). If fresh.count>1: append all but last to confirmed; `cs = min(total,
   Int(lastConfirmed.endSeconds*16000))`. `live = conf + [fresh.last]`.
10. If `total - confirmedSamples > 480000` (window > 30 s): force-lock: `confirmed = merged.live`,
    `confirmedSamples = total`, `live = merged.live`. Else adopt merged.

### 5.2 TinyASR live (streaming) — AM:307-395
- `withTaskGroup`: two consumers (mic, system) + an overlay ticker on the parent: every **1800 ms** while
  recording & status==.recording → `updateLiveOverlay()`. On loop exit `group.cancelAll()`.
- Consumer per channel: `stream = try transcription.makeTinyASRLiveStream(meetingId)`; nil → failure message =
  `transcription.status` `.error(msg)` or "The live recognizer was not loaded." → `reportTinyASRLiveFailure`.
  `defer stream.stop()`; cancellation handler also calls `stream.stop()`.
  Loop: sleep **100 ms**; require `.recording && recordingId == meetingId`; `samples = slice(from: cursor)`
  (shared capture clock, includes silence, each sample sent once); push in chunks of **3200** samples
  (200 ms); after each push recheck cancel + `recordingId == meetingId && isRecordingActive` (else return);
  `cursor += chunk`. Apply updates: append each `update.committed` seg (source tagged); `partial =
  update.partial` with source; if update had no committed and an old partial exists, keep the old partial's
  `id` (stable row identity). If committed count or partial changed → channel rows = committed + partial →
  `liveSegments = TranscriptMerge.merge(mic: out.mic, system: out.system)`.
- Errors other than CancellationError → (if not cancelled and still same meeting) report once per session:
  log + toast `toast.tinyASRLiveFailed` (.error).

`updateLiveOverlay()` = `syncLiveOverlay()`; if `liveOverlayOn()` → `liveContext.ingest(text:
speakerTranscript(liveSegments))`.

`speakerTranscript(segs)` (AM:960): each line `"<label>: <text>"` with label `tr("speaker.me")` for mic,
`tr("speaker.them")` for system (ru "Я"/"Собеседник"); `.unknown` → bare text; joined by `\n`.
(`SpeakerLabel.tag` gives UI tags `[me]`/`[them]` short tokens: ru Я/С, en Me/S, zh 我/对.)

## 6. Post-recording pipeline

### 6.1 process(meetingId, liveFinal, micSamples, systemSamples, mic, system, fromQueue=false, langOverride=nil) — AM:678-792
`defer`: unless requeued → remove from processingIds + processingStages; always `revision += 1`.
1. `lang = langOverride ?? AppLanguage.current.rawValue`.
2. `plan = ProcessingStage.plan(summarize: autoSummaryOn() && summary spec exists)`;
   `enterStage(s)` sets `processingStages[id] = (s, index+1, plan.count)`. `enterStage(.transcribe)`.
3. **Instant save**: `segs = liveFinal.filter(hasSpeech)` (hasSpeech = contains any alphanumeric);
   non-empty → `store.saveTranscript(id, segs)`; `revision += 1`.
4. If `fromQueue` and `requeueIfInterrupted(.full(...))` → requeued, return.
5. `modelId = currentWhisperModelId()`, `engine = catalog.engine(modelId)`; `await ensureLoaded(modelId)`;
   `transcription.clearAbort()`.
6. Concurrently (`async let`): `transcribeChannel(micSamples, .mic)` and `(systemSamples, .system)`:
   - empty → []. TinyASR: lead=0 (full track). Others: if `peak <= 0.02` → []; `lead = leadingSilence(...)`.
   - `transcribeSamples(trimmed, id, language, strict:false, interruptible:true)`; offset by `lead/16000`; tag source.
7. If `fromQueue` and `requeueIfInterrupted(.full)` → requeued, return.
8. Log channel ranges. `rePass = TranscriptMerge.merge(micSegs, sysSegs)`.
9. Choose final transcript (`liveLen`, `rePassLen` = sum of `text.count`):
   - TinyASR and rePass non-empty: channels whose re-pass was empty fall back to their live segments;
     no fallback → `segs = rePass` ("repass"), else `merge(micSegs+fallbackMic, sysSegs+fallbackSys)` ("repass+live").
   - else if rePass non-empty and `rePassLen >= liveLen` → rePass. else keep live.
10. If segs empty: mix files → `<recDir>/<id>.m4a` via `AudioMixer.mix(mic,system,output)` (fallback to mic ?? system
    URL); `transcription.transcribe(url, id, lang, strict:false)`; delete that audio file.
11. If model == TinyASR and `transcription.status == .error(msg)` → toast msg (.error).
12. `store.saveTranscript(id, segs)` (even if empty); `revision += 1`; delete mic/system files.
13. `text = speakerTranscript(segs)`; if non-empty && autoSummaryOn && repo exists:
    - if `deferredActive && requeueIfInterrupted(.summaryOnly)` → requeued, return.
    - `enterStage(.summarize)`; `makeSummary` true → notify("Summary ready","Саммари готово","摘要已就绪"),
      toast `toast.summaryReady` (.good); false and deferredActive and requeueIfInterrupted(.summaryOnly) → requeued, return.
14. `if !isRecordingActive { transcription.unload() }`.

### 6.2 makeSummary(id, text, repo) → Bool — AM:799-844
1. Single-flight: `isSummarizing` → return false (a concurrent request silently does nothing).
2. `lang = AppLanguage.current.rawValue`; `templateId = meeting.templateId` if non-empty else
   `currentSummaryTemplateId()` (`ember.summaryTemplate`, empty → "standard").
   `systemOverride = SummaryTemplates.renderedSystem(id, lang)` (body with `{{LANGUAGE}}` replaced; nil → built-in prompt).
3. Cloud first: `cloudSummary`: no `deepseekKey()` → nil. Else `DeepSeekClient.resolveModel(key, stored:
   ember.deepseekModel, preferFast:false)` (re-validated against /models each time); nil → nil;
   `summary.summarizeCloud(...)`. Any throw → log, toast `toast.deepseekFellBack` (.warn), nil.
   Success → `persistSummary`; return true.
4. `if !isRecordingActive { transcription.unload() }`; `Task.yield()`; sleep **200 ms**.
5. `await summary.ensureLoaded(repoId)` (RAM gate §10). Not ready → if cancelled/abortRequested: unload, false
   (no toast); else toast `summaryErrorMessage()` (.error), unload, false.
6. `md = await summary.summarize(transcript, languageCode: lang, systemOverride)`; empty → same abort/toast rule.
7. `summary.unload()` (always freed right after), `persistSummary`, true.
`summaryErrorMessage`: status `.error("low-memory")` → `toast.summaryLowMemory`; non-empty reason ≠ "empty" →
raw reason; else `toast.summaryFailed`.

### 6.3 persistSummary(id, md, templateId) — AM:891-903
1. `store.saveSummary(id, MeetingSummary(markdown: md))` (editedAt nil).
2. `store.setMeetingTemplate(id, templateId)` (pins template used).
3. If `calendarMeetingTitles[id]` exists → export with that title, **no rename**, return.
4. `topic = SummaryMarkdown.title(from: md)`; if non-nil → `store.rename(id, topic)`; export with `title: topic`
   (nil → current meeting title).

### 6.4 Deferred queue (AM:543-676)
- **enqueueDeferred**: save filtered liveFinal (if any); `processingStages[id] = (queued,1,1)`; revision++;
  write aligned accumulators off-main to `<Caches>/Ember/rec/<id>-mic16k.caf` and `<id>-sys16k.caf`
  (`AudioMixer.writeSamples16k` → URL? nil on failure/empty); delete the 48k engine files; append
  `.full(mic16k, sys16k, lang: current UI lang)`; `refreshQueuedStages()`.
- **refreshQueuedStages**: for each job i → `(queued, i+1, count)`; revision++. UI string "В очереди: N из M".
- **drainIfIdle**: guard `!isQuitting && !isDraining && !queue.isEmpty && !isRecordingActive`; `isDraining=true`;
  `drainTask = Task{ while !empty && !recording && !cancelled { job = removeFirst; refresh; await runDeferred(job) };
  isDraining=false; if empty && !recording { transcription.unload(); summary.unload() } }`.
  Drain runs regardless of the toggle (turning it off with a non-empty queue still drains).
- **runDeferred**: `processingIds.insert`; `drainingJob = job` (cleared in defer if still same id).
  `.full`: decode both 16k files off-main (`AudioMixer.decode16kMono`, missing → []); `liveFinal =
  store.transcript(id)`; `process(..., mic: mic16k, system: sys16k, fromQueue:true, langOverride: lang)`.
  `.summaryOnly`: text from stored transcript; guard non-empty & autoSummary & repo; stage `(summarize,1,1)`;
  makeSummary → notify+toast summaryReady; else requeueIfInterrupted(.summaryOnly). Defer clears processing
  unless requeued; revision++.
- **interruptDraining** (on new recording start): if `drainingJob` → `interruptedIds.insert(id)`; insert job at
  queue FRONT if absent; `drainingJob=nil`; refresh (meeting shows queued instantly).
- **requeueIfInterrupted(id, work)**: if id ∈ interruptedIds → remove flag, return true (already queued). Else if
  `isRecordingActive || Task.isCancelled` → append job at BACK, refresh, true. Else false.
- **removeDeferred** (on delete): remove jobs for id; refresh; delete both 16k files.
- Queue is in-memory only; relaunch's `purgeRecordings` wipes spill files (live transcript already in DB).

### 6.5 Regenerate — AM:970-984
Guard not processing; text = speakerTranscript(stored transcript); guard non-empty & repo. Insert processingIds,
stage `(summarize,1,1)`; Task: makeSummary → toast `toast.summaryReady` (no notification); then remove processing,
revision++. Note: regenerate does NOT respect autoSummary toggle and is not queued in deferred mode.

### 6.6 Other actions
- `saveEditedSummary(id, md)`: `saveSummary(MeetingSummary(markdown, editedAt: now))` + export (title nil → meeting
  title). No revision bump.
- `exportedSummaryURL(meeting)`: `<exportFolder>/<dd.MM.yyyy>/<fileName(title, createdAt)>`; nil if folder empty.
- `rename(id, to)`: trimmed; non-empty → store.rename; `renaming=nil`.
- `setMeetingTemplate` → store + revision++.
- `confirmDelete(id)`: removeDeferred, store.delete; if selected → selection nil, route .home; deleting=nil.
- `selectAdjacentMeeting(delta)`: route .meetings; `Nav.adjacentIndex(count, current, delta)`: count 0 → nil;
  current nil → 0; else clamp(current+delta, 0, count-1) (no wrap). List newest-first.
- `requestDeleteSelected()`: sets `deleting` to selected meeting.

## 7. Live context overlay engine (LCE)

### 7.1 syncLiveOverlay (AM:456-469) — called on start and every live tick
Only while recording. If `liveOverlayOn()` (`ember.liveOverlay`, default false) && `liveContext.canServe`:
show panel if not visible and not `dismissedForSession`; if `phase == .idle` → `Task{ await liveContext.start() }`.
Else if visible → hide + `liveContext.stop()`. User ✕ on the panel: `dismissedForSession = true`, hide,
`engine.stop()` (frees model). `overlayController.end()` at stop: hide + reset dismissed flag. Each show starts
collapsed, anchored top-right of `NSScreen.main ?? screens.first` visibleFrame at (maxX−16, maxY−16); fade-in;
hide fade 0.18 s.

`canServe = deepseekKey() != nil || localRepoId != nil`. `localRepoId`: downloaded = catalog models whose
`~/Library/Caches/models/<repoId>/` contains `config.json` and any `*.safetensors`;
`pickLocalModel(selected: ember.liveOverlayLocalModel, downloaded)`: selected if in allowed & downloaded, else first
of `allowedLocalIds = ["qwen3:1.7b-dwq","qwen3:1.7b","qwen3:4b-2507","qwen3:4b"]` downloaded. Setting default
`qwen3:1.7b-dwq`; invalid stored values → default. Route `ember.liveOverlayModel` ∈ {auto, cloud, local}, default/unknown → auto.

### 7.2 State
`Phase {idle, waiting, active, degraded}`; `entries: [LiveContextEntry{id: UUID, at: seconds since start, context}]`.
`LiveContext{topic, points[], question?, answer?}`.
Constants: passDeadline **20 s**, firstTokenDeadline **6 s**, cloudRetryCooldown **30 s**, maxEntries **200**,
blockChars **250**, first block needs **200** new chars, self-heal **45 s**, flush throttle **250 ms**, cloud tail
**1600** chars, echo window **4000** chars, cloud maxTokens **144**, local maxTokens **110**.

### 7.3 start()
Reset entries/latestText/lastBlockChars/cloudFailedAt/inFlight/consecutiveFailures/partialBuffer/currentPassEntry;
`lastGeneratedAt = distantPast`, `startedAt=now`, `running=true`, `phase=.waiting` (no timeout to degraded).
`LiveLog.reset()` + append `start route=… hasKey=… lang=…`. If route≠local && key && no cached model →
background `resolveModel(preferFast:true)` → `cachedCloudModel`. If `route == local || !hasKey` and localRepoId:
`llm.load(repo)`; ok → `llm.prewarm(system: systemLocal(lang))` (1-token generate with empty transcript → system
prompt in KV cache); fail → `phase=.degraded`.

### 7.4 stop()
`running=false`, `llm.requestAbort()`, `llm.unload()`, `entries=[]`, `phase=.idle`, log "stop".

### 7.5 ingest(text) — every live tick
If running: `latestText=text`; `maybeProbeCloud()`; `maybeGenerate()`.

maybeGenerate:
1. If `latestText.count < lastBlockChars` → `lastBlockChars = latestText.count` (transcript rewritten shorter).
2. `newChars = count − lastBlockChars`; require `newChars >= (entries.isEmpty ? 200 : 250)`.
3. Self-heal: `inFlight && now−lastLaunchAt > 45 s` → abort llm, `inFlight=false`.
4. `cloudNow = route≠local && key && cloudFailedAt==nil`.
5. `shouldGenerate(inFlight, newChars, sinceLast, thermal, cloud)`: false if inFlight or newChars<24; cloud →
   sinceLast ≥ 1 s; thermal serious/critical → ≥ 6 s; else ≥ 2 s. (`ProcessInfo.thermalState`)
6. `inFlight=true; lastLaunchAt=now`; `tail = suffix(1600)`, `full = latestText`; Task: `generate`, then
   `inFlight=false; lastGeneratedAt=now; maybeGenerate()` (latest-wins).

generate(tail, full):
1. `partialBuffer=""; passId+=1; currentPassEntry=nil; passBase=nil; currentEchoTail = full.suffix(4000)`.
2. `useCloud = route≠local && key && cloudFailedAt==nil`. If so: `raw = deadlined{cloudGenerate(system(lang), tail)}`;
   empty → `cloudFailedAt=now`; reason = lastCloudErrorText or "timeout (no first token)"; first failure per session →
   `onCloudError(reason.prefix(160))` → toast "DeepSeek: <reason>" (.warn). Note `cloudErrorToastShown` is never
   reset in start() (once per engine lifetime = per app run).
3. If raw empty → `raw = deadlined{localGenerate(full)}` (local fallback for every route).
4. If !running return. Parse: `visibleText(raw)` → `parse` → `rejectForeignScript(lang)`; failure → 
   `consecutiveFailures+=1`; if entries empty and ≥3 → `.degraded`. Echo (`isEcho(topic, echoTail)`) same handling.
5. Success: failures=0, `upsert(parsed)`, log.

cloudGenerate: resolve model if not cached (`preferFast:true`); `DeepSeekClient.chatStream(key, model, system, user:
tail, maxTokens:144, onText → applyPartial)`; error → `lastCloudErrorText`, "".
localGenerate: load if needed (fail → degraded if empty entries, ""); `llm.generate(system: systemLocal(lang),
transcript: full, onText: applyPartial)`; log stats.

deadlined(op): task group {op; watchdog: sleep 6 s; if any partial → sleep further 14 s; `llm.requestAbort()`;
nil}. First finisher wins; cancelAll; `llm.requestAbort()`; result or `partialBuffer` on deadline.

applyPartial(text, pass): require running, `pass == passId`, longer than buffer. Store; throttle 250 ms;
`visibleText` nil (open `<think>`) → skip; require ≥ 2 newlines in visible; parse+reject+not echo → `upsert`
without animation.

maybeProbeCloud: if cloudFailedAt and ≥30 s since, no probe in flight, route≠local, key: race
`DeepSeekClient.chat(key, cachedModel, system:"ping", user:"ping", maxTokens:1, timeout:8)` (outputTokenLimit error
counts as OK; no cached model → fail) vs 10 s sleep. OK → `cloudFailedAt=nil`; else `cloudFailedAt=now`.

upsert(parsed):
1. If current pass already owns an entry → `next = passBase ? enriched(passBase, parsed) : parsed`; update if changed.
2. Else if last entry has < 10 points and `sameTopic(last.topic, parsed.topic)` → `passBase = last.context`,
   own last, `lastBlockChars = count`, set `enriched(last, parsed)`.
3. Else append new entry (`at = now − startedAt`), cap 200 (drop first), own it, `lastBlockChars = count`.
4. `phase = .active`.

### 7.6 LiveContextLogic (Core/Summary/LiveContext.swift)
- `visibleText(raw)`: trimmed not starting with `<think>` → raw; with closed `</think>` → text after; unclosed → nil.
- `parse(raw)`: per line trimmed, skip empty and ```` ``` ````; answer markers `Ответ:`,`Reply:`,`Answer:`,`A:`,`回答：`,`回答:`;
  question markers `Вопрос:`,`Q:`,`问题：`,`问题:`; bullets `- `/`• ` up to **3** points (strip speaker label
  я/собеседник/me/speaker/我/对方 before `:`/`：`; drop `\[[^\]0-9]+\]` placeholders; drop near-duplicates);
  first other line = topic (strip leading `#`s, strip leading bare-marker label, reject bare markers). No topic → nil.
- bareMarkers: вопрос, ответ, тема, суть, q, a, topic, question, answer, reply, 问题, 回答, 主题, тема сейчас, текущая тема,
  тема урока, topic now, current topic, lesson topic, 当前主题, 课题 (trailing `:`,`：`,space stripped, lowercased).
- topicTokens: lowercase split on non-alphanumerics, len≥3, prefix(4). `sameTopic`: Jaccard ≥ 0.5 (both empty → equal).
  `nearDuplicatePoints`: Jaccard ≥ 0.6 or containment (inter/min) ≥ 0.7.
- `enriched(base, parsed)`: keep base points; for each new point: near-dup → replace if longer; else append; cap 12;
  topic = base.topic; question/answer = parsed's.
- `isEcho`: normalized (lowercase, alnum words joined by space) topic length ≥ 25 and contained in normalized tail.
- `rejectForeignScript`: lang zh → passthrough; topic with CJK/kana/Hangul/Hebrew/Arabic → nil; such points dropped;
  question dropped if infected; answer kept only if question kept and clean.
- `exportText(items, lang)`: blocks `[mm:ss] topic`, `- point`, `<Q>: q`, `<A>: a`; Q/A = ru Вопрос/Ответ, en Q/Reply,
  zh 问题/回答; blocks joined by blank line.
- `liveSampling(repoId)`: contains "1.7B" → (temp 0.4, topP 0.95, topK 0 = off) else (0.7, 0.8, 20).
- Prompts: `system(for:)` (cloud) and `systemLocal(for:)` (local with few-shot) native per language — copy verbatim
  from LiveContext.swift:55-175.

### 7.7 LiveLLM local KV-cached passes (Modules/Services/Summary/Sources/LiveLLM.swift)
- Separate MLX container from SummaryService. `load(repoId)`: return true if loaded; RAM gate with
  `ramHintGB` (default 8) (§10) → else `lastError="low-memory (NGB needed)"`; check dir files; `MLX.Memory.cacheLimit =
  128 MiB`; `loadContainer`.
- `unload()`: drop container, reset prompt cache, `MLX.Memory.clearCache()`.
- Params: maxTokens 110 (env `EMBER_LIVE_MAXTOK`), temperature/topP/topK per liveSampling (env overrides
  `EMBER_LIVE_TEMP/TOPP/TOPK`), `prefillStepSize 1024`, `repetitionPenalty 1.1`, `repetitionContextSize 128`.
- runPass: `EMBER_LIVE_NOCACHE=1` → reset. If no cache or `transcript.count < anchorChars` → reset;
  `anchorChars = max(0, count − 1600)`. Render chat template [system, user: transcript.dropFirst(anchorChars)] with
  `enable_thinking=false`. If tokens > **3000** → reset + re-anchor + re-render. With cache: `prefix =
  commonPrefix(cachedTokens, tokens)`, clamp to `tokens.count−1`; trim cache by `offset−prefix`; trim fail → new cache,
  prefix 0. Feed `tokens[prefix...]`; stream; abort flag breaks; `onText` every 3 chunks + final. Save cache+tokens;
  stats `P=<prefix> delta=<n>tok <secs>s`. Errors → lastError, reset cache, "".

### 7.8 LiveLog
`~/Library/Application Support/Ember/live.log`, truncated at each `start()`, lines `HH:mm:ss.SSS <msg>\n` appended
(main-thread only).

## 8. Notifications (UserNotifications)
- Auth requested at AppModel init and lazily in `notify` when `.notDetermined`.
- `notify(en,ru,zh)`: guard `notificationsOn()` (`ember.notifications`, default true); body by
  `AppLanguage.current`; `getNotificationSettings`: authorized/provisional → post; notDetermined → request then post if
  granted; else drop. Content: `title "Ember"`, body, `sound .default`, identifier = new UUID, trigger nil
  (immediate). No categories, no actions, no thread ids, no click handling.
- Delegate `willPresent` → `[.banner, .sound, .list]` (shown while frontmost).
- Posted at: recording started; recording stopped/processing; recording queued; summary ready (pipeline + deferred
  summaryOnly; NOT on manual regenerate).

## 9. Quit (APP:25-37, AM:1051-1097)
`applicationShouldTerminate`: if `model.beginQuitDrain()` false → `.terminateNow`; else return `.terminateLater`
and `Task{ await awaitQuitDrain(); sender.reply(toApplicationShouldTerminate:true) }`.
`beginQuitDrain`: `mustDrain = hasInFlightWork || !processingIds.isEmpty || isRecordingActive`; none → false.
Already quitting → true. Set `isQuitting`; cancel liveTask & drainTask; `overlayController.end()`;
`liveContext.stop()`; `summary.requestAbort()`; `transcription.requestAbort()`. If recording: liveFinal filtered by
hasSpeech; `engine.stop()`; delete both files; if non-empty → upsert Meeting(id ?? UUID, calendarTitle ??
defaultTitle(.current), createdAt startedAt ?? now, duration elapsed) and save transcript (no summary);
`engine.reset()`; recordingId=nil. Return true.
`awaitQuitDrain`: up to 80 iterations × 100 ms (8 s): counter of consecutive `!hasInFlightWork` samples; return at 3.
`applicationWillTerminate`: `RecordingEngine.purgeRecordings()`, `UpdaterService.applyPendingOnQuit()`.
Deferred queue is lost on quit (by design).

## 10. Model memory management
| Model | Loaded | Unloaded |
|---|---|---|
| ASR (TranscriptionService) | live loop start (`ensureLoaded(currentWhisperModelId)`); `process()` step 5 | phantom discard; stop with no audio files; end of `process()` if not recording; before local summary load if not recording; drain finished & idle. `unload()` is a no-op while status `.transcribing`. |
| Summary MLX (SummaryService) | `makeSummary` local path | immediately after every summarize attempt (success/fail/abort); drain finished |
| LiveLLM | `LiveContextEngine.start()` (local/keyless route) or first local pass | `stop()` (recording stop, overlay hide/toggle-off, ✕ dismiss, quit) |
RAM gate: `hasEnoughRAM(minGB, physicalGB) = physicalGB >= minGB − 0.5`, physicalGB =
`ProcessInfo.physicalMemory / 2^30` (SummaryService.swift:168). SummaryService default need 4 GB if unknown,
LiveLLM 8. Fail → `.error("low-memory")` → toast `toast.summaryLowMemory`. No silent fallback to smaller model.
MLX cacheLimit 128 MiB in both.

## 11. Timers / polling inventory
- Toast dismiss 2.6 s. Live Whisper tick 1.8–4.0 s adaptive. TinyASR consumer poll 100 ms, overlay tick 1.8 s.
- RecordingEngine ticker 0.2 s (elapsed/levels). CallDetect 1.0 s timer, 3-tick debounce.
- Summary pre-load breather 200 ms. Quit drain 100 ms × ≤80. Overlay watchdogs 6/20 s, probe 30 s cooldown, 10 s race,
  8 s request timeout, 45 s self-heal; flush 250 ms.
- RecordingView reveal timer 0.03 s (UI, SpecShellScreens).

## 12. Integrations

### 12.1 Calendar titles (EventKit) — Core/Integrations/CalendarTitles.swift
- Toggle `ember.calendarTitles` default false. Access: `EKEventStore.authorizationStatus(for:.event)`:
  `.fullAccess`→granted, `.notDetermined`, else denied. Request: `EKEventStore().requestFullAccessToEvents()`.
- Read only at recording start: `store.predicateForEvents(withStart: now−60 s, end: now+180 s, calendars: nil)`;
  `events(matching:)` → candidates (title ?? "", start, end, isAllDay).
- `pick`: drop all-day; trim titles; drop empty; keep if ongoing (`start ≤ date ≤ end`) or upcoming (`start > date`
  and `start−date ≤ 180 s`); max by start (latest-starting wins).
- Effect: meeting created with that title; AI rename skipped (session-scoped dict); export uses calendar title.
- Requires Info.plist `NSCalendarsFullAccessUsageDescription` (see app plist).

### 12.2 Sage — Core/Integrations/SageIntegration.swift
- bundleId `com.sage.app`. `appURL`: `/Applications/Sage.app` if exists; else
  `NSWorkspace.urlForApplication(withBundleIdentifier:)` if path exists and not containing `/.Trash/`,
  `/Build/Products/`, `/DerivedData/`. `isInstalled = appURL != nil`.
- URL: `sage://open?path=<abs path>[&root=<export folder>]` via URLComponents (percent-encoded query).
- `open(file, root)`: if a handler exists for the link (`urlForApplication(toOpen:)`) → `NSWorkspace.open(link)`;
  else `openApplication(at: sage, configuration: .init())`. No files/IPC other than the shared exported .md
  (Sage watches it; Ember's editor watches it back — see SpecMeetingsSettings).

### 12.3 Markdown/Obsidian export — Core/Export/SummaryExport.swift
- Folder: `ember.exportFolder`, empty/unset → `~/Documents/Ember`. Written automatically after every summary
  persist and every editor save. No toggle to disable (folder always non-empty).
- Path: `<folder>/<dd.MM.yyyy>/<fileName>`; date folder created with intermediates.
- fileName: title with chars `/ \ : * ? " < > |` `\n \r \t` each replaced by `-` (split/join), trimmed; non-empty →
  `prefix(100) + ".md"`; else `HH-mm.md` of createdAt.
- Content (DateFormatter with default/system locale & time zone — not language-cached):
```
---
date: yyyy-MM-dd
time: "HH:mm"
device: "Mac"
type: "<tr(meeting.exportType)>"
tags: [meeting]
---

<markdown>\n
```
- Write: atomic UTF-8 overwrite, no conflict check; skip if folder or markdown empty. Renaming a meeting later does
  NOT move/delete the old file (a new summary writes a new filename; old file remains).
- `stripFrontMatter`: if starts `---\n` and has `\n---\n` → remainder trimmed; else unchanged.

### 12.4 Launch at login — Core/Integrations/LaunchAtLogin.swift
`SMAppService.mainApp`: `isEnabled = status == .enabled`, `needsApproval = status == .requiresApproval`;
`setEnabled(on)` → `register()`/`unregister()`, errors logged, returns actual `isEnabled`;
`openSystemSettings()` → `SMAppService.openSystemSettingsLoginItems()`. No UserDefaults mirror except the one-shot
`ember.launchAtLoginDefaulted`.

## 13. Formatting utilities (Core/Utilities/Format.swift)
- Formatter cache keyed `"<lang>|<format>"`, locale = bcp47 (en-US, ru-RU, zh-CN), lock-protected.
- `timecode(s)`: `s=max(0, round(s))` → `%02d:%02d` of `s/60, s%60` (minutes not wrapped at 60: 3725 s → "62:05").
- `duration(s, lang)`: total = max(0, round); h, m; if h==0 && m==0 && total>0 → `"<total> sec|сек|秒"`;
  h>0 → `"<h> h|ч|小时 <mm two-digit> min|мин|分钟"`; else `"<m> min"` (0 s → "0 min").
- `clock(date, lang)` = `HH:mm`.
- `DateGroup.of(date)`: today / yesterday (Calendar.current) / `.day(startOfDay)`.
- `MeetingSearch.filter(meetings, query, lang)`: trimmed lowercased; empty → all; looksLikeTime = contains ":" or
  (≥2 chars all digits); match title contains q OR (looksLikeTime && clock contains q).

## 14. Other Core logic (pure, port verbatim)
- `TranscriptMerge.merge` (Logic/AppLogic.swift:79-125): system kept; each mic seg (sorted) dropped if vs any system
  seg: STRICT (both ≥3 tokens, gap `max(starts) − min(ends) ≤ 6`, Jaccard ≥0.6 or containment ≥0.85) or BLEED
  (content tokens ≥5, mic interval within system ±1.5 s, LCS/content ≥0.65). Result sorted by start (stable sort).
  Tokenizer: lowercase unicode scalars, `CharacterSet.alphanumerics` runs; CJK runs (3040–30FF, 3400–4DBF, 4E00–9FFF,
  AC00–D7AF, F900–FAFF) → overlapping bigrams (single char kept). Content tokens: not in stoplist {уже тот как был это
  что все так вот там нет еще ещё the and was not you for}, len ≥3 or all-CJK.
- `SummaryMarkdown.extractTitle` / `tldrTitle` / `title(from:)` and generic list (AppLogic.swift:241-300);
  `SummarySanitize.dedupeSections/clean` (Jaccard 0.8, speaker prefix ≤15 chars) — consumed by SummaryService.
- `SummaryGrounding.roster/keyNumbers(cap 20)/verifiedFacts` (prefix-5 match ≥0.6, digits literal).
- `ReleaseNotes.localizedSection` (markers 🇬🇧/English, 🇷🇺/Русск, 🇨🇳/中文; strip from last `---`).
- `OnboardingLogic`: order ru,en,zh; endonyms; flags; subtitle table; `nextEnabled(state) = state == .ready`.

## 15. Data model types (Core/Models)
- `Meeting{id: String(UUID), title, createdAt, updatedAt, durationSeconds: Double?, participantCount: Int?, folderPath: String?, templateId: String ("" = default)}`.
- `TranscriptSegment{id (UUID string), meetingId, text, startSeconds, endSeconds, source: TranscriptSource}`; `timecode`.
- `TranscriptSource: mic | system | unknown` (persisted raw); `tag` "[mic]"/"[mac]"/nil.
- `MeetingSummary{tldr, decisions:[String], tasks:[SummaryTask{id,text,assignee?}], markdown, editedAt: Date?}`.
- `ModelDownloadState: absent | downloading(0…1) | ready | failed(String)`; `ModelBadge: recommended | balanced`.
- `SummaryModelSpec{id, repoId, displayName, sizeMB, contextTokens, ramHintGB, badge?, noteKey?}`; catalog default
  `qwen3:4b-2507`; 6 models (1.7b-dwq/1.7b/4b-2507/4b ramHint 8; 8b-dwq/8b ramHint 16), groups light/standard/max.
- `TranscriptionModelSpec{id, displayName, sizeMB, ramHintGB, badge?, engine}`; default `openai_whisper-large-v3_turbo`,
  tinyASR id `tinyasr-en-ru-uk`; unknown ids → whisperKit.
- `ModelPaths`: appSupport `~/Library/Application Support/Ember` (created); whisper
  `…/models/argmaxinc/whisperkit-coreml/<v>`; gigaam `…/models/gigaam/<v>`; tinyasr `…/models/tinyasr/<v>`;
  MLX `~/Library/Caches/models/<repoId>`; `dirSize`.
- `GigaAMFiles`: repo `csukuangfj/sherpa-onnx-nemo-transducer-giga-am-v3-russian-2025-12-16`, files encoder.int8.onnx,
  decoder.onnx, joiner.onnx, tokens.txt.

## 16. UserDefaults keys touched by this layer
`ember.purgedDemo` (bool, one-shot), `ember.launchAtLoginDefaulted` (bool, one-shot), `ember.onboarded` (false),
`ember.language` (system-derived), `ember.autoSummary` (true), `ember.notifications` (true), `ember.notifyOnStart`
(true), `ember.deferredProcessing` (false), `ember.calendarTitles` (false), `ember.liveOverlay` (false),
`ember.liveOverlayModel` ("auto"), `ember.liveOverlayLocalModel` ("qwen3:1.7b-dwq"), `ember.summaryModel`
(qwen3:4b-2507), `ember.whisperModel` (large-v3_turbo), `ember.summaryTemplate` ("" → standard), `ember.exportFolder`
("" → ~/Documents/Ember), `ember.deepseekModel`, `ember.seededStarterTemplates.v1`, `ember.templatesLanguage`,
`ember.templatesVersion` (current 5). DeepSeek key: SecretStore encrypted file, not defaults.

Template seeding (Summary/BuiltinTemplates.swift:44-62): run if never seeded OR language changed OR version < 5.
First seed writes all 8 built-ins (Standard.md, daily, interview, one-on-one, final interview, todo, demo, grooming)
in current language; later refreshes rewrite only built-ins still present (deleted stay deleted). Custom files untouched.

---

## Port risks / hard parts
1. Main-actor single-threaded semantics with interleaving at awaits — must reproduce exact await points or the
   deferred-queue/interrupt logic (interruptedIds, front-requeue) races.
2. Cooperative abort of detached compute (ASR/MLX) + quit drain counting `hasInFlightWork` — Rust needs an atomic
   in-flight counter around every FFI decode and abort flags checked per window/chunk/token.
3. `async let` concurrent mic/system final ASR on one TranscriptionService — engine must be callable concurrently.
4. KV-prefix-cache reuse (token diff + trim) in LiveLLM requires an MLX binding exposing cache offset trimming.
5. Calendar via EventKit full-access API (macOS 14+), SMAppService, UNUserNotificationCenter delegate presentation —
   all need objc2 bindings + correct Info.plist/entitlements and stable signing identity (ad-hoc re-signs reset TCC).
6. String-length semantics: Swift `String.count` = grapheme clusters (live context thresholds 200/250/1600/4000,
   title prefix 80/64/100, fileName prefix). Use `unicode-segmentation` graphemes.
7. `CharacterSet.alphanumerics` (Unicode L*, M*, N*) for tokenizers — use matching Unicode categories, not ASCII.
8. DateFormatter in SummaryExport uses system locale/timezone (not app language) — keep that.
9. No sleep/wake handling: behaviour post-wake depends on audio stack; replicate "no special handling".

## Open questions
- Whether `cloudErrorToastShown` never resetting (once per app run) is intended — port as-is.
- Regenerate ignores deferred mode and auto-summary toggle; and isSummarizing single-flight makes a regenerate during
  a running pipeline summary silently do nothing but still show/clear "summarize" stage — port as-is?
- Old exported file is never removed after AI rename/user rename — confirm desired.
- Auto-record before onboarding is possible (no guard) — confirm.

## Behavioral test checklist
- [ ] First launch: language derived & persisted; demo meetings purged once; launch-at-login registered once; notif auth asked.
- [ ] Persistence degraded → error toast at launch.
- [ ] Manual start: mic denied toast; engine failure toast; success → toast reminder vs started per notifyOnStart; notification.
- [ ] Auto start on call; auto stop on call end; auto session < 25 s discarded with toast; manual stop of auto session < 25 s is saved.
- [ ] Call end does not stop a manual recording.
- [ ] Calendar title chosen (ongoing/upcoming ≤180 s, latest start, all-day ignored) and not overwritten by AI title.
- [ ] Live transcript updates ~1.8 s (Whisper/GigaAM), silence causes no decode, >30 s window force-locks.
- [ ] TinyASR live: per-channel partials, single failure toast.
- [ ] Pause/resume: elapsed frozen, live loop idle while paused.
- [ ] Stop → meeting appears immediately with live transcript, stage "transcribe 1/2" then "summarize 2/2", final transcript replaces live when longer.
- [ ] Empty-capture fallback via mixed file.
- [ ] Summary: DeepSeek success; DeepSeek failure → warn toast + local; low-memory toast; generic failure toast; AI title rename; export file in dated folder with front matter; summary-ready toast + notification.
- [ ] Auto-summary off → plan has single stage, no summary.
- [ ] Deferred mode: stop → queued toast/notification, "queued N of M", drains after call; new call interrupts drain and job returns to front instantly; summary-only requeue; deleting a queued meeting removes spill files; turning toggle off still drains.
- [ ] Regenerate: stage summarize 1/1, toast, template pinned.
- [ ] Edited summary save writes DB editedAt and export file.
- [ ] Overlay: hidden when toggle off / no key & no local model; appears collapsed top-right; ✕ hides for session; toggling during recording shows/hides; first block after 200 chars, next after 250; same topic enriches (≤10 points then new block); cloud failure toast once + local fallback + 30 s probe restore; degraded after 3 empty passes with no entries; live.log written.
- [ ] Quit idle → immediate; quit while recording → live transcript saved as meeting; quit while processing → waits ≤8 s, no crash.
- [ ] Menubar items per state; icon changes while recording; Show re-creates closed window.
- [ ] Format: timecode, duration (sec/min/h variants in 3 langs), clock, Today/Yesterday grouping, search by time.
- [ ] Notifications shown while app frontmost; disabled by toggle.

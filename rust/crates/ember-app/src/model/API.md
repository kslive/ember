# ember-app model — view-facing API (T21, owner AppModel)

Port of `App/Sources/AppModel.swift` + the non-UI parts of `EmberApp.swift` (AppDelegate,
MenuBarContent actions). Everything is **main-thread only** (`Rc`, like `@MainActor`).
Screens bind to the published state below. `model::State` is `ember_ui::State` (re-exported with
`Binding`, `invalidate`): every `set`/`update` invalidates all UI hosts.

```rust
use ember_app::lifecycle::{self, AppContext, TerminateReply};
use ember_app::model::{AppModel, AppRoute, MenuBarState, OverlayApi, State, UpdaterModel};
```

## Startup / app delegate (`lifecycle`)

| Rust | Swift |
|---|---|
| `lifecycle::launch(mtm) -> AppContext` — env `CI_DISABLE_NETWORK_MONITOR=1`, then `LocaleManager`, `ThemeManager`, `SettingsStore`, `UpdaterModel::system()`, `TemplateStore::new(mtm)`, `AppModel::new(Services::system())` | `EmberApp.init` + `@StateObject`s (APP:49-60), `AppModel.init` (AM:96-137) |
| `AppContext { locale: State<LocaleManager>, theme: State<ThemeManager>, settings: State<SettingsStore>, updater: Rc<UpdaterModel>, templates: Rc<TemplateStore>, model: Rc<AppModel>, onboarded: State<bool> }` | environment objects, `@AppStorage("ember.onboarded")` |
| `ctx.did_finish_launching()` | `applicationDidFinishLaunching` → notification delegate (`willPresent → [.banner,.sound,.list]`) |
| `ctx.did_become_active()` | `NSApplicationDidBecomeActive` → `updater.didBecomeActive()` |
| `ctx.main_window_appeared()` | window `.task { if onboarded { updater.checkInBackground() } }` |
| `ctx.language_changed()` | `.onChange(of: locale.language) { templates.reload() }` |
| `ctx.complete_onboarding()` | `OnboardingView(onComplete: { onboarded = true })` |
| `ctx.should_terminate(reply) -> TerminateReply::{Now, Later}`; on `Later` call `reply(true)` → `NSApp.reply(toApplicationShouldTerminate:)` after the drain (≤ 8 s) | `applicationShouldTerminate` (APP:25-32) |
| `ctx.will_terminate()` — purge recordings, then `UpdaterService::apply_pending_on_quit` | `applicationWillTerminate` (APP:34-37) |
| also free fns `lifecycle::should_terminate(&model, reply)`, `lifecycle::will_terminate(&model)` | |

`AppModel::new` runs the Swift init order: store forwarding, service listeners, engine-status sink,
call detection start, `purgeRecordings`, notification authorization, demo purge once
(`ember.purgedDemo`), degraded-DB toast, launch-at-login default once
(`ember.launchAtLoginDefaulted`; only flavors with `register_login_item_on_first_launch`),
calendar re-request when titles are on and access is undetermined.

## Published state (`AppModel`)

| Rust | Swift | notes |
|---|---|---|
| `pub route: State<AppRoute>` (`Home`/`Meetings`/`Settings`) | `@Published var route` | read/write (sidebar binding) |
| `pub selected_meeting_id: State<Option<String>>` | `selectedMeetingId` | read/write |
| `pub renaming: State<Option<Meeting>>` | `renaming` | sheet trigger, read/write |
| `pub deleting: State<Option<Meeting>>` | `deleting` | confirmation trigger, read/write |
| `pub live_segments: State<Vec<TranscriptSegment>>` | `liveSegments` | merged live transcript |
| `pub toast: State<Option<ToastInfo>>` | `toast` | auto-clears after 2.6 s |
| `processing_ids() -> HashSet<String>`, `is_processing(id)` | `processingIds`, `isProcessing(_:)` | private(set) |
| `processing_stage(id) -> Option<ProcessingProgress>`, `processing_stages()` | `processingStages[id]` | queued N/M, transcribe/summarize step/total |
| `revision() -> i64` | `revision` | reload key of the detail view (`"\(id)#\(revision)"`) |
| `meetings() -> Vec<Meeting>` (newest first) | `store.meetings` | |
| `transcript(id)`, `summary(id)`, `meeting(id)` | `store.transcript`, `store.summary`, `meeting(_:)` | |
| `persistence_degraded()` | `store.persistenceDegraded` | |
| `is_recording_active()` | `isRecordingActive` | recording ∨ paused ∨ starting |
| `engine_status() -> RecordingStatus`, `levels() -> [f64; 15]`, `elapsed() -> f64` | `engine.status/levels/elapsed` | |
| `transcription_status()`, `transcription_states() -> HashMap<id, ModelDownloadState>` | `transcription.status/states` | Settings/Onboarding cards |
| `summary_status()`, `summary_states()` | `summary.status/states` | |
| `call_active()` | `callDetect.callActive` | |
| `live_phase() -> Phase`, `live_entries() -> Vec<LiveContextEntry>`, `live_context_can_serve()` | `liveContext.phase/entries/canServe` | overlay + Settings live card |
| `menu_bar_symbol()` | `waveform.circle.fill` / `waveform` | |
| `menu_bar_state(onboarded) -> MenuBarState::{NotOnboarded, Recording{paused}, Idle}` | `MenuBarContent` item set | |
| `exported_summary_url(&Meeting) -> Option<PathBuf>` | `exportedSummaryURL(for:)` | file the editor watches |

## Actions (`AppModel`, `self: &Rc<Self>` where Swift spawned a `Task`)

| Rust | Swift |
|---|---|
| `start_recording(auto: bool)` (UI passes `false`) | `startRecording(auto:)` |
| `stop_recording(lang: AppLanguage, discard_if_phantom: bool)` (UI: `(locale.language, false)`) | `stopRecording(language:discardIfPhantom:)` |
| `pause_recording()`, `resume_recording()` | `engine.pause()`, `engine.resume()` (menu bar, recording screen) |
| `show_toast(text, ToastTone)` | `showToast(_:tone:)` |
| `regenerate(id)` | `regenerate(meetingId:)` |
| `save_edited_summary(id, md)` — the summary editor's `onSave` (debounced by the editor model) | `saveEditedSummary(meetingId:markdown:)` |
| `rename(id, title)` | `rename(_:to:)` |
| `set_meeting_template(id, template_id)` | `setMeetingTemplate(_:templateId:)` |
| `confirm_delete(id)` | `confirmDelete(_:)` |
| `request_delete_selected()` | `requestDeleteSelected()` |
| `select_adjacent_meeting(delta)` | `selectAdjacentMeeting(_:)` |
| `sync_live_overlay()` — call when the live-overlay toggle changes during a recording | `syncLiveOverlay()` |
| `close_live_overlay()` — overlay ✕ | `OverlayController` `onClose` |
| `set_overlay(Box<dyn OverlayApi>)` — install the real `OverlayController` (`is_visible`, `dismissed_for_session`, `show`, `hide`, `end`, `dismiss_for_session`); default `HeadlessOverlay` | `overlayController` |
| `start_transcription_download(id)`, `cancel_transcription_download(id)`, `cancel_all_transcription_downloads()`, `delete_transcription_model(id)`, `refresh_transcription_states()` | `transcription.startDownload/cancelDownload/cancelAllDownloads/delete/refreshStates` |
| `start_summary_download(id, repo)`, `cancel_summary_download(id, repo)`, `cancel_all_summary_downloads()`, `delete_summary_model(id, repo)`, `refresh_summary_states()` | `summary.*` |
| `begin_quit_drain() -> bool`, `await_quit_drain().await`, `purge_recordings()` | `beginQuitDrain()`, `awaitQuitDrain()` (use `lifecycle` instead) |

Menu bar (`MenuBarContent`): Start = activate window + `start_recording(false)`; Pause/Resume;
Stop = `stop_recording(locale.language, false)` + activate; Settings = `route.set(Settings)` +
activate; Show = activate; Quit = `NSApp.terminate`.

## Updater (`UpdaterModel`, `ctx.updater`)

| Rust | Swift |
|---|---|
| `is_enabled()` | updater compiled in (dev flavor without `EMBER_UPDATE_FEED` → false; UI shows idle) |
| `phase() -> UpdaterPhase` | `phase` (Home pill, Settings › Updates; mapping in ember-updater API.md) |
| `whats_new() -> Option<WhatsNew>`, `whats_new_text(lang) -> Option<(version, localized body)>` (release notes only), `showcase_shown()`, `show_whats_new()` (Settings › Updates re-opens the 2.0 showcase) | `whatsNew` + `ReleaseNotes.localizedSection` |
| `auto_update()`, `set_auto_update(bool)` | `autoUpdate` |
| `current_version()`, `last_check()` | `currentVersion`, `lastCheck` |
| `check_now()`, `update()`, `restart()`, `dismiss_whats_new()`, `check_in_background()`, `did_become_active()` | same |

## Threading / runtime (`model::runtime`)

`spawn(fut) -> Task` = `Task { @MainActor … }` (polled only on main via `run_on_main`);
`Task::{cancel, is_cancelled, is_finished, join}`; `is_cancelled()` = `Task.isCancelled`;
`sleep(d)` = `try? await Task.sleep` (early on cancel); `yield_now()`; `run_blocking(name, f)` =
awaited detached work on a worker thread; `cancel_token()` = an `http::CancelToken` cancelled with
the current task. Service listeners hop to main and update the published mirrors.

## Services (`services.rs`)

`Services { store, recorder, asr, summary, call_detect, live_context, platform }` with traits
`RecorderApi`, `AsrApi`, `SummaryApi`, `LiveContextApi`, `CallDetectApi`, `PlatformApi`;
`Services::system()` = the real `MeetingStore::new()`, `RecordingEngine`, `TranscriptionService`,
`SummaryService`, `CallDetectService`, `LiveContextEngine`, `SystemPlatform`. Tests and the
headless e2e (`tests/`) substitute their own implementations.

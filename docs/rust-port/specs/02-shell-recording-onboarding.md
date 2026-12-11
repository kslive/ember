# 02 — App shell, windows, recording screens, LIVE overlay, onboarding

Source of truth: `native/` at release/1.7.1. Paths below are relative to `native/`.
Design tokens (`EmberColor.*`, `EmberType.*` Geist / Geist Mono, light/dark hex values), `EmberIcon` glyph paths,
`EmberButton`, `EmberDialog`, `RenameDialog`, `EmberModelCard` are specified in the Design System spec (SpecDesignSystem);
this doc names them and gives every use-site parameter. Meeting detail / Settings screens → SpecMeetingsSettings.
Pipeline / processing stages → SpecAppFlows. Updater state machine → SpecDataOTA.

Constants used everywhere: `EmberRadius.sm=8, md=11, lg=14, pill=999` (`Modules/Core/DesignSystem/Sources/Tokens/EmberTokens.swift:3-8`).

---

## 1. App entry, process model

`App/Sources/EmberApp.swift`

- `@main struct EmberApp: App` with `@NSApplicationDelegateAdaptor(AppDelegate.self)` (:46-48).
- `init()` (:57-60): `setenv("CI_DISABLE_NETWORK_MONITOR","1",1)` (swift-transformers knob — irrelevant for Rust unless the same lib is used), then `EmberFonts.register()` (registers bundled Geist fonts via CTFontManager — DesignSystem spec).
- Global state objects created once, in this order: `LocaleManager`, `ThemeManager`, `SettingsStore`, `UpdaterService`, `TemplateStore`, `AppModel` (:49-54). `AppModel.init` side effects (App/Sources/AppModel.swift:80-136), executed at launch regardless of onboarding:
  1. Forward child `objectWillChange` (store, engine, transcription, summary).
  2. CallDetectService.start() (auto-record on calls).
  3. `RecordingEngine.purgeRecordings()` (delete stray temp audio).
  4. `UNUserNotificationCenter.current().requestAuthorization(options:[.alert,.sound])` — **notification permission prompt appears at first launch, over onboarding** (:116).
  5. One-time `ember.purgedDemo` flag → `store.purgeDemo()`.
  6. If `store.persistenceDegraded` → toast `toast.persistenceDegraded` (error tone).
  7. One-time `ember.launchAtLoginDefaulted` → `LaunchAtLogin.setEnabled(true)` (SMAppService.mainApp.register — see SpecMeetingsSettings).
  8. If calendar titles setting on and `EKEventStore.authorizationStatus(for:.event) == .notDetermined` → request access.
  9. `AppDelegate.model = self`.
- **Activation policy**: none set; Info.plist has no `LSUIElement` → regular app, **Dock icon always shown**, plus a MenuBarExtra status item. Closing the main window does not quit (SwiftUI `Window` scene: app stays alive with menu-bar item; Dock icon remains). `[INFERENCE]` clicking the Dock icon when the window is closed reopens the `Window` scene (SwiftUI default reopen behaviour) — Rust must implement `applicationShouldHandleReopen:hasVisibleWindows:` → show/create main window.
- **Single instance**: no explicit handling; relies on LaunchServices (one instance per bundle id). Nothing to port beyond normal bundle behavior.
- Info.plist (`App/Resources/Info.plist`): `CFBundleDisplayName=Ember`, category `public.app-category.productivity`, `NSMicrophoneUsageDescription` = "Ember needs access to your microphone to record meeting audio.", `NSAudioCaptureUsageDescription` = "Ember needs to capture system audio to record what the other participants say.", `NSCalendarsUsageDescription` and `NSCalendarsFullAccessUsageDescription` = "Ember reads your calendar only at recording start, to name the meeting after the event happening at that time.", `NSHighResolutionCapable=true`, copyright "Ember — privacy-first local AI meeting assistant.". Deployment target macOS 14.4 (`Project.swift:16`), bundle id `com.kslff.ember` (:119).
- Entitlements (`App/Ember.entitlements`): app-sandbox **false**, device.audio-input, device.microphone, cs.disable-library-validation, cs.allow-jit, network.client, personal-information.calendars — all true.

### AppDelegate (`EmberApp.swift:12-44`)
| Callback | Behavior |
|---|---|
| `applicationDidFinishLaunching` | `UNUserNotificationCenter.current().delegate = self` |
| `applicationShouldTerminate` | If `model.beginQuitDrain()` false → `.terminateNow`. Else return `.terminateLater`, then async `await model.awaitQuitDrain()` → `NSApp.reply(toApplicationShouldTerminate:true)`. |
| `applicationWillTerminate` | `RecordingEngine.purgeRecordings()`; `UpdaterService.applyPendingOnQuit()` |
| `userNotificationCenter(_:willPresent:)` | completion `[.banner, .sound, .list]` (show notifications even when frontmost) |

Quit drain (`AppModel.swift:1057-1096`): `mustDrain = TranscriptionService.hasInFlightWork || !processingIds.isEmpty || isRecordingActive`. If draining: set `isQuitting`, cancel live + drain tasks, `overlayController.end()`, `liveContext.stop()`, `summary.requestAbort()`, `transcription.requestAbort()`; if recording: keep live segments whose text `hasSpeech`, stop engine, **delete** mic/system files, and if any speech segments, upsert Meeting(title = calendar title ?? default title, createdAt = start, duration = elapsed) + save transcript; reset engine. `awaitQuitDrain`: poll up to 80× every 100 ms (8 s cap), return after 3 consecutive samples with `hasInFlightWork == false`.

Default meeting titles (`AppModel.swift:1039-1046`): ru "Новая запись", zh "新录音", en "New recording".

---

## 2. Scenes / windows

### 2.1 Main window (`EmberApp.swift:63-84`)
- SwiftUI `Window("Ember", id: "main")` — single-instance window scene (not WindowGroup). Title "Ember" (hidden).
- `.windowStyle(.hiddenTitleBar)` + `.windowResizability(.contentMinSize)`; content `.frame(minWidth: 920, minHeight: 600)` → window min content size 920×600, no max.
- `WindowConfigurator` (`AppShell.swift:216-233`), applied whenever AppShell is in the hierarchy (NOT during onboarding — onboarding gets only `.hiddenTitleBar`): on make/update, async on main: `styleMask.insert(.fullSizeContentView)`, `titlebarAppearsTransparent = true`, `titleVisibility = .hidden`. Traffic lights remain visible, at standard position, drawn over content (sidebar top padding 44 leaves room). No toolbar.
- Net NSWindow config for Rust: `styleMask = titled|closable|miniaturizable|resizable|fullSizeContentView`, `titlebarAppearsTransparent=YES`, `titleVisibility=NSWindowTitleHidden`, `contentMinSize=920×600`, background = `EmberColor.bg` painted by content (whole content `.ignoresSafeArea(.container, edges: .top)`).
- Frame autosave: SwiftUI autosaves with name `main` → UserDefaults key **`NSWindow Frame main`** (observed on this Mac: `"237 182 920 632 0 0 1728 1084 "`). Rust: `setFrameAutosaveName("main")` reproduces the identical key/format, so existing user frames carry over.
- Default first-launch size `[INFERENCE]`: SwiftUI uses content ideal size, effectively the min 920×600 (+titlebar → 632 high as observed), centered.
- Close (red X) **deallocates** the window. Menu-bar "Show"/"Start"/"Stop"/"Settings" call `openWindow(id:"main")` then `NSApp.activate(ignoringOtherApps:true)` (`EmberApp.swift:135-138`), recreating it. Rust: either keep the NSWindow and `orderOut` on close (`isReleasedWhenClosed=false`) and `makeKeyAndOrderFront` + activate on show — behaviorally identical.
- Root content: `onboarded ? AppShell : OnboardingView` where `onboarded = @AppStorage("ember.onboarded")` default false (:55,64-70). Environment: locale, theme, settings, updater, templates. `.preferredColorScheme(theme.theme.colorScheme)` (auto → nil = system). `.id(theme.accentId)` — **changing accent rebuilds the entire view tree** (state such as search query/scroll resets). `.task { if onboarded { updater.checkInBackground() } }`. `onChange(locale.language) → templates.reload()`.
- Switching onboarding→shell is an instant swap (no transition).

### 2.2 MenuBarExtra (`EmberApp.swift:86-130`)
- Default `.menu` style (a plain NSMenu). Status item image = SF Symbol `waveform.circle.fill` while `isRecordingActive` else `waveform` (template image). `isRecordingActive = engine.status ∈ {recording, paused, starting}` (`AppModel.swift:189-191`).
- Not onboarded: single item `menubar.quit` → `NSApp.terminate(nil)`.
- Onboarded:
  - If recording active: `menubar.resume` (if status == .paused → `engine.resume()`) else `menubar.pause` (`engine.pause()`); then `menubar.stop` → `model.stopRecording(language: locale.language)` then activateApp.
  - Else `menubar.start` → activateApp, then `model.startRecording()`.
  - separator; `menubar.settings` → `route = .settings`, activateApp; `menubar.show` → activateApp; separator; `menubar.quit`.
- No keyboard equivalents in menu items. Strings: en "Start recording / Pause recording / Resume recording / Stop recording / Settings / Show Ember / Quit Ember"; ru "Начать запись / Пауза записи / Продолжить запись / Остановить запись / Настройки / Показать Ember / Выйти из Ember".
- Rust: NSStatusBar.systemStatusBar.statusItemWithLength(NSVariableStatusItemLength), `button.image = NSImage(systemSymbolName:accessibilityDescription:)` with `isTemplate`; rebuild NSMenu on `menuNeedsUpdate:` (labels depend on live state and language).

### 2.3 App menu bar (main menu)
No `.commands {}` modifier → default SwiftUI menus (Ember: About/Settings…(absent, no Settings scene)/Hide/Quit ⌘Q; Edit with standard cut/copy/paste/undo; View (Enter Full Screen); Window; Help). `[INFERENCE]` Rust should build the standard AppKit main menu: App (About Ember, Hide ⌘H, Hide Others ⌥⌘H, Show All, Quit ⌘Q), Edit (Undo/Redo/Cut/Copy/Paste/Select All — required for text fields), View (Toggle Full Screen ⌃⌘F), Window (Minimize ⌘M, Zoom), Help. ⌘Q goes through `applicationShouldTerminate`.

### 2.4 Keyboard shortcuts (shell only, not onboarding)
| Key | Where | Action |
|---|---|---|
| ⌘R | hidden button `AppShell.swift:85-95` | toggle: recording active → `stopRecording(language)`; else `startRecording()` |
| ⌘, | same | `route = .settings` |
| ⌘F | hidden button `Sidebar.swift:41-45` | focus sidebar search field |
| Esc | in search field (`Sidebar.swift:70`) | clear query + unfocus |
| ⌘⌫ (keyCode 51 + command) | NSEvent local monitor `AppShell.swift:104-115` | if `route == .meetings && selectedMeetingId != nil` → `requestDeleteSelected()` (opens delete dialog), swallow event |
| ↑ (126) / ↓ (125) | same monitor, only when first responder is not `NSText` | `selectAdjacentMeeting(-1 / +1)`, swallow |

Monitor is bypassed entirely (event passes through) when rename or delete dialog is open. Monitor: `NSEvent.addLocalMonitorForEvents(matching:.keyDown)`, installed on AppShell appear, removed on disappear. Note ↑/↓ work even when not on meetings route — `selectAdjacentMeeting` sets `route = .meetings` (`AppModel.swift:997-1003`), and with no selection picks index 0; clamps, no wrap (`Nav.adjacentIndex`, `Core/Sources/Logic/AppLogic.swift:20-24`). List = `store.meetings` order (store sorted newest-first). Note: on Home with a TextField not focused, pressing ↑/↓ jumps into Meetings.

---

## 3. Shell layout (`AppShell.swift:22-64`)

```
HStack(spacing 0) [ Sidebar(width W) | divider 1pt | mainContent(maxW/H ∞) ]
  .frame(min 920×600) .contentTransition(.opacity)
  .animation(.easeInOut 0.3, value: locale.language)   // language switch cross-fades text
  .background(EmberColor.bg) .ignoresSafeArea(top)
  overlay 1: dialogs (rename / delete) — each .transition(opacity + scale 0.97), animated easeInOut 0.18
  overlay 2: What's New modal (opacity + scale 0.97)
  overlay(.bottom) 3: toast, padding bottom 28, transition move(bottom)+opacity, animation spring(response 0.4, damping 0.85) on model.toast
```
Z-order bottom→top: content, dialogs, What's New, toast.

### 3.1 Sidebar width / divider
- `@AppStorage("ember.sidebarWidth")` Double default **266**, clamp [**220**, **460**] (:15-20).
- Divider: 1pt `EmberColor.border` rectangle, full height, overlaid by an 11pt-wide clear hit area centered on it. Hover → `NSCursor.resizeLeftRight.push()`, exit → `pop()`. Drag (global coords): on first change capture start width; `width = clamp(start + translation.x)`; written to UserDefaults live on every change; end clears start. No animation.

### 3.2 Toast (`DesignSystem/Components/EmberToast.swift`, `AppModel.swift:170-177`)
HStack(spacing 10)[ circle 8×8 tone color, text `EmberType.medium(13.5)` `text` ] padding h16 v12, bg `surface2`, 1pt `border` stroke, radius 12, shadow black 35% r22 y10. Tone colors: info→accent, good→good, warn→warn, error→rec. Auto-dismiss after **2.6 s**; a new toast replaces the old and restarts the timer.
Toasts relevant here: `toast.recStarted` (info) or `toast.recReminder` (warn, when `ember.notifyOnStart` on), `toast.micDenied` (error), `toast.recFailed` (error), `toast.recStopped` (info), `toast.recQueued` (info, deferred mode), `toast.autoDiscarded` (info), `toast.summaryReady` (good), `toast.persistenceDegraded` (error), `"DeepSeek: <reason>"` (warn, first live-overlay cloud failure).

### 3.3 Dialogs (`AppShell.swift:136-148`)
- Rename (if `model.renaming`): `RenameDialog(initial: title, title: dialog.rename.title, confirm: common.save, cancel: common.cancel)`; confirm → `rename(id, to:)` (trim; empty ignored; closes). Cancel → `renaming = nil`.
- Delete (else if `model.deleting`): `EmberDialog(tone: .danger, title: dialog.delete.title, message: dialog.delete.msg, confirm: common.delete, cancel: common.cancel)`; confirm → `confirmDelete` (remove from deferred queue, delete, if it was selected → selection nil + route home).
Visuals of both dialogs: DesignSystem spec.

### 3.4 Routing (`AppModel.swift:13-17`, `AppShell.swift:150-178`)
`enum AppRoute { home, meetings, settings }`, default `.home`, not persisted.
- `.home`: recording active → `RecordingView`; else `HomeIdleView(isEmpty: store.meetings.isEmpty, updateBanner, onUpdate, onStart: startRecording)`.
- `.meetings`: selected meeting exists → `MeetingDetailContainer` (`.id(meetingId)` — fresh view per meeting; loads transcript+summary on `task(id: "\(id)#\(revision)")`) → SpecMeetingsSettings. Else empty pane: blank `bg`.
- `.settings`: `SettingsView`.
No transition animation between routes (instant swap).

---

## 4. Sidebar (`App/Sources/Sidebar.swift`)

```
VStack(alignment .leading, spacing 18)
  logo
  searchField
  nav
  [recordingIndicator]   if isRecording && route != .home
  ScrollView(indicators never){ meetingsSection.padding(bottom 8) }  maxH ∞ top-aligned
padding h16, top 44, bottom 16; width = W; bg EmberColor.bg
```
- **Logo** (:47-60): HStack(spacing 9) [ Circle 9×9 fill `accent`, `haloPulse(accent, maxScale 2.6)`, shadow accent 70% r5 ; Text "ember" `medium(17)` tracking −0.17 `text` ], padding h8.
- **Search** (:62-83): HStack(spacing 10)[ icon `.search` 15 lw2 `text3`; plain TextField placeholder `sidebar.search`, `regular(13.5)` `text`; if query non-empty: button icon `.close` 13 lw2 `text3` (clears) with pointing-hand cursor ], padding h12, height 40, bg `surface`, radius 11. Query is local @State (not persisted; lost on rebuild).
- **Nav** (:97-122): VStack(spacing 3): Home (`.home` glyph, `nav.home`), Settings (`.settings` glyph, `nav.settings`). There is **no Meetings nav item**. Item: HStack(spacing 11)[ icon 17 lw1.8, Text 14 ], padding h12, height 38, radius 10. Active (route == target): icon+text `accentText`, font medium, bg `accentWeak`. Inactive: `text2`, regular, clear bg. Hover: `emberHover(cornerRadius 10)` = overlay `Color.primary.opacity(0.06)` (white in dark / black in light), easeOut 0.12, pointing-hand cursor.
- **Recording indicator** (:86-95): `RecordingBadge(label: recording.status, timecode: mm:ss(elapsed))` full width leading, padding h4; tap → `route = .home`. Elapsed updates every 0.2 s (`RecordingEngine` ticker).
- **Meetings section** (:128-206):
  - Grouping: `MeetingSearch.filter(meetings, query, language)` → sort by `createdAt` desc → group by `DateGroup` (today / yesterday / startOfDay) preserving order. Filter: trimmed lowercased query; matches title `contains`, or if query contains ":" or (≥2 chars, all digits) also matches `HH:mm` of createdAt (`AppLogic.swift:6-14`).
  - Group label: `sidebar.today` / `sidebar.yesterday` / date formatted with locale `bcp47`: zh `M月d日` (same year) / `yyyy年M月d日`; else `d MMM` / `d MMM yyyy`.
  - Empty (no groups): VStack(alignment leading, spacing 14)[ header "sidebar.meetings" mono 10.5 tracking 1.05 UPPERCASE `text3`; box: searching (trimmed query non-empty) → `sidebar.noResults`, else two lines `sidebar.empty1`, `sidebar.empty2`; VStack spacing 2, `regular(13)` `text3`, centered, full width, padding v22 h16, overlay RoundedRect r11 strokeBorder `borderStrong` lw1 dash [4] ], whole thing padding h12.
  - Non-empty: LazyVStack(spacing 1). Per group header: HStack[ label mono 10.5 tracking 1.05 uppercase ; Spacer ; count mono 10.5 ] `text3`, padding h12, top 12, bottom 6.
  - Row: selected = `selectedMeetingId == id && route == .meetings`. Tap → select + `route = .meetings`. VStack(alignment leading, spacing 3)[ "\(HH:mm) — \(title)" 13.5 (medium if sel else regular), `accentText` if sel else `text`, 1 line truncated tail ; if duration>0: `Format.duration` mono 11 `text3` ], full width leading, padding h12 v9, bg `accentWeak` if sel, radius 9, `emberHover(9)`.
  - Duration format (`Core/Utilities/Format.swift:37-55`): total=round(sec); if h==0&&m==0&&total>0 → "N sec/сек/秒"; h>0 → "H h MM min" (ru "ч"/"мин", zh "小时"/"分钟"); else "M min".
  - Context menu (right click): `ctx.rename` → `renaming = m`; `ctx.delete` (destructive, red) → `deleting = m`.
  - Processing state of a meeting is NOT shown in the sidebar.

---

## 5. Home idle screen (`Modules/Features/Recording/Sources/HomeIdleView.swift`)

```
VStack(spacing 0)
  header: HStack(spacing 8)[ Spacer, updatePill?, LanguageChip ] height 60, padding h26
  Spacer
  VStack(spacing 14)
    title  : isEmpty ? home.empty.title (display 36) : home.ready.title (display 38); tracking −0.76; text
    subtitle: home.empty.subtitle / home.ready.subtitle; regular 15; text2; centered; maxWidth 440
    VStack(spacing 20).padding(top 32)[ RecordButton ; Text home.shortcut mono 12 tracking 0.24 text3 ]
  Spacer
full size, bg EmberColor.bg
```
`isEmpty = store.meetings.isEmpty`. `home.shortcut` en "⌘R   to start" (three spaces).
`EmberType.display` = display face (DesignSystem spec).

### 5.1 Update pill = "update banner" (:30-47, AppShell.swift:117-134)
Shown only on Home idle (not during recording, not other routes). Text by `updater.phase`:
- `.available(r)` → `update.available` {v} ("Version {v} is available" / "Доступна версия {v}") — tap → `updater.update()`
- `.downloading(p)` → `update.downloading` {p = Int(p*100)} ("Downloading… {p}%") — tap no-op
- `.installing` → `update.downloading` with p=100 — no-op
- `.readyToInstall(r)` → `update.readyToInstall` {v} — tap → `updater.restart()`
- else hidden.
Visual: Button(EmberPressStyle) HStack(spacing 7)[ icon `.download` 13 lw1.8 `accentText` ; text `medium(12.5)` `accentText` ], padding h13, height 34, bg `accentWeak`, radius 9, pointing hand. Transition `.opacity + .move(edge: .top)` (animation only if an enclosing animation is active — practically appears with implicit/no animation `[INFERENCE]`).
`EmberPressStyle`: pressed scale 0.975, spring(response 0.25, damping 0.72).

### 5.2 LanguageChip (`DesignSystem/Components/LanguageChip.swift`)
SwiftUI `Menu` (borderless, no indicator, fixedSize). Label HStack(spacing 7)[ icon `.globe` 14 lw1.8 `text2`; `language.nativeName` regular 13 `text2` ] padding h14, height 34, stroke `border` 1 radius 9, emberHover(9). Menu items: every `AppLanguage.allCases` by `nativeName` → `locale.setLanguage`. Rust: NSMenu popped under the chip (`popUpMenuPositioningItem:atLocation:inView:`).

### 5.3 RecordButton (:85-114)
94×94 frame, circle hit shape, hover scale 1.03 (easeOut 0.15), pointing hand. Layers (ZStack, back→front):
1. Circle 76 fill `accent` with `haloPulse(accent, maxScale 1.45)`: behind it a same-size accent circle animating scale 1→1.45 and opacity 0.35→0, easeInOut 1.8 s, repeatForever **autoreverses** (so it breathes in and out, period 3.6 s).
2. Circle 94 strokeBorder `accent` 30% lw1.
3. Circle 76 fill `accent`, shadow accent 40% r30 y10.
4. Icon `.mic` 26 lw2 white.
Tap → `startRecording()`.

---

## 6. Recording screen (`Modules/Features/Recording/Sources/RecordingView.swift`)

Shown on route Home while `isRecordingActive` (status starting/recording/paused). Note `startRecording` sets `route = .home` first (`AppModel.swift:196-199`).

```
VStack(spacing 0)
  header  (height 60, padding h26, bottom hairline 1pt border)
     HStack(spacing 8)[ RecordingBadge(recording.status, mm:ss) ; Spacer ; pause/resume button ; LanguageChip ]
  transcript (ScrollView, fills)
  footer  (height 104, full width, top hairline 1pt border)
     HStack(spacing 24)[ Equalizer ; StopButton ; timecode ]
bg EmberColor.bg
```
- **RecordingBadge** (`DesignSystem/Components/EmberStatusBadge.swift`): HStack(spacing 9)[ circle 9 `rec` + recPulse ; label medium 13 ; timecode mono 13 ], fg `rec`, padding h14, height 34, bg `rec` 12%, Capsule.
- **recPulse**: opacity 1↔0.35, easeInOut 0.7 s repeatForever autoreverse.
- **Pause/resume**: icon `.pause` (recording) / `.play` (paused) 15 lw1.8 `text2`, 34×34, stroke `border` 1 r9, EmberPressStyle, pointing hand. Toggles `engine.pause()/resume()`. Timer freezes while paused (`elapsed = pausedAccumulated + now−start`).
- Timecode `Format.timecode`: `round(sec)` → `%02d:%02d` of minutes (unbounded, e.g. "75:03") and seconds.

### 6.1 Transcript
ScrollViewReader > ScrollView(no indicators) > LazyVStack(alignment leading, spacing 0), padding h40 v28:
1. Header `transcript.live` ("Transcript · live") mono 10.5 tracking 1.26 UPPERCASE `text3`, padding bottom 22.
2. If no segments: caret = Rectangle 2×16 `accent` + caretBlink (opacity 0↔1, easeInOut 0.5 s, repeat autoreverse).
3. Every segment except last → `SegmentRow`; last → `LiveTypewriterRow`.
4. Invisible 1pt anchor `transcript-bottom`.
Auto-scroll to bottom (easeOut 0.25) whenever `segments.count` or last text changes. User scroll is not locked (always yanked to bottom on update).

Row prefix (`RowPrefix` :124-145), in an HStack(alignment top, spacing 6): timecode text (`seg.timecode`, mono 12 `text3`, top pad 2); speaker tag column fixed 27 wide leading, top 2: `[Me]`/`[S]` (ru `[Я]`/`[С]`, zh `[我]`/`[对]`) mono 11 `accentText` fixedSize for source mic/system; empty for unknown.
- `SegmentRow`: prefix + Text regular 15 lineSpacing 9 `text` + Spacer; padding bottom 18.
- `LiveTypewriterRow`: prefix + HStack(alignment firstTextBaseline, spacing 3)[ revealed text regular 15 lineSpacing 9 **`text2`** ; caret 2×16 accent blinking ] + Spacer; bottom 18.
  Typewriter algorithm (:174-197): state `shownChars=0`; a 30 ms (33 Hz) timer: `target = text.count` (grapheme clusters); if shown<target: `shown = min(target, shown + max(1, (target−shown)/8))` (integer division). When `segmentCount` changes → `shown=0`. When text changes and shown>new.count → clamp. State persists across hypothesis updates of the same last row.
Live segments themselves come from `AppModel.liveSegments` (growing-window ASR, ~1.8 s ticks — SpecTranscription/SpecAppFlows).

### 6.2 Footer
- **Equalizer** (`DesignSystem/Components/Equalizer.swift`): HStack(alignment center, spacing 3) of 15 Capsules, frame height 40 (total width 15·3 + 14·3 = 87). Bar i height = paused ? 4 : `6 + clamp(levels[i],0,1)·34`; width 3; fill paused ? `warn` (opacity 0.6) : `accent`. Bars vertically centered. Height changes animate linear 0.12 s.
  Level source (`Audio/Sources/RecordingEngine.swift:113-118,236-241`; `Core/Audio/AudioLevel.swift`): per mic tap buffer, `rms = sqrt(Σx²/n)` of channel 0; `meter = min(1, sqrt(rms)·3)`; pushed value = `max(micMeter, lastSystemLevel)`; `levels` is a 15-slot FIFO (removeFirst, append) → bars scroll right-to-left with newest at the right. Reset to zeros on start/stop.
- **Stop button**: ZStack[ Circle 64 `rec`, shadow `#EF4444` 40% r24 y10 ; RoundedRect r6 22×22 white ], EmberPressStyle, pointing hand. Action: `engine.stop()` then `onStop()` = `model.stopRecording(language: locale.language)` (engine.stop is idempotent; stopRecording stops again).
- Timecode: mono 15 `rec`, frame width 54 leading.

### 6.3 Recording states visible in shell
| Engine status | Home | Sidebar | Menu bar icon | Menu |
|---|---|---|---|---|
| idle/completed | HomeIdle | no badge | `waveform` | Start |
| starting | RecordingView (timer 00:00, empty caret) | badge if not on home | `waveform.circle.fill` | Pause / Stop |
| recording | RecordingView | badge if route≠home | filled | Pause / Stop |
| paused | RecordingView, `.play` icon, equalizer flat amber 4pt bars, timer frozen | badge (still pulsing) | filled | Resume / Stop |

Start flow (`AppModel.swift:196-233`): guard not already starting/active → `route=.home` → mic permission (`AVCaptureDevice.authorizationStatus(for:.audio)`; `.notDetermined` → `AVCaptureDevice.requestAccess(for:.audio)`; denied/restricted → toast `toast.micDenied`, abort) → `engine.start` (throws → toast `toast.recFailed`) → (deferred mode: abort background processing) → calendar title lookup → live loop → `syncLiveOverlay()` → system notification "Recording started" (if notifications on) → toast. System-audio TCC prompt appears at the first engine start via the process tap (SpecAudio).
Stop flow (`AppModel.swift:480-545`): overlay end, live stop, engine stop; phantom auto-session (<25 s, auto-started, detector-ended) → discard + toast `toast.autoDiscarded`; else upsert Meeting, `route = .home` (→ HomeIdle), processing begins (deferred: toast recQueued; else toast recStopped + notification). Processing-stage progress UI lives in meeting detail (SpecMeetingsSettings); not shown on Home.

---

## 7. LIVE overlay (`App/Sources/LiveOverlay.swift`)

### 7.1 Show/hide rules (`AppModel.swift:397-478`)
`syncLiveOverlay()` runs at recording start and on every live transcript update:
- Only while recording active.
- If `ember.liveOverlay` (Bool, default **false**) && `liveContext.canServe` (DeepSeek key exists OR local 1.7B MLX model downloaded with config.json + *.safetensors): if panel not visible and not dismissed-for-session → `show()`, and if engine idle start it.
- Else if visible → `hide()` + `liveContext.stop()`.
- Stop recording / quit → `end()` = hide + reset `dismissedForSession=false`.
- ✕ in the card → `dismissedForSession = true`, hide, `engine.stop()` (frees model). Won't reappear until next recording.

### 7.2 NSPanel (`OverlayPanel`, :12-67)
- `NSPanel(contentRect: 0,0,120,40, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)`.
- `isFloatingPanel = true`, `becomesKeyOnlyIfNeeded = true`, `hidesOnDeactivate = false`, `isMovableByWindowBackground = true`, `level = .statusBar` (NSStatusWindowLevel = 25), `collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]`, `isOpaque = false`, `backgroundColor = .clear`, `hasShadow = true`, `sharingType = .none` (excluded from screen capture; best effort on macOS ≥15.4), `animationBehavior = .utilityWindow`.
- Overrides: `canBecomeKey = false`, `canBecomeMain = false`.
- Content: `NSHostingView` with `sizingOptions = [.preferredContentSize]` → window auto-resizes to SwiftUI content size. Rust equivalent: after every layout, compute content size and call setFrame via the pin logic below.
- Appearance follows app theme: `ember.theme` "dark" → `NSAppearance(named: .darkAqua)`, "light" → `.aqua`, "auto"/missing → nil (system). Applied on each show.

### 7.3 Pinning / position (logic `:43-66, 116-195`)
- Anchor = panel's **top-right** corner in screen coords. On every `show()`: `collapsed = true`; anchor = `(visibleFrame.maxX − 16, visibleFrame.maxY − 16)` of `NSScreen.main ?? screens.first`. Position is **not persisted** across sessions (every session starts top-right).
- `setFrame` override: if `pin` set and size changed by >0.5 in either dimension → `origin = (pin.x − w, pin.y − h)` then `clamped`. Pure moves pass through.
- `clamped(rect, pin)`: screen = first screen whose frame contains pin, else main, else first; vis = visibleFrame; `x = min(max(x, vis.minX+8), max(vis.minX+8, vis.maxX − w − 8))`; same for y. (8pt inset from visible frame edges.)
- `repin()`: pin = anchor; update bloom anchor; origin = clamped(anchor − size).
- User drag (window background drag): `NSWindow.didMoveNotification` → anchor = pin = (frame.maxX, frame.maxY); update bloom anchor.
- Bloom anchor: screen containing corner; horizontal = corner.x < vis.midX ? leading : trailing; vertical = corner.y < vis.midY ? bottom : top → UnitPoint used as scale anchor of collapse/expand transitions. **Note**: the window itself always stays pinned by its top-right corner (growth leftward/downward), clamping keeps it on screen.
- Show animation: if already visible → `orderFrontRegardless()`. Else `alphaValue = 0`, `orderFrontRegardless()`, async repin after first layout, `animator().alphaValue = 1` (default NSAnimationContext duration, 0.25 s `[INFERENCE]`).
- Hide: if visible: `NSAnimationContext` duration 0.18 → alpha 0, completion → `orderOut`, alpha = 1.

### 7.4 Collapsed pill (:255-275)
HStack(spacing 7)[ circle 7×7 `rec` + recPulse ; "LIVE" (literal, not localized) mono 10 weight medium, tracking 1.2, `text3` ], padding h13 v9, bg `surface2` opacity 0.94 (1.0 hovered), Capsule strokeBorder 1 `border` (`borderStrong` hovered), clipped Capsule, scale 1.07 on hover (spring response 0.28, damping 0.7), then outer transparent padding 6 (so window = pill + 6 each side). Click → expand with spring(response 0.34, damping 0.82). Drag anywhere moves panel.
Transitions: pill insertion = opacity; pill removal = scale 0.6 @ bloomAnchor + opacity. Card insertion/removal = scale 0.55 @ bloomAnchor + opacity.

### 7.5 Expanded card (:277-328)
VStack(alignment leading, spacing 8)[ header ; body by phase ; resizeGrip if phase == active ], padding h16 top 13 bottom 6, **width 340**, bg `surface2` @0.94, strokeBorder `border` 1 radius 14 (lg), clipped. Animates easeInOut 0.3 only when `entries.count` changes.
- Header HStack(spacing 8)[ rec dot 7 + recPulse ; "LIVE" mono 10 medium tracking 1.2 `text3` ; Spacer ; copy button (only if entries non-empty) ; collapse "−" ; close "✕" ]. Each button: icon 12 lw2 `text3`, frame 20×20. Copy: icon `.copy` → after click `.check` in `good` color for 1.2 s; tooltip `overlay.copyAll`. Collapse: `withAnimation(.easeIn(duration 0.16)) collapsed = true`. Close → session dismiss (7.1).
- Copy-all text (`Core/Summary/LiveContext.swift:286-300`): per entry `"[mm:ss] topic"`, then `"- point"` lines, then `"Q: …"` / `"Reply: …"` (ru "Вопрос"/"Ответ", zh "问题"/"回答") if present; entries joined with blank line. Written via `NSPasteboard.general.clearContents(); setString(_, forType: .string)`.
- Phases (`LiveContextEngine.swift:26-34`): `idle`/`waiting` → shimmer; `active` → feed; `degraded` → note `overlay.unavailable` regular 12 lineSpacing 2 `text3` wrapping.
- Shimmer (:487-502, `EmberAnimations.swift` ShimmerSweep): VStack(alignment leading, spacing 7) of bars RoundedRect r4 fill `text`·0.08: 180×11, 280×9, 230×9. Overlay masked to content: LinearGradient leading→trailing stops clear@0, text·0.05@0.4, text·0.09@0.5, text·0.05@0.6, clear@1; band width = 0.55·W; offset x = −0.55W + phase·1.55W, phase 0→1 linear 1.3 s repeatForever (no reverse).
- Feed (:348-384): ScrollView (no indicators) > VStack(spacing 0) of `EntryRow`s; height = `min(max(contentHeight, 30), liveMaxHeight)`. Auto-scroll to last entry (anchor bottom, easeOut 0.25) when last id or last context changes; on appear scroll to last without animation.
- EntryRow (:421-484): VStack(alignment leading, spacing 6), padding v8, divider 1pt `border` on top for idx>0.
  - HStack(firstTextBaseline, spacing 8)[ timecode `mm:ss(entry.at)` mono 10 `text3` ; topic inline-markdown semibold 13 `accentText` wrapping ].
  - For each point: bubble("→"), then if answer: bubble("?"). (`question` itself is not displayed.)
  - Bubble: HStack(alignment top, spacing 6)[ marker semibold 12 `accentText` ; text inline-markdown medium 12 lineSpacing 2 `text` wrapping ] padding h9 v6, full width, bg `accentWeak`, radius 8.
  - Inline markdown: `AttributedString(markdown:, .inlineOnlyPreservingWhitespace)` (bold/italic/code/links), fallback plain; cache ≤512 entries then cleared.
- Resize grip (:399-416, 507-550): height 14, centered capsule 36×4 `borderStrong` (non-hit). Native NSView: `mouseDownCanMoveWindow = false`, cursor rect `NSCursor.resizeUpDown`; `mouseDragged` → `liveMaxHeight = clamp(liveMaxHeight + event.deltaY, 120, 560)` without animation (deltaY positive = mouse moving down in AppKit event deltas → card grows); `mouseUp` → persist to `ember.overlay.maxHeight` (Double, default **260**). On appear load persisted value.
- Overlay data model: `LiveContextEntry { id: UUID, at: TimeInterval, context: LiveContext{topic, points[], question?, answer?} }`; engine semantics in SpecSummary/SpecAppFlows.

---

## 8. What's New modal (`App/Sources/WhatsNewView.swift`)
Trigger (`Updater/Sources/UpdaterService.swift:55-83`): at UpdaterService init; if not onboarded → mark `lastAnnounced = currentVersion`, never show. Else if `lastAnnounced != currentVersion` → fetch release notes for current version (GitHub); empty → mark announced; network error → retry next launch; else `whatsNew = (version, body)`. `dismissWhatsNew()` sets lastAnnounced (key name in SpecDataOTA).
Body = `ReleaseNotes.localizedSection(body, language)` (SpecDataOTA).
Layout: ZStack[ black 50% full-window scrim, tap → close ; card ].
Card: VStack(alignment leading, spacing 0), width 560, bg `surface2`, radius 14, shadow black 35% r70 y30:
1. HStack(spacing 14)[ icon `.sparkle` 19 lw1.8 `accentText` in 40×40 `accentWeak` r11 ; title `whatsnew.title` with {v} ("What's new in {v}") semibold 17 tracking −0.2 `text` ; Spacer ] padding 24.
2. Notes: `ViewThatFits(in: .vertical)` → plain if fits within max 380 height else ScrollView (no indicators); notes padding h24 bottom 20, full width.
3. 1pt `border` rule.
4. HStack[ Spacer ; `EmberButton(whatsnew.ok "Got it", .primary, height 38)` ] padding h24 v14.
Notes renderer (:66-96), per `\n` line, trimmed: empty → 3pt spacer; `### ` → semibold 13.5 `text` top 5; `## ` → semibold 14.5 `text` top 7; `- `/`* ` → HStack(top, spacing 10)[ "—" regular 13.5 `accentText` ; text regular 13.5 lineSpacing 3 `text2` ]; else paragraph regular 13.5 lineSpacing 3 `text2`. VStack spacing 7. Inline markdown as above. `#` (h1) lines render as paragraphs with literal "#".
Transition opacity + scale 0.97 (driven by implicit animation only `[INFERENCE]`). No Esc handling.

---

## 9. Onboarding (`Modules/Features/Onboarding/Sources/OnboardingView.swift`)

Completion flag: UserDefaults `ember.onboarded` (Bool, default false) set true by `onComplete` (`EmberApp.swift:69`). No permission step exists in 1.7.1 — `onb.perm.*` strings are dead (only in tables). Permissions are requested elsewhere: notifications at launch (AppModel.init), mic at first recording, system audio at first engine start, calendar when the setting is enabled. Shortcuts ⌘R etc. are NOT active during onboarding; menu bar shows only Quit.

Steps: `language → welcome → summary → whisper`, state not persisted (relaunch restarts at language; the language choice persists).
Root: ZStack(alignment bottom)[ `bg` full ; current step `.id(step)` with transition ; dots ], animation easeInOut 0.32 on step.
- Step transition: asymmetric; forward: insert opacity+offset x +30, remove opacity+offset −30; back: mirrored (insert −30, remove +30).
- Dots (`OnboardingDots`, DesignSystem/Components/OnboardingIndicators.swift:4-31) shown when step ≠ language, bottom padding 36, non-interactive, transition opacity: HStack(spacing 8) of 3 capsules height 6, active width 18 fill `accent`, others width 6 `borderStrong`; spring(0.4, 0.85). Active index: welcome 0, summary 1, whisper 2. (Shown also on model steps above the footer area — they're bottom-aligned in the ZStack, i.e. overlaying the footer's center; footer itself has `showDots:false`.)

### 9.1 Language step
`centered(maxWidth 440)`: VStack content max width 440, centered in full area, padding h60. VStack(spacing 14):
- iconBox `.globe`: icon 26 lw1.7 `accentText` in 54×54 `surface` r16, bottom pad 6.
- `onb.lang.title` semibold 30 tracking −0.75 `text`.
- `onb.lang.subtitle` regular 15 lineSpacing 3 `text2` centered, bottom 2.
- VStack(spacing 10) of cards in order ru, en, zh; bottom 8.
- `OnboardingCTA(common.continue)` → `locale.setLanguage(current)` (persists) → welcome.
Language card: Button → `withAnimation(easeInOut 0.25) setLanguage(lang)` (applies instantly to whole UI). HStack(spacing 14)[ flag emoji (🇷🇺 🇬🇧 🇨🇳) system 22 in width 30 ; VStack(leading, spacing 1)[ title native name semibold 15 `text` ; subtitle regular 12.5 `text2` ] ; Spacer ; selected: circle 24 `accent` with `.check` 13 lw2.6 white ; else circle 24 strokeBorder `borderStrong` 1.5 ], padding h18 v15, bg `accentWeak` (sel) / `surface2`, stroke 1 `accent` (sel) / `border`, radius 14, emberHover(14), animation easeInOut 0.2 on sel.
Titles: "Русский", "English", "中文". Subtitles by UI language (`Core/Models/OnboardingLogic.swift:21-43`): ui ru → ru "Russian", en "Английский", zh "Китайский · упрощённый"; ui en → "Russian", "English", "Chinese · Simplified"; ui zh → "俄语", "英语", "简体中文".
Initial language = LocaleManager default (system-derived; SpecDesignSystem/SpecDataOTA).

### 9.2 Welcome step
`centered(440)`, VStack(spacing 16), bottom padding 24:
- 60×60 RoundedRect r18 RadialGradient [#FDBA74, #F97316, #EA580C] center (0.36, 0.30), startRadius 1, endRadius 64; shadow accent 40% r18 y12; overlay `.mic` 30 lw2 white. (Fixed orange — does not follow accent color, except the shadow.)
- `onb.welcome.title` semibold 32 tracking −0.8; `onb.welcome.subtitle` regular 15 lineSpacing 3 `text2` centered.
- VStack(spacing 14) padding v8 of feature rows: (`.lock`, f1/f1sub), (`.bolt`, f2/f2sub), (`.file`, f3/f3sub). Row: HStack(spacing 13)[ icon 17 lw1.8 `accentText` in 38×38 `surface` r11 ; VStack(leading, spacing 1)[ title medium 14 `text` ; sub regular 12.5 `text3` ] ; Spacer ].
- `OnboardingCTA(onb.welcome.cta)` → summary.
No Back on welcome (language step unreachable again except relaunch).
OnboardingCTA: full width, height 46, HStack(spacing 9)[ title medium 15 ; `.arrowRight` 16 lw2 ] white on `accent`, radius 11, `emberAccentGlow(0.3, radius 24, y 8)`, EmberPressStyle, pointing hand.

### 9.3 Model steps (summary = step 2, whisper = step 3)
Layout `modelStep` (:189-224): VStack(spacing 0)[ content ; footer ].
Content: VStack(alignment leading, spacing 0), maxWidth 660, then full-width top-aligned, padding top 54, h80:
- badge `onb.step` {n}{t=3} ("step 2 of 3"/"шаг 2 из 3") mono 11 tracking 1.1 UPPERCASE `accentText`.
- title semibold 28 tracking −0.56 `text`, top 12.
- subtitle regular 14.5 lineSpacing 3 `text2`, top 8, bottom 28.
- ScrollView(no indicators) VStack(alignment leading, spacing 12): per group: title mono 10.5 tracking 1.2 UPPERCASE `text3` top 4; then `EmberModelCard(name, desc, meta, badge, state, totalMB, errorText, onAction)` per model.
Footer `OnboardingFooter` (OnboardingIndicators.swift:62-130): HStack[ Back button (medium 14 `text2`, padding h18, height 42, stroke `border` r11) ; Spacer ; Spacer ; Next (HStack spacing 8 [title medium 14 ; icon `.arrowRight` or `.check` when finish, 15 lw2] white, padding h22 height 42 bg `accent` r11, opacity 0.45 when disabled, disabled) ], padding h80 v18, top 1pt `border` rule.
- Summary step: groups = SummaryCatalog.groups (`models.group.light/standard/max` → qwen3:1.7b/4b/8b). Card desc = `(noteKey ? t(noteKey)+" · " : "") + t("model.ramHint",{g})`; meta = `"\(sizeMB) \(МБ|MB) · \(contextTokens) \(t(model.tokens))"`; badge recommended/balanced. Next enabled iff `summary.states[settings.summaryModelId] == .ready`. Back → cancel all summary downloads → welcome (back transition). Next → whisper.
- Whisper step: groups = TranscriptionCatalog.groups (`models.group.compact` tinyASR, `models.group.russian` GigaAM, `models.group.multilingual` WhisperKit). desc = `transcriptionModelDescription` (tinyASR → `model.tinyasr.desc`; gigaAM → `model.gigaam.desc · ramHint`; whisper → ramHint); meta = size only. Title `common.done`, finish icon ✓. Enabled iff `transcription.states[settings.whisperModelId] == .ready`. Back → cancel all transcription downloads → summary.
- Size unit "МБ" only when UI language ru; "MB" otherwise (also zh).
- Card state = `ModelCardState.from(state, selected: id == selectedId)`: downloading(p)→downloading(p); ready→selected/ready; failed→failed; absent→download. errorText = failure message if non-empty.
- Card action: ready → select; absent/failed → select + start download (summary: `startDownload(id, repoId)`); downloading → cancel download. Multiple downloads can run concurrently; selecting another card does not cancel others.
- Finish (`finishOnboarding` :272-278): if selected summary model not ready → start its download in background; then `onComplete()` → `ember.onboarded = true` → AppShell appears (no What's New; update check runs on `.task` only when the view first appears — `[INFERENCE]` since `.task` was attached to the Group at launch with onboarded=false, the immediate check doesn't happen until next launch/didBecomeActive/30-min timer).
Defaults: `ember.summaryModel` ← `SummaryCatalog.defaultId`, `ember.whisperModel` ← `TranscriptionCatalog.defaultId` (`Core/Settings/SettingsStore.swift:119-120`).

---

## 10. Localization keys used in this area
menubar.{start,pause,resume,stop,settings,show,quit}; nav.{home,settings}; sidebar.{search,today,yesterday,meetings,empty1,empty2,noResults}; ctx.{rename,delete}; dialog.{rename.title,delete.title,delete.msg}; common.{save,cancel,delete,back,continue,next,done}; home.{empty.title,empty.subtitle,ready.title,ready.subtitle,shortcut}; recording.status; transcript.live; speaker.{me,them}.short; update.{available,downloading,readyToInstall}; whatsnew.{title,ok}; overlay.{copyAll,unavailable}; onb.{step,lang.title,lang.subtitle,welcome.title,welcome.subtitle,welcome.f1..f3,f1sub..f3sub,welcome.cta,summary.title,summary.subtitle,whisper.title,whisper.subtitle}; model.{ramHint,tokens,badge.recommended,badge.balanced,tinyasr.desc,gigaam.desc}; models.group.*; toast.*. Table: `Modules/Core/Core/Sources/Localization/LocalizedStrings.swift` (en/ru/zh; lookup falls back to en then key; `{name}` placeholders). Literal non-localized: "ember" logo, "LIVE", "DeepSeek: " prefix.

## 11. UserDefaults keys touched here
| Key | Type | Default | Use |
|---|---|---|---|
| `ember.onboarded` | Bool | false | onboarding done |
| `ember.sidebarWidth` | Double | 266 | clamp 220–460 |
| `ember.overlay.maxHeight` | Double | 260 | feed cap 120–560 |
| `ember.liveOverlay` | Bool | false | overlay enabled |
| `ember.theme` | String | "auto" | dark/light/auto |
| `ember.purgedDemo`, `ember.launchAtLoginDefaulted` | Bool | false | one-shot flags |
| `NSWindow Frame main` | String | — | main window frame autosave |
| `ember.summaryModel`, `ember.whisperModel` | String | catalog defaults | onboarding selection |

---

## 12. Port risks / hard parts
1. **Overlay panel**: non-activating, never-key panel with background-drag, synchronous pin-on-resize (`setFrame:display:` override), auto-sizing to content, `sharingType = NSWindowSharingNone`. Needs an NSPanel subclass via objc2 `define_class!` overriding `canBecomeKey`, `canBecomeMain`, `setFrame:display:`; the resize grip needs an NSView subclass with `mouseDownCanMoveWindow`=NO. If the UI framework can't host in a custom NSPanel, this is the riskiest piece.
2. Expand/collapse morph: scale transitions from a quadrant-dependent anchor while the window resizes to the union then snaps — must reproduce fast fold (0.16 s easeIn) vs. spring bloom.
3. SwiftUI springs (response/damping) → need a spring solver matching SwiftUI's (`response`, `dampingFraction`) parameterization.
4. Typewriter counts grapheme clusters (Swift `String.count`) — use unicode-segmentation.
5. Inline Markdown rendering (bold/italic/code/links) in overlay and What's New.
6. Hidden titlebar + full-size content + standard traffic lights; window recreate semantics vs. menubar; `NSWindow Frame main` autosave key compatibility.
7. Local keyDown monitor semantics (skip when NSText first responder; ⌘⌫ delete; ↑/↓ also jumps from Home to Meetings).
8. `.id(theme.accentId)` full-tree rebuild on accent change resets transient state (search query) — replicate or knowingly deviate.
9. Language switch cross-fades all text (easeInOut 0.3, contentTransition opacity).
10. ViewThatFits in What's New (hug content up to 380 then scroll).
11. Quit drain with `terminateLater`.

## 13. Open questions
- Exact default size/position of main window on a fresh install (no autosave) — verify by launching a fresh build under a different bundle id.
- Whether SwiftUI Window scene reopens on Dock click when closed (expected yes) — verify in installed app without disturbing it (do not quit it).
- `animator().alphaValue = 1` fade-in duration (default context 0.25 s?).
- Transition animations on the update pill and What's New: whether they actually animate (no explicit animation driver for `updater.phase`/`whatsNew`).
- Main menu content exactly as SwiftUI generates for this app (e.g., presence of "Settings…" item without a Settings scene) — inspect the running app's menu visually.

## 14. Behavioral test checklist
- [ ] Fresh launch (no `ember.onboarded`): notification permission prompt appears; onboarding language step, no dots; menu bar shows waveform icon with only "Quit Ember".
- [ ] Language cards: order ru/en/zh, selecting re-localizes instantly, subtitles per table; Continue → Welcome (slide from right 30 pt + fade, 0.32 s); dots appear, index 0.
- [ ] Welcome: gradient mic tile, 3 feature rows, CTA → Summary step (dots index 1).
- [ ] Summary step: "STEP 2 OF 3", groups/cards, download/cancel/select/failed+error text, Next disabled (45% opacity) until selected model ready; Back cancels downloads and slides back.
- [ ] Whisper step: "STEP 3 OF 3", Done with ✓; enabled only when selected ASR model ready; Done starts summary download if needed and shows shell.
- [ ] Main window: min 920×600, transparent titlebar, traffic lights over sidebar, frame persists via `NSWindow Frame main`.
- [ ] Sidebar: logo halo pulse; search filters by title and by time ("14:", "14"); ✕ clears; Esc clears+unfocuses; ⌘F focuses; empty states (no meetings dashed box two lines; no results single line); groups Today/Yesterday/date with counts; row selection styling; hover highlight; context menu Rename/Delete → dialogs.
- [ ] Divider drag resizes 220–460 with ↔ cursor; persisted.
- [ ] Nav Home/Settings active styling; ⌘, opens Settings.
- [ ] ↑/↓ select meetings (and switch to Meetings route), not while typing; ⌘⌫ opens delete dialog only on Meetings with selection; keys ignored while dialogs open.
- [ ] Home idle: empty vs ready title/subtitle; record button halo/hover; "⌘R   to start"; LanguageChip menu.
- [ ] Update pill: available (tap updates), downloading N%, installing 100%, ready (tap restarts), hidden otherwise; hidden during recording.
- [ ] Start via button/⌘R/menu: mic prompt first time; denied → error toast; toast "Recording started" or reminder (warn); menu bar icon filled; menu shows Pause/Stop.
- [ ] Recording screen: badge timer, transcript header, blinking caret when empty, rows with timecode + [Me]/[S] tags, typewriter on last row, auto-scroll; equalizer 15 bars responding to voice; pause → flat amber bars, play icon, timer frozen, menu shows Resume.
- [ ] Navigating away while recording shows sidebar badge; tap returns Home.
- [ ] Stop via button/⌘R/menu: toast recStopped (or recQueued), Home idle, meeting appears at top of Today.
- [ ] Auto-started phantom (<25 s) discarded with toast.
- [ ] Overlay (setting on + key/model): pill at top-right 16 pt inset, fades in; hover scale; click blooms card 340 wide; shimmer while waiting; degraded note; feed entries with timecode/topic/bubbles/"?" reply; auto-scroll; copy-all → check icon 1.2 s and clipboard text format; grip resizes 120–560 and persists; "−" folds; drag pill to any corner → card blooms inward and stays on screen; ✕ hides for session; stop hides (0.18 s fade); never steals focus; visible over fullscreen apps and all Spaces; absent from screenshots/screen share (legacy paths); follows app theme.
- [ ] Toggling overlay setting during recording shows/hides it.
- [ ] What's New: appears once after an update (not on fresh install); scrim click / "Got it" dismisses forever; long notes scroll at 380 pt; headings/bullets/bold rendering.
- [ ] Toast stack position bottom 28, auto-hide 2.6 s, spring slide.
- [ ] Close window → app keeps running; menubar Show/Settings/Start reopen window and activate.
- [ ] Quit while processing/recording: waits (≤8 s), saves live transcript of an active recording, no crash.
- [ ] Theme dark/light/auto and accent change re-render everything; language switch cross-fades.

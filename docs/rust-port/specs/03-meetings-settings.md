# 03 — Meetings (detail + live summary editor) and Settings

Source of truth: `native/` @ release/1.7.1. Paths below are relative to `native/`.
Abbreviations: `MDV` = `Modules/Features/Meetings/Sources/MeetingDetailsView.swift`, `SEM` = `.../Meetings/Sources/SummaryEditorModel.swift`, `SWE` = `.../Meetings/Sources/SummaryWebEditor.swift`, `SKL` = `.../Meetings/Sources/SummarySkeleton.swift`, `HTML` = `.../Meetings/Resources/Editor/index.html`, `JS` = `.../Resources/Editor/editor.js` (527 605-byte minified single line bundle, CodeMirror 6 + Sage live-preview), `SV` = `Modules/Features/Settings/Sources/SettingsView.swift`.
Design tokens (`EmberColor.*`, `EmberType.*`, `EmberButton`, `EmberToggle`, `EmberDialog`, `EmberIcon`, `EmberPressStyle`, `.hoverCursor()`, `.emberHover`) are specified in the design-system spec (SpecDesignSystem); this doc names them only.

Scope note: the **meeting list** itself is the sidebar (grouped Today/Yesterday/date, rename/delete context menu, arrow-key navigation `AppModel.selectAdjacentMeeting`) and is owned by the shell spec. Here: what happens once a meeting is selected (`route == .meetings`, `App/Sources/AppShell.swift:161-167`). No selection → empty pane = `EmberColor.bg` filled blank view (`AppShell.swift:174-178`). There is **no audio playback** anywhere in the meeting UI (audio is not kept — Settings explicitly says the data folder holds `ember.sqlite`, "NOT audio", `SV:693`). There is **no export dialog / delete button** inside the detail view: delete is a sidebar action (`AppModel.confirmDelete`, `AppModel.swift:1030`), export is automatic (see §1.9).

---

## 1. Meeting detail

### 1.1 Container & data loading (`AppShell.swift:183-211`)
- `MeetingDetailContainer` is re-created per meeting (`.id(meetingId)`).
- Loads `segments = store.transcript(meetingId)` and `summary = store.summary(meetingId)` in `.task(id: "\(meeting.id)#\(model.revision)")` — i.e. only on selection change or `AppModel.revision` bump, never on every publish.
- After load, if `summary.markdown` non-empty: `model.summaryEditor.open(meetingId:, markdown:, fileURL: model.exportedSummaryURL(for: meeting))`.
- Inputs to view: `isProcessing = model.isProcessing(id)`, `progress = model.processingStages[id]` (`ProcessingProgress{stage: queued|transcribe|summarize, step, total}`, `Modules/Core/Core/Sources/Models/ProcessingStage.swift`).
- Callbacks: `onRegenerate → model.regenerate(meetingId:)`, `onRename → model.rename(id,to:)`, `onTemplateChange → model.setMeetingTemplate(id, templateId:)` (persists + `revision += 1`, `AppModel.swift:1025`).
- `exportedSummaryURL` = `<SettingsStore.exportFolder()>/<dd.MM.yyyy>/<fileName(title)>` (`AppModel.swift:878`).

### 1.2 Layout (`MDV:123-152`)
ZStack, full size, background `EmberColor.bg`:
1. VStack(spacing 0): **header** + GeometryReader split view.
2. Overlay `EmberDialog(tone: .info)` when `confirmRegenerate` (transition opacity + scale 0.97).

Split view (`MDV:127-139`): `w` = width; `leftW = clamp(w*splitFraction, minPane, max(minPane, w-minPane))`, `minPane = 320`, initial `splitFraction = 1.15/2.15` (≈0.5349) — state is per-view, NOT persisted (resets on each meeting open since container is `.id`'d).
HStack(spacing 0): transcriptPane (width leftW) · divider · summaryPane (fills).

**Divider** (`MDV:229-247`): 1-pt `EmberColor.border` rectangle; transparent 11-pt-wide hit area overlay; hover pushes `NSCursor.resizeLeftRight` / pops on exit; drag (coordinate space = split HStack): ignored if `w <= 2*minPane`; `splitFraction = clamp(x/w, minPane/w, 1 - minPane/w)`. No animation.

### 1.3 Header (`MDV:172-227`)
HStack(alignment top, spacing 20), padding h30 / top16 / bottom18, bottom 1-pt `EmberColor.border` line.
- Left VStack(spacing 6):
  - Title: `EmberType.semibold(23)`, tracking −0.46, `EmberColor.text`. Tooltip (`.help`) `meeting.renameHint`. **Double-click** → edit mode: plain `TextField` same font, focused; commit on Return (`onSubmit`) or focus loss. Commit: trim whitespace/newlines; if non-empty and ≠ current title → `onRename(trimmed)`; else silently revert. (No Esc-cancel handling — Esc does nothing special beyond default field behavior.)
  - Meta line: `EmberType.mono(12)`, `text3`, parts joined by `" · "`: `Format.date(createdAt,"d MMMM yyyy", locale bcp47)`; `Format.duration(d)` if `durationSeconds > 0`; `"\(participantCount) \(t("meeting.participants"))"` if set (`MDV:221-227`). `Format.duration`: `<60s & >0` → `"N sec|сек|秒"`; h=0 → `"M min|мин|分钟"`; else `"H h|ч|小时 MM min"` (`Core/Utilities/Format.swift:36-54`).
- Right HStack(spacing 8): `EmberButton(meeting.copy, .secondary, h34)` → copy; `EmberButton(meeting.regenerate, .primary, h34)` → regenerateTapped.

**Copy** (`MDV:414-418`): pasteboard string = segments mapped `"[mm:ss] text"` joined by `\n` (no speaker tags). `NSPasteboard.generalPasteboard clearContents; setString:forType:NSPasteboardTypeString`. No toast.

**Regenerate gate** (`MDV:163-170`): `edited = summary.editedAt != nil || (editor.everEdited && editor.meetingId == meeting.id)`; if edited and markdown non-empty → show dialog (`dialog.regenEdited.title` / `.msg`, confirm `meeting.regenerate`, cancel `common.cancel`); else `onRegenerate()` immediately.
`AppModel.regenerate` (`AppModel.swift:970-984`): no-op if already processing or transcript empty; sets progress `(summarize,1,1)`; on success toast `toast.summaryReady` (good); then `revision += 1`.

### 1.4 Transcript pane (`MDV:249-286`)
- Pane label (`MDV:393-398`): text `meeting.transcript`, `EmberType.mono(10.5)`, tracking 1.26, UPPERCASE, `text3`, bottom pad 18; container padding h30, top24.
- ScrollView (indicators hidden) → LazyVStack(leading, spacing 0), padding h30, bottom24.
- Empty segments → `meeting.processing`, `regular(13.5)`, `text3`.
- Row: HStack(top, spacing 6), bottom pad 18:
  1. Timecode `mm:ss` (`Format.timecode`: round seconds, `%02d:%02d` of total minutes — minutes can exceed 99), `mono(12)`, `text3`, top pad 2.
  2. Speaker tag column fixed width 27 (leading), top pad 2: `SpeakerLabel.tag` (`Core/Logic/Diarization.swift`): source `.mic` → `"[\(speaker.me.short)]"`, `.system` → `"[\(speaker.them.short)]"`, `.unknown` → empty. `mono(11)`, `EmberColor.accentText`, fixedSize (may overflow 27pt). Short tokens: ru Я/С, en Me/S, zh 我/对.
  3. Text `regular(14.5)`, lineSpacing 8, `text`. Not selectable (no textSelection modifier).
  4. Spacer.

### 1.5 Summary pane states (`MDV:321-391`)
Priority: (a) `isProcessing` → processing state; (b) summary with non-empty markdown → editor; (c) else empty state.

**(a) Processing** (`MDV:291-319`), centered, VStack(spacing 18):
- `Spinner` (`MDV:542-553`): circle trimmed 0→0.75, stroke accent 2.5 round cap, 22×22, rotation linear 0.8 s forever.
- If progress: VStack(spacing 9) keyed by `progress.step` with transition insert = move-from-bottom+opacity, remove = move-to-top+opacity:
  - if total>1: `processing.queuePosition` (stage queued) or `processing.step` with args `{n: step, t: total}`, `mono(10.5)`, tracking 1.2, uppercase, `text3`.
  - `t("processing.stage.<queued|transcribe|summarize>")`, `medium(13.5)`, `text2`.
  - if total>1: `OnboardingDots(active: step-1, total)` (design-system component).
- Else `meeting.generating`, `regular(13.5)`, `text2`.
- Animation spring(response 0.45, damping 0.85) on step.

**(c) Empty** (`MDV:372-390`), padding 40, centered VStack(spacing 14):
sparkle icon 26 (lw 1.7, accentText) in 54×54 `surface` rounded 16 → `meeting.noSummary` semibold 17 `text` → `meeting.noSummaryDesc` regular 13.5 lineSpacing 3 `text2` centered max width 300 → `EmberButton(meeting.generate, .primary, h46)` maxWidth 320, top pad 2 → template chip, top pad 2.

**(b) Ready** (`MDV:325-371`): VStack(spacing 0):
1. Summary label row (`MDV:402-412`), padding h30 top24 bottom18: sparkle 13 (accentText) with `softPulse` (scale 0.94↔1.14, opacity 0.55↔1, easeInOut 1.5 s autoreverse forever) · `meeting.summary` (mono 10.5, tracking 1.26, uppercase, text3) · Spacer(min12) · template chip.
2. ZStack, padding h14: web editor (opacity 1 when `editorVisible` else 0) + `SummarySkeleton` (padding h16) while not visible.
   - `editorVisible = editorReady && editor.settledId == meeting.id` (`MDV:157`).
   - `.task(id: meeting.id)`: `editorReady = controller.isReady`; if `settledId != meeting.id` → sleep **550 ms** → `settledId = meeting.id` (`MDV:345-353`). The shimmer therefore shows ≥550 ms on every first open of a meeting (also on warm webview).
3. 1-pt border line.
4. Footer HStack(spacing 14) padding h30 v16: `meeting.savedMd` regular 12 text3 lineLimit 1 · Spacer · if `SageIntegration.isInstalled` → `SageGlowButton(meeting.openSage)` (layoutPriority 1, design-system component) → openInSage; else text button `meeting.openObsidian` medium 12.5 accentText, `EmberPressStyle` → openInObsidian.

`currentMarkdown` = `editor.text` if `editor.meetingId == meeting.id && !editor.text.isEmpty`, else stored markdown (`MDV:422`).

**Open in Obsidian** (`MDV:445-456`): `editor.flushNow()`; `SummaryExport.write(md, title, createdAt, typeLabel: t("meeting.exportType"), folder: settings.exportFolderPath)`; nil → silently stop. Open `obsidian://open?path=<url.path>` (URLComponents query-encoded) via `NSWorkspace.openURL`; if that returns false → `NSWorkspace.openURL(fileURL)` (default app).
**Open in Sage** (`MDV:437-443`, `Core/Integrations/SageIntegration.swift`): same write; `SageIntegration.open(file:, root: exportFolderPath)`: app URL = `/Applications/Sage.app` if exists, else `NSWorkspace.URLForApplicationWithBundleIdentifier("com.sage.app")` rejecting paths containing `/.Trash/`, `/Build/Products/`, `/DerivedData/` or non-existent. Link `sage://open?path=<p>&root=<root>` (root omitted if empty); if `URLForApplicationToOpenURL(link) != nil` → open link, else `openApplicationAtURL:configuration:`.

**Link clicks in editor** (`MDV:427-431`): only schemes `http|https|mailto` (case-insensitive) → `NSWorkspace.openURL`; all else ignored.

### 1.6 Template chip & per-meeting template (`MDV:58-121`)
- `currentTemplateId`: `meeting.templateId` if non-empty; else if summary non-empty → `SummaryTemplates.standardId` ("standard"); else `settings.summaryTemplateId` (global default).
- Name: `templateStore.template(id)?.name ?? templates.first?.name ?? "Standard"`.
- Chip: HStack(spacing 5): file icon 12 (lw1.7, text3) · name medium 12 text2 lineLimit1 · chevronRight 11 (lw2, text3) rotated 90°; padding h10, height 26, 1-pt `border` stroke radius 8.
- Click toggles NSPopover (arrow bottom), ScrollView width 300, max height 340, inner padding 6; rows: name medium 13 text (1 line) + description regular 11.5 text3 (≤2 lines, only if non-empty); checkmark 13 (lw 2, accent, top pad 2) for current; row padding h10 v7, full width.
- Pick → `changeTemplate(id)` and close: same id → no-op; else `onTemplateChange(id)`; if no summary → done (empty state just updates chip); if summary edited (same edited rule) → regenerate confirm dialog (note: template is persisted even if user then cancels); else `onRegenerate()` silently.

### 1.7 SummarySkeleton (`SKL`)
Shapes filled `EmberColor.surface`, VStack(leading, spacing 13): bar(52% w, h19); rounded-rect radius 11 h86 top pad 6; bar(34%,14) top12; bars(100%,93%,97%,58% w, h10); bar(28%,14) top12; bars(88%,72%, h10); Spacer. Bars = capsules (radius h/2) with width fraction of container. Shimmer (`EmberAnimations.swift:66-92`): masked linear gradient stops clear@0, text·0.05@0.4, text·0.09@0.5, text·0.05@0.6, clear@1; band width 55% of view; x offset `-0.55w + phase*1.55w`, phase 0→1 linear 1.3 s repeat forever.

### 1.8 `SummaryMarkdownView` (`MDV:462-539`) — DEAD CODE
Native line-based markdown renderer + calloutMeta; not referenced anywhere (grep). Do not port. `Spinner` in the same file IS used.

### 1.9 Persistence side effects
- Editor save → `AppModel.saveEditedSummary` (`AppModel.swift:871`): `store.saveSummary(MeetingSummary(markdown, editedAt: now))` then `exportSummary` (rewrites `.md`). No `revision` bump.
- AI summary → `persistSummary` (`AppModel.swift:891`): save (editedAt nil), pin `templateId`, rename meeting from first `# ` heading (`SummaryMarkdown.title`) unless a calendar title exists for that meeting this session, export.
- `SummaryExport` (`Core/Export/SummaryExport.swift`): file = `<folder>/<dd.MM.yyyy>/<safeTitle≤100 chars>.md` (chars `/\:*?"<>|\n\r\t` → `-`, trimmed; empty → `HH-mm.md`); content:
  ```
  ---
  date: yyyy-MM-dd
  time: "HH:mm"
  device: "Mac"
  type: "<meeting.exportType>"
  tags: [meeting]
  ---
  <markdown>\n
  ```
  written atomically UTF-8; folder auto-created; returns nil on empty folder/markdown or failure. DateFormatters use the system locale (no explicit locale). `stripFrontMatter`: requires prefix `---\n`, finds next `\n---\n`, returns the rest trimmed of whitespace+newlines; otherwise returns input unchanged.

---

## 2. Live summary editor

### 2.1 Architecture
- `SummaryEditorModel` (one app-wide instance on `AppModel.summaryEditor`, `AppModel.swift:27`) — draft text, save debounce, file watcher.
- `SummaryEditorController` (owned by the model) — Swift→JS command bridge + epoch bookkeeping.
- `SummaryWebEditorView` (NSViewRepresentable → `WKWebView`) + `Coordinator` (`WKScriptMessageHandler`, `WKNavigationDelegate`) — JS→Swift.
- JS bundle = Sage editor verbatim (CodeMirror 6, Obsidian-style live preview, callouts, tables, frontmatter panel, checkboxes). Ember hides its selection toolbar and slash menu via CSS. Bundle has no media APIs.

### 2.2 WKWebView configuration (`SWE:139-151`)
```
config = WKWebViewConfiguration()                 // defaults: no user scripts, default data store
config.userContentController.add(coordinator, name: "sage")   // -addScriptMessageHandler:name:
webView = WKWebView(frame: .zero, configuration: config)
webView.navigationDelegate = coordinator
webView.setValue(false, forKey: "drawsBackground")   // KVC private key → transparent
webView.loadFileURL(index.html, allowingReadAccessTo: <Editor dir>)
```
- `index.html` is looked up in the module bundle at `Editor/index.html` (fallback: bundle root). Same dir holds `editor.js`, `Geist-{Regular,Medium,SemiBold,Bold}.ttf`, `GeistMono-Regular.ttf`, loaded via relative `@font-face` urls (`HTML:11-15`).
- No `WKUserScript`s; no custom URL scheme handlers; no `decidePolicyFor` override (link handling is JS-side via `openLink` message). The script message handler is a strong retain of the coordinator (no `removeScriptMessageHandler` on teardown — webview lives as long as the summary pane).
- Webview is re-created whenever SwiftUI recreates the pane (container is `.id(meetingId)` → new WKWebView per meeting open; controller.webView is weak and re-pointed). Controller `ready` flag, however, lives on the shared controller and is NOT reset on webview re-creation (see risks).

### 2.3 HTML/CSS shell (`HTML`)
- `:root` fallback vars (dark Ember): `--bg #0E0E10, --bg1 #161618, --bg2 #1C1C1F, --bg3 #1C1C1F, --bd rgba(255,255,255,.07), --bd2 rgba(255,255,255,.13), --tx #F5F5F4, --tx2 #A1A1A0, --tx3 #6B6B6A, --ac #F97316, --acs rgba(249,115,22,.13)` (`HTML:16-20`).
- `html,body` transparent, font Geist; scrollbars width 0; `#editor{height:100vh}`.
- `.cm-content`: Geist, full width, `padding: 0 16px 48px`, font-size 13.5px, line-height 1.65 (all `!important` to override the bundle's compiled theme of 15px/740px column/`46px 60px 200px`). `.cm-line` padding 2px 0; caret/cursor `--ac`; selection `--acs`; active line transparent; gutters hidden.
- Inline tokens: strong 700; em italic; strike `--tx2`; inline code Geist Mono .86em bg `--bg3` color `--ac` padding 2px 6px radius 5; link `--ac`, underline on hover offset 2; url `--tx3`; hidden marks; `.tok-mark` `--tx3`.
- Headings: h1 20px/700/−.02em/1.25/pt6; h2 16px/600/−.01em/1.3/pt12; h3 14.5px/600/pt8; h4 13.5px/600/pt5. Quote: 3px left border `--ac`, pl14, `--tx2`, italic.
- Code: lines Geist Mono 13px bg `--bg2`, first/last radius 10; code block widget bg `--bg2` border `--bd` radius 10; label 600 11px mono `--tx3` lowercase, padding 6px 13px, bg `--bg1`; content mono 13 lh 1.55 padding 11px 13px.
- Checkbox 16×16, border 1.5 `--bd2` radius 5, on = bg/border `--ac` with "✓" 700 10px `#0E0E10`; transition .12s. Bullet `--ac` bold, width 1em. HR 1px `--bd2`.
- Callouts: padding 12/15/13, radius 11, border `--bd`, left 3px `--cg-ac`, bg `--cg-bg`; head flex gap 9, 600 13.5; icon 15px; body mt7 13.5/1.62. Type colors: note `#5b9bd5`/.09; abstract `#43c2b8`/.09; tip = accent (`--ac`/`--acs`); success `#34D399`/.09; question `#FBBF24`/.09; warning `#e0922f`/.10; fail `#e25563`/.09; danger `#EF4444`/.10; example `#a472e0`/.10; quote `#A1A1A0`/.08.
- Tables: 13px, border `--bd2` radius 9, cells 7px 14px, header bg `--bg2` 600 nowrap, even rows `rgba(255,255,255,.018)`.
- Frontmatter panel: padding 12 15, border `--bd`, radius 11, bg `--bg1`; caption 600 11px uppercase .06em `--tx3`; rows key width 110 `--tx2`.
- `.sage-seltoolbar`, `.sage-slash` `display:none !important`.

### 2.4 Theme JSON (`SWE:165-189`)
Pushed via `window.sageSetTheme(jsonString)`; JS sets each key as a CSS custom property on `documentElement` then `requestMeasure` after 20 ms. Values formatted `rgba(r,g,b,%.3f)` from hex:
| var | dark | light |
|---|---|---|
| --bg | 0E0E10 | FAF9F7 |
| --bg1 | 161618 | F0EDE8 |
| --bg2 | 1C1C1F | FFFFFF |
| --bg3 | 232326 | F0EDE8 |
| --bd | rgba(255,255,255,0.07) | rgba(0,0,0,0.07) |
| --bd2 | rgba(255,255,255,0.13) | rgba(0,0,0,0.14) |
| --tx | F5F5F4 | 1C1B1A |
| --tx2 | A1A1A0 | 605D58 |
| --tx3 | 6B6B6A | 908D88 |
| --ac | accent.base α1 | accent.base α1 |
| --acs | accent.base α0.13 | accent.base α0.10 |
`isDark` = SwiftUI `colorScheme`; accent = `AccentPreset.current` (`ember F97316, emerald 10B981, blue 3B82F6, violet 8B5CF6, pink EC4899, teal 14B8A6`). Re-sent only when the JSON string changes (`Coordinator.lastTheme`).

### 2.5 JS ↔ Swift protocol
Transport JS→Swift: `window.webkit.messageHandlers.sage.postMessage(obj)` (wrapped in try/catch, function `xt`). Swift→JS: `webView.evaluateJavaScript(...)` only when `webView != nil && ready`; strings embedded via JSON-array-encoding trick (`JSONSerialization([s])` minus brackets, `SWE:39-45`).

**JS → Swift messages** (payload is an NSDictionary; Swift ignores bodies without string `type`, `SWE:206-229`):
| type | payload | when | Swift handling |
|---|---|---|---|
| `ready` | — | end of bundle init, after `new EditorView({state: empty, parent:#editor})` | `controller.ready = true; setDoc(parent.text); setTheme(themeJSON); lastTheme=…; onReady()` (sets view `editorReady=true`) |
| `doc` | `{text, epoch, flush?: true}` | debounced after doc change (see below) or on `sageFlushDoc()` (`flush:true`) | `docAction(epoch, controller.epoch, text, flush)`: apply only if `epoch` is Int == current `controller.epoch` and `text` is String. Apply: `controller.jsText = text`; if binding text differs → set `editor.text` (triggers save debounce); if flush → `onFlushDoc()` = `editor.flushNow()` |
| `openLink` | `{href}` | capture-phase mousedown on any element with `[data-href]` (preventDefault) | `onOpenLink(href)` (http/https/mailto filter) |
| `selection` | `{text}` | 60 ms after selection change | ignored |
| `escape` | — | Esc when slash menu closed | ignored |
| `requestAI` / `requestLink` | `{selection}` / `{rect}` | toolbar actions (toolbar hidden) | ignored |
| `insertImage` | `{b64, ext}` | paste/drop of image file | ignored (image paste is a silent no-op) |

**Swift → JS calls used**: `window.sageSetDoc(text, epoch)`, `window.sageSetTheme(json)`, `window.sageGetDoc && window.sageGetDoc()` (returns `{text, epoch}` or null), `window.sageFlushDoc()`, `window.sageFocus()`. Other exported but unused globals: `sageSetMode, sageScrollToHeading, sageScrollToLine, sageSetStrings, sageMarkSelection, sageClearMark, sageReplaceSelection, sageInsertAtCursor, sageInsertText, sageInsertLink, sageInsertImage, sageSetBase`.

**JS internals that matter** (from `JS`):
- `sageSetDoc(n, e)`: if `e` is number → `Os = e` (current epoch); cancel pending debounce timer, reset burst start; set guard `Xa = true`; `view.setState(newState(n||""))`; blur content; scroll to doc end (`Jc(view, len, 100)`), release guard after 30 ms (changes during setState don't emit `doc`).
- Doc-change debounce `yb`: ignore while guard; `Gi` = burst start time (first change); clear timer; capture `e = Os`; timer delay `xO(now, Gi) = Gi ? max(0, min(250, Gi + 1000 - now)) : 250` → i.e. **250 ms trailing debounce, capped so a continuous typing burst emits at most ~1 s after it began**; on fire post `{type:"doc", text, epoch: e}` and reset `Gi=0`.
- `sageFlushDoc`: cancel timer, `Gi=0`, post `{type:"doc", text, epoch: Os, flush:true}`.

### 2.6 Epoch protocol (`SWE:15-97`) — port as a unit
- `controller.epoch` grows on every `setDoc` and on `beginSwitch()` (meeting switch). `lastPushedEpoch` = epoch of the last `setDoc`.
- `setDoc(text)`: `epoch += 1; lastPushedEpoch = epoch; jsText = text; run sageSetDoc(text, epoch)`. Note `jsText` is updated even if the webview isn't ready (run is a no-op).
- Incoming `doc` with epoch ≠ `controller.epoch` dropped (previous meeting's tail, or a doc emitted before a newer setDoc).
- `fetchDoc()` (async; currently unused in app code): evaluates `sageGetDoc`, accepts answer only if `epoch == lastPushedEpoch` (`acceptFetched`, unit-tested).
- `updateNSView` (`SWE:153-161`): every SwiftUI update, once ready: if binding `text != jsText` → `setDoc(text)` (this is how DB/file/regenerate changes reach JS; echoes are suppressed because the coordinator sets `jsText` on applied `doc`); then theme push if changed.
- Fallback readiness (`SWE:231-238`): `webView(_:didFinish:)` → after **0.4 s**, if still not ready → mark ready, setDoc, setTheme (does NOT call `onReady`).

### 2.7 SummaryEditorModel (`SEM`)
State: `@Published text`, `@Published settledId`, `meetingId`, `everEdited`, `onSave: (meetingId, md)`, `fileURL`, `lastSaved`, `suppressDidSet`, `saveTask`, dir watcher, `reloadWork`. `dirty = text != lastSaved`.
- `text.didSet` (`SEM:19-24`): unless suppressed or `text == lastSaved` → `scheduleSave()`.
- `scheduleSave` (`SEM:109-117`): `everEdited = true`; cancel+re-arm one task: sleep **800 ms** → `flushNow()`.
- `flushNow` (`SEM:87-92`): cancel save task; if meetingId set and dirty → `lastSaved = text; onSave(meetingId, text)` (synchronous main-thread DB + file write).
- `open(meetingId, markdown, fileURL)` (`SEM:65-83`):
  - same meeting & `markdown == lastSaved` → update fileURL, rebuild watcher, keep buffer.
  - same meeting & changed markdown (regenerate landed / external) → cancel pending save (draft discarded deliberately), adopt.
  - different meeting → `flushNow()` old draft, `everEdited=false`, `controller.beginSwitch()`, adopt.
  - then `meetingId=id; fileURL=url; settledId=nil; adopt(markdown)` (suppressed didSet: `lastSaved = text = markdown`), rebuild watcher.
- `closeCurrent()`: flush, cancel watcher, clear ids (exists; called by app on meeting removal etc.).
- Quit: observer on `NSApplicationWillTerminateNotification` (main queue) → `flushNow()` (`SEM:52-58`).
- Watcher (`SEM:121-132`): `open(dir, O_EVTONLY)` on the **parent folder** of the export file; `DispatchSource.makeFileSystemObjectSource(fd, .write, main)`; event → `scheduleReload` = cancel+re-arm **0.3 s** work item → `reloadFromFile`; cancel handler closes fd. Rust: `kqueue` EVFILT_VNODE NOTE_WRITE on a dir fd (or FSEvents) — must survive atomic rename-replace.
- `reloadFromFile` (`SEM:145-153`): requires fileURL, meetingId, `!dirty`, readable UTF-8; `body = stripFrontMatter(content)` trimmed; ignore empty or equal to trimmed `text`; else `text = body` → triggers save (DB + rewrite file; next echo is equal → no-op).

### 2.8 End-to-end timing (typing)
keystroke → JS 250 ms debounce (≤1 s burst cap) → `doc` msg → `editor.text` set → 800 ms Swift debounce → DB `editedAt=now` + `.md` rewrite → folder watcher event → 300 ms → reload compares equal → no-op. Meeting switch / Open in Sage/Obsidian / quit flush immediately (Swift side only; JS-side un-posted keystrokes < 250 ms old are lost on switch — `flushDoc()` exists but isn't called by the view).

---

## 3. Settings

### 3.1 Shell (`SV:70-157`)
- Background `bg`; header VStack(spacing 18) padding h36 top40 bottom8: title `settings.title` semibold 26 tracking −0.52 `text`; tab bar.
- Tab bar (`SV:118-147`): HStack(spacing 2) padding 4, bg `surface`, radius 11. Tabs (order): `general` (glyph settings), `recording` (mic), `transcription` (waves), `summary` (sparkle), `updates` (download); label key `settings.tab.<raw>`. Item: icon 14 lw1.8 + label medium 13.5 (selected `text`, else `text2`), padding h15, height 34; selected pill = radius 8 `surface2` + shadow black 0.18 r2 y1, matchedGeometry slide; switch animation spring(0.35, 0.85). Selected tab is `@State` (resets to General each time Settings is shown).
- Content: ScrollView (no indicators) → VStack(leading, spacing 14), max width 760, padding h36 v20.
- Delete-model confirm overlay `EmberDialog(.danger, dialog.deleteModel.title, dialog.deleteModel.msg {name,size}, common.delete / common.cancel)`.

Reusable pieces:
- `sectionTitle` (`SV:752`): mono 10.5, tracking 0.63, uppercase, `text3`. Sections after the first get `.padding(.top, 14)`.
- `card` (`SV:758`): VStack spacing 12, padding 20, full width, bg `surface2`, 1-pt `border` stroke radius 14.
- `settingRow(title, desc?, glyph?)` (`SV:706`): card with HStack(center, 16): optional icon 16 text2, title semibold 15 `text` + desc regular 13 `text2` (spacing 4), Spacer(12), trailing control.
- `segmentCard` (`SV:269`): title semibold 15, desc regular 13 text2 top4 bottom16, control.
- `segmented` (`SV:543-572`): HStack spacing 3 padding 4 bg `surface` radius 11; item: optional flag emoji (system 14) / SF Symbol (system 12.5 medium) + label medium 13.5; padding h14, height 34; active pill like tabs (radius 8 surface2 shadow), matchedGeometry per group; tap animation spring(0.35, 0.8).
- `pathField` (`SV:734`): optional caption (mono 10.5 uppercase text3); HStack(10): path mono 12 text2 1 line middle-truncation, padding h14 height 44 bg `surface` stroke `borderStrong` radius 10; `EmberButton(.secondary, h44)`.
- `note` (`SV:641`): regular 12.5 text2, wraps.
- Dropdown fields (Device/LocalModel/Template, `SV:578-639, 925-979, 1076-1137`): caption mono 10.5 uppercase text3; button: text regular 13.5 + chevron 14 rotated 90, padding h14 height 40 bg `surface` stroke `borderStrong` radius 11; NSPopover (arrow bottom) with rows (height 32 / template rows v-pad 7, padding h10, check 13 accent) — widths: device 280 (max h 320, scroll), local model 260 (no scroll), template 320 (max h 360, scroll).
- `sizeUnit` = "МБ" for ru else "MB".

### 3.2 General tab (`SV:161-189`)
| Group (key) | Control | Label/desc keys | Storage | Default | Side effect |
|---|---|---|---|---|---|
| `settings.group.appearance` | segmented Light/Dark/Auto (symbols `sun.max`, `moon`, `laptopcomputer`) | `settings.theme(.desc)`, `settings.theme.light/dark/auto` | UD `ember.theme` (`light/dark/auto`) | auto | `ThemeManager.setTheme` → app appearance |
| | accent swatches | `settings.accent(.desc)` | UD `ember.accent` | `ember` | `ThemeManager.setAccent` sets `AccentPreset.current` globally (editor theme re-pushed) |
| | segmented languages (flag + nativeName: 🇬🇧 English, 🇷🇺 Русский, 🇨🇳 简体中文) | `settings.language(.desc)` | UD `ember.language` (`en/ru/zh`) | (see localization spec) | `LocaleManager.setLanguage` with easeInOut 0.3; `EmberApp.swift:81` reloads `TemplateStore` on language change (built-in template texts are language-specific) |
| `settings.group.system` | Launch at login card | `settings.launchAtLogin(.desc)`, `.approve`, `common.open` | system (SMAppService), no UD | — | see 3.7 |
| `settings.group.notifications` | EmberToggle | `settings.notifications(.desc)` | UD `ember.notifications` | true | gates user notifications (app flows spec) |
| `settings.group.calendar` | calendar card | see 3.8 | UD `ember.calendarTitles` | false | EventKit access request |
| `settings.group.data` | pathCard export folder, button `common.choose` | `settings.exportFolder(.desc)` | UD `ember.exportFolder` | `~/Documents/Ember` | NSOpenPanel |
| | card `settings.dataLocation` + pathField caption `settings.dataFolder`, button `common.open` | | — | `~/Library/Application Support/Ember` | reveal |

Accent swatches (`SV:249-266`): HStack spacing 11; per preset circle 26×26 filled base hex, padding 4, ring = circle strokeBorder `text` width 2 (0 when not selected) inset −4 (ring diameter 34); tap → setAccent; animation easeInOut 0.15.

Export folder (`SV:684-691`): `NSOpenPanel` canChooseDirectories=YES, canChooseFiles=NO, allowsMultipleSelection=NO, prompt=`t("common.choose")`, `runModal`; OK → store `url.path`. No security-scoped bookmark (app not sandboxed).
Data folder open (`SV:699-704`): create dir; `NSWorkspace activateFileViewerSelectingURLs:` with `ember.sqlite` if it exists else the folder.

### 3.3 Recording tab (`SV:785-820`)
1. `settings.group.notifications`: row `settings.recording.notifyOnStart(.desc)` toggle → UD `ember.notifyOnStart`, default true.
2. `settings.group.processing`: row `settings.recording.deferred(.desc)` toggle → UD `ember.deferredProcessing`, default false; disabled when `autoSummary == false`, whole row opacity 0.5 then (value retained).
3. `settings.group.liveContext`: overlay card (3.4).
4. `settings.group.devices`: card: `settings.recording.devices(.desc)`; HStack(top,16) two DeviceSelectFields — mic (`settings.recording.microphone`, default label `settings.recording.micDefault`, list `AudioDevicesModel.inputs`, UD `ember.micDevice`) and system (`settings.recording.systemAudio`, `settings.recording.systemDefault`, `outputs`, UD `ember.systemDevice`); "" = system default (first row, then divider if any devices). Field shows default label if stored UID not in current list. Notes `settings.recording.micNote`, `settings.recording.sysNote` (spacing 5, top 2). Device list is live (CoreAudio monitor — audio spec).

### 3.4 Live overlay card (`SV:825-921`)
- `hasKey = SettingsStore.deepseekKey() != nil`; `localReady` = any of `LiveContextLogic.allowedLocalIds = [qwen3:1.7b-dwq, qwen3:1.7b, qwen3:4b-2507, qwen3:4b]` has state `.ready`; `usable = hasKey || localReady`.
- Header: `settings.overlay` + `settings.overlay.desc` (lineSpacing 2); toggle UD `ember.liveOverlay` (default false), disabled + opacity 0.45 when unusable.
- Not usable → for `localModelId = qwen3:1.7b-dwq`: downloading → note `"<displayName> — NN%"`; else note `settings.overlay.unavailable.why` + `EmberButton("\(model.download) · <name>", .secondary, h30)` → `summary.startDownload`.
- Usable & on: caption `settings.overlay.model`; segmented Auto/Cloud/Local (`settings.overlay.model.auto|cloud|local`) → UD `ember.liveOverlayModel` (`auto` default); Cloud tap ignored without key; without key note `settings.overlay.cloudNeedsKey`. If route ≠ cloud: LocalModelSelectField (`settings.overlay.localModel`, models = catalog ∩ allowed — all, not only downloaded) → UD `ember.liveOverlayLocalModel` (default `qwen3:1.7b-dwq`); status note: ready → nothing; downloading → `"<name> — NN%"`; absent/failed → note `settings.overlay.needsModel` + download button.

### 3.5 Transcription / Summary tabs (`SV:280-345`)
Summary tab only, first: row `settings.autoSummary(.desc)` toggle → UD `ember.autoSummary` default true.
Section title `settings.transcription.title` / `settings.summary.title`, then catalog groups (order fixed, no sorting at runtime):
- Transcription (`TranscriptionCatalog`): `models.group.compact` [tinyasr 37 MB], `models.group.russian` [GigaAM v3 230], `models.group.multilingual` [Small 480, Medium 1500, Large V3 Turbo 1600 (recommended)]. Default `openai_whisper-large-v3_turbo`. Desc: tinyASR `model.tinyasr.desc`; GigaAM `model.gigaam.desc · model.ramHint{g}`; Whisper `model.ramHint{g}` (RAM 1/2/3 GB). Meta `"<sizeMB> MB"`.
- Summary (`SummaryCatalog`): `models.group.light` [Qwen3 1.7B DWQ 1000 (note `model.dwq.desc`), Qwen3 1.7B 1050], `models.group.standard` [Qwen3 4B Instruct 2300 (recommended, `model.qwen2507.desc`), Qwen3 4B 2400], `models.group.max` [Qwen3 8B DWQ 4650 (balanced, `model.dwq.desc`), Qwen3 8B 4700]. RAM hint 8/8/8/8/16/16 GB; context 40960. Desc `[note · ]model.ramHint{g}`; meta `"<size> MB · 40960 <model.tokens>"`. Default `qwen3:4b-2507`.
- Group label (`SV:982`): mono 10.5 tracking 1.2 uppercase text3, top 6.
- Card per model = `EmberModelCard` (`DesignSystem/Components/EmberModelCard.swift`) inside VStack(trailing, 4) with optional delete link.
  - State map: absent→download, downloading(p), ready→ready/selected (selected if id == UD model id), failed.
  - Card: padding h20 v18, radius 14, bg `accentWeak` if selected else `surface2`, border `rec·0.4` if failed / `accent` if selected / `border`; state animation easeInOut 0.28. Left: name semibold 15 tracking −0.15; badge (`model.badge.recommended|balanced`) mono 9.5 tracking 0.76 uppercase accentText on accentWeak padding h8 v3 radius 6; status (ready/selected: 6-pt `good` dot + `model.ready|model.selected` regular 11 good; failed: `rec` dot + `model.failed`); desc regular 13 text2 (or error text regular 12.5 rec ≤2 lines when failed with message); meta mono 11.5 text3 top 2.
  - Right control: download → button (download icon 14 + `model.download` medium 13, padding h14 h34, bg surface, border, radius 11); downloading → `"done / total MB · NN%"` (done = round(p·total)) mono 12 accentText + 128×5 capsule track `surface` with accent fill width `max(4, 128p)`; failed → `arrow.clockwise` + `model.retry` in rec, bg rec·0.10, border rec·0.45, radius 11; ready → `model.select` medium 13 padding h16 h34 border `borderStrong` radius 11; selected → 26-pt accent circle with white check 14 (lw 2.6, not clickable).
  - Actions (`SV:659-682`): ready → select (UD `ember.whisperModel` / `ember.summaryModel`); absent/failed → select AND start download; downloading → cancel download (selection stays).
  - Delete link (ready/selected only): `settings.model.delete` regular 12 text3, trailing → confirm dialog → `transcription.delete(id)` / `summary.delete(id, repoId)`; if it was selected → reset to catalog default (`SV:107-116`) — note the default may itself be not downloaded.
- TinyASR language row (only when TinyASR selected, `SV:332-345`): settingRow `settings.tinyasr.language` with native `Picker(.menu)` (NSPopUpButton), options `interface, auto, en, ru, uk` labelled `settings.tinyasr.language.<raw>` → UD `ember.tinyASRLanguage`, default `interface` (= UI lang if en/ru, else auto-detect).
- Summary tab then: Templates section (3.6) and DeepSeek section (3.9).

### 3.6 Templates (`SV:1033-1072`)
Section `settings.template.title` (top 14); card: desc `settings.template.desc`; TemplatePickerField caption `settings.template.picker`, selected = UD `ember.summaryTemplate` (default `standard`), falls back to first template/"Standard" name; buttons row (spacing 8, secondary h34): `settings.template.open` → `NSWorkspace activateFileViewerSelectingURLs:[Templates folder]` (`~/Library/Application Support/Ember/Templates`); `common.import` → NSOpenPanel (allowedContentTypes `[UTType(filenameExtension:"md")]`, single) → copy into folder overwriting same name → toast `settings.template.imported` (good) or `settings.template.importFailed` (error); default NOT changed; `settings.template.restore` → rewrite `Standard.md` from code. Template list auto-reloads via TemplateStore folder watcher (summary spec). There is no in-app template text editor — editing is in Finder/external editor.

### 3.7 Launch at login (`SV:992-1029`, `Core/Integrations/LaunchAtLogin.swift`)
- On appear: `isOn = SMAppService.mainApp.status == .enabled`; `needsApproval = status == .requiresApproval`.
- Toggle set: `register()`/`unregister()` (errors logged only), then re-read status into toggle (toggle can bounce back) and needsApproval.
- needsApproval → warn text `settings.launchAtLogin.approve` (regular 12.5 warn) + link `common.open` → `SMAppService.openSystemSettingsLoginItems()`.

### 3.8 Calendar card (`SV:193-246`, `CalendarTitles.swift`)
Toggle UD `ember.calendarTitles`. On appear read `EKEventStore.authorizationStatusForEntityType(EKEntityTypeEvent)` → `.fullAccess`=granted, `.notDetermined`, else denied. On toggle → ON: if notDetermined `EKEventStore().requestFullAccessToEventsWithCompletion` then re-read. Shown only when enabled: granted → 6-pt good dot + `settings.calendar.granted` (12.5 good); denied → `settings.calendar.denied` (warn) + link `settings.calendar.open` → `x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars`; notDetermined → nothing. Requires Info.plist `NSCalendarsFullAccessUsageDescription`.

### 3.9 DeepSeek (`SV:350-449`)
Section `settings.deepseek.title`; card (spacing 12), on appear `refreshDeepseek`:
- Key present (`SecretStore` account `deepseek-api-key`, device-bound AES-GCM file under Application Support/Ember/Secrets — see data spec): `"••••••••"` mono 13 text2 + `settings.deepseek.valid` (12.5 good) + `EmberButton(settings.deepseek.delete, .secondary, h30)` → delete secret, remove UD `ember.deepseekModel`, reset state. If models list loaded: `settings.deepseek.model` label + borderless `Menu` (NSMenu) of ids, label = stored model or first or "—", mono 12.5 → UD `ember.deepseekModel`. If list failed: `settings.deepseek.unavailable` (warn).
- No key: `SecureField` (NSSecureTextField) placeholder `settings.deepseek.placeholder`, mono 13, padding h12 height 36 bg surface stroke borderStrong radius 9 + `EmberButton(.primary, h36)` label `settings.deepseek.save` or `settings.deepseek.checking` while checking; disabled while checking or draft blank. Save: trim → `DeepSeekClient.listModels(key)` (GET `/models`, summary spec) → success: store key, `deepseekModel = models.first ?? ""`, clear draft; failure → `settings.deepseek.invalid` (12.5 rec).
- Always: note `settings.deepseek.desc`.

### 3.10 Updates tab (`SV:473-516`)
Card 1: HStack: title (semibold 15) by `updater.phase`: checking `update.checking`; available `update.available{v}`; downloading `update.downloading{p}`; installing `update.downloading{p:100}`; readyToInstall `update.readyToInstall{v}`; failed → raw message; idle/upToDate `settings.upToDate`. Under it `"\(settings.version) \(CFBundleShortVersionString ?? "1.3.0")"` mono 12 text3. Right: available → primary `update.download` → `updater.update()`; readyToInstall → primary `update.restart` → `restart()`; checking/downloading/installing → small `NSProgressIndicator` spinner; else secondary `settings.checkUpdates` → `checkNow()`.
Card 2: `settings.autoUpdate` regular 14 + toggle bound to `updater.autoUpdate` (key/default: OTA spec). No separate "About" screen beyond the version line.

### 3.11 UserDefaults summary (domain `com.kslff.ember`)
`ember.summaryModel` (qwen3:4b-2507), `ember.whisperModel` (openai_whisper-large-v3_turbo), `ember.tinyASRLanguage` (interface), `ember.autoSummary` (true), `ember.notifications` (true), `ember.notifyOnStart` (true), `ember.exportFolder` (~/Documents/Ember, written only when picked), `ember.micDevice` (""), `ember.systemDevice` (""), `ember.deferredProcessing` (false), `ember.summaryTemplate` (standard), `ember.calendarTitles` (false), `ember.deepseekModel` (""), `ember.liveOverlay` (false), `ember.liveOverlayModel` (auto), `ember.liveOverlayLocalModel` (qwen3:1.7b-dwq), `ember.theme` (auto), `ember.accent` (ember), `ember.language`. Store writes on every change (Swift `didSet`) — note `SettingsStore.init` assigns without triggering didSet, so defaults are NOT written until changed.

---

## 4. Apple APIs (objc2 targets)
- WebKit: `WKWebViewConfiguration`, `WKUserContentController -addScriptMessageHandler:name:`, `WKScriptMessageHandler -userContentController:didReceiveScriptMessage:` (body → NSDictionary/NSString/NSNumber), `WKNavigationDelegate -webView:didFinishNavigation:`, `WKWebView -loadFileURL:allowingReadAccessToURL:`, `-evaluateJavaScript:completionHandler:`, KVC `setValue:@NO forKey:@"drawsBackground"`.
- AppKit: `NSPasteboard generalPasteboard clearContents / setString:forType:`, `NSWorkspace openURL:`, `URLForApplicationWithBundleIdentifier:`, `URLForApplicationToOpenURL:`, `openApplicationAtURL:configuration:completionHandler:`, `activateFileViewerSelectingURLs:`, `NSOpenPanel` (+`allowedContentTypes` with `UTType typeWithFilenameExtension:@"md"`), `NSCursor resizeLeftRightCursor push/pop`, `NSPopover`, `NSApplicationWillTerminateNotification`.
- Dispatch/POSIX: `open(O_EVTONLY)` + `DISPATCH_SOURCE_TYPE_VNODE` `DISPATCH_VNODE_WRITE` (Rust: kqueue `EVFILT_VNODE`/`NOTE_WRITE`).
- ServiceManagement: `SMAppService.mainAppService status/registerAndReturnError:/unregisterAndReturnError:`, `+openSystemSettingsLoginItems`.
- EventKit: `EKEventStore authorizationStatusForEntityType:`, `requestFullAccessToEventsWithCompletion:`.

## 5. Port risks / hard parts
1. **Webview hosting** in a Rust UI: needs a native `WKWebView` embedded in the layout with transparent background, correct z-order under the skeleton overlay, opacity toggling, and NSPopover/dialog overlays above it. If the chosen UI framework can't composite a native NSView child with overlays (dialog must cover it), this is a blocker — evaluate with EvalUIFramework. Reuse `index.html` + `editor.js` + fonts byte-identical.
2. **Epoch protocol and echo suppression** (`jsText`) must be reproduced exactly, including the `updateNSView` diff-push semantics (push only when model text ≠ last text known in JS). Missing pieces cause cursor resets or cross-meeting overwrites.
3. **Shared `ready` flag across webview re-creation**: the Swift controller keeps `ready=true` after the first webview; a new WKWebView for the next meeting receives `run(...)` calls before its page loaded (silently lost) until its own `ready` message re-pushes doc. Behaviorally the `ready` message always re-syncs, so final state is correct; replicate or (better, invisible) keep a single persistent webview. Skeleton ≥550 ms masks it.
4. Two debounces (JS 250 ms/1 s cap, Swift 800 ms) + folder watcher 300 ms + quit flush; unflushed JS-side text (<250 ms) is lost on meeting switch in the original — replicate, don't "fix" silently.
5. Main-thread synchronous DB + file write on save.
6. Template change persists before the confirm dialog — cancel leaves template changed with the old summary.
7. Native controls: `Picker(.menu)` (NSPopUpButton) for TinyASR language, borderless `Menu` for DeepSeek models, `SecureField`, `ProgressView.small` — need native-looking equivalents.
8. `matchedGeometryEffect` sliding pills for tab bar / segmented controls (spring 0.35/0.85 and 0.35/0.8).
9. SMAppService for an ad-hoc-signed Rust bundle: `register` may require approval; status must be re-read.
10. Dead code `SummaryMarkdownView` — don't port.

## 6. Open questions
- Exact string values for each key live in `Core/Localization/LocalizedStrings.swift` (localization spec); default for `ember.language` is defined in `LocaleManager` (system-language based).
- `updater.autoUpdate` key/default and phases → OTA spec.
- `OnboardingDots`, `SageGlowButton`, `EmberDialog`, `EmberToggle`, `EmberButton` metrics → design-system spec.
- Where `summaryEditor.closeCurrent()` is called (meeting delete) → app flows spec.

## 7. Behavioral test checklist
Meeting detail
- [ ] Select meeting → header title/meta (date in UI language, duration variants <1 min / min / h, participants) render; split ≈53.5/46.5.
- [ ] Drag divider: cursor resize; clamps at 320 pt each side; no drag when window < 640 pt content.
- [ ] Double-click title → inline edit; Return commits; click-away commits; empty/unchanged reverts; sidebar updates.
- [ ] Copy → pasteboard `[mm:ss] text` lines, no speaker tags.
- [ ] Transcript: timecodes, `[Я]/[С]` (ru), `[Me]/[S]` (en), `[我]/[对]` (zh), blank column for unknown; empty transcript shows `meeting.processing`.
- [ ] Processing: spinner; multi-step shows "STEP n OF t" + stage title + dots with upward cross-fade on step change; queued shows queue text; regenerate shows only title.
- [ ] No summary: empty state; Generate runs; template chip popover lists templates with descriptions, check on current; choosing one with no summary only changes chip.
- [ ] Ready: shimmer ≥550 ms then editor fades in; light/dark theme and accent change re-theme editor live.
- [ ] Type in editor → DB `editedAt` set and `.md` rewritten within ~1–1.8 s; quit within 800 ms still saves.
- [ ] Edit the exported `.md` externally (atomic save) while no local typing → editor updates within ~0.3 s; with unsaved typing → file ignored.
- [ ] Regenerate on unedited summary → immediate; on edited → info dialog; Cancel keeps text; Confirm regenerates and editor shows new text, meeting renamed from `# ` heading (unless calendar title).
- [ ] Change template on existing summary → regenerate (dialog if edited).
- [ ] Switch meetings mid-typing → previous draft saved to the previous meeting only.
- [ ] Click http link in editor → browser; other schemes ignored; image paste ignored; no toolbar/slash menu.
- [ ] Footer: Sage installed → Sage button opens `sage://open?path&root`; else Obsidian link opens `obsidian://open?path`, fallback default app; file at `<export>/<dd.MM.yyyy>/<title>.md` with front matter.
Settings
- [ ] Tabs order/icons, sliding pill; opens on General each time.
- [ ] Theme/accent/language switch apply instantly and persist across relaunch; language change reloads templates.
- [ ] Launch at login toggle reflects System Settings; approval warning + Open.
- [ ] Notifications toggle persists; calendar toggle requests access once; granted/denied states; denied link opens Privacy_Calendars.
- [ ] Export folder chooser updates path (middle truncation); data folder Open reveals `ember.sqlite`.
- [ ] Recording: notify-on-start toggle; deferred disabled + 50 % when auto-summary off; device pickers list live devices, default row, checkmark, persisted UID.
- [ ] Overlay: disabled with reason + download button when no key & no small model; route segmented; Cloud inert without key + note; local model picker + inline download status.
- [ ] Model cards: download → progress "x / y MB · p%" → Ready → Select → Selected; cancel during download; failed shows error + Retry; Delete link → danger dialog → deleted; deleting selected resets to default.
- [ ] TinyASR language row only when TinyASR selected.
- [ ] Auto-summary toggle at top of Summary tab.
- [ ] Templates: picker, Open folder, Import (.md only) with success/failure toast, Restore Standard.
- [ ] DeepSeek: save invalid key → error; valid → masked + model menu (first model auto-picked); delete clears; list failure → unavailable warning.
- [ ] Updates: each phase title/button; version line; auto-update toggle.

# 08 — Persistence, Settings, Secrets, OTA updater, release packaging

Source of truth: `native/` at `release/1.7.1` (installed build 1.7.1, build 18). Paths below are relative to `native/` unless absolute.
Observed facts about the user's machine come from read-only inspection on 2026-12-11 (structure/schema/key names/types only — no contents).

Files covered:
- `Modules/Services/Persistence/Sources/MeetingStore.swift` (all DB code), `PersistenceService.swift` (empty module marker)
- `Modules/Core/Core/Sources/Settings/SettingsStore.swift`, `SecretStore.swift`
- `Modules/Core/Core/Sources/Models/{ModelPaths,Meeting,MeetingSummary,TranscriptSegment}.swift`
- `Modules/Services/Updater/Sources/{UpdaterService,UpdateEngine}.swift`, `Modules/Core/Core/Sources/Update/{UpdateLogic,UpdateModels}.swift`
- `Modules/Core/Core/Sources/Logic/ReleaseNotes.swift`, `App/Sources/WhatsNewView.swift`, `App/Sources/AppShell.swift` (banner/overlay wiring), `App/Sources/EmberApp.swift` (AppDelegate hooks)
- `scripts/package.sh`, `scripts/patch-sherpa-onnx.sh`, `App/Resources/Info.plist`, `App/Resources/Ember.entitlements`, `Project.swift`
- Tests: `Tests/UpdateLogicTests.swift`, `SettingsStoreTests.swift`, `ReleaseNotesTests.swift`, `EmberTests.swift`

---

## 1. On-disk layout (complete footprint of `com.kslff.ember`)

`<AS>` = `~/Library/Application Support/Ember` (`FileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first + "Ember"`, fallback `NSTemporaryDirectory()/Ember`; created on first access — `ModelPaths.swift:7-13`).

| Path | What | Writer / reader | Notes |
|---|---|---|---|
| `<AS>/ember.sqlite` | The only database (GRDB `DatabaseQueue`) | `MeetingStore.swift:26-38` | Observed 15 MB, 155 meetings, ~38k segments. Journal mode **DELETE** (DatabaseQueue default, no WAL → no `-wal/-shm` files). `page_size 4096`, UTF-8, `auto_vacuum 0`. |
| `$TMPDIR/ember-<UUID>.sqlite` | Fallback DB if `<AS>/ember.sqlite` can't be opened | `MeetingStore.swift:33-34` | Sets `persistenceDegraded = true` → toast `toast.persistenceDegraded` (`AppModel.swift:121`). Last resort: in-memory `DatabaseQueue()`; if even that fails → `fatalError`. |
| `<AS>/Secrets/` (dir mode `0700`) | Encrypted secrets, one file per account | `SecretStore.swift:98-107` | Only file today: `deepseek-api-key` (mode `0600`, observed 63 bytes = 12 nonce + 35 plaintext + 16 tag). See §4. |
| `<AS>/Templates/*.md` | Summary templates (YAML header + prompt body) | `SummaryTemplates.swift:35-41`, `BuiltinTemplates.swift` | Built-ins: `Standard.md, Daily.md, Interview.md, 1x1.md, Final Interview.md, TODO.md, Demo.md, Grooming.md`. Template id = slug of filename stem (lowercase, non-alphanumerics → `-`, collapsed; empty → `template`) (`SummaryTemplates.swift:126-131`). Details in the summary spec. |
| `<AS>/models/gigaam/<variant>/` | GigaAM ONNX (`encoder.int8.onnx, decoder.onnx, joiner.onnx, tokens.txt`) | `ModelPaths.gigaAMModelDir` (`ModelPaths.swift:26-30`) | Observed `gigaam-v3-rnnt`. |
| `<AS>/models/tinyasr/<variant>/` | TinyASR: `ember-tinyasr-macos-arm64` (exec), `en-ru-uk.tzf`, `silero_vad.onnx` | `ModelPaths.tinyASRModelDir` (`:32-36`), `TinyASR.swift:17-33` | Installed-check is by exact byte size (exec = 1 957 440 B) + executable bit (`TinyASR.swift:35-41`). |
| `<AS>/models/argmaxinc/whisperkit-coreml/<variant>/` | WhisperKit CoreML models | `ModelPaths.whisperModelDir` (`:20-24`); WhisperKit `downloadBase = <AS>` | WhisperKit itself appends `models/argmaxinc/whisperkit-coreml/<variant>`. Absent on this machine. |
| `~/Library/Caches/models/<repoId>/` | MLX LLM weights (e.g. `mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510`, 2.2 GB observed) | `ModelPaths.mlxModelDir` (`:41-44`), `HubFetch` (`Summary/Sources/ModelIO.swift`) | **NOT namespaced by app** (legacy swift-transformers hub layout). Must never move. |
| `<AS>/live.log` | Plain-text live-overlay diagnostics, `HH:mm:ss.SSS <msg>\n`, truncated at every recording start | `LiveContextEngine.swift:475-497` (`LiveLog`) | |
| `<AS>/PendingUpdate/` | Updater staging: unzipped `Ember.app` | `UpdateEngine.stagingDir` (`UpdateEngine.swift:123-127`) | Deleted by the quit helper after applying. |
| `<AS>/recordings/` | **Legacy** audio dir (pre-1.4?) | only purged: `RecordingEngine.purgeRecordings` (`RecordingEngine.swift:371-385`) | Contents deleted on every launch + terminate. |
| `~/Library/Caches/Ember/rec/` | Transient recording audio (session + deferred processing) | `RecordingEngine.recordingsDir` (`:362-366`) | ALL items deleted on launch (`AppModel.swift:115`) and in `applicationWillTerminate` (`EmberApp.swift:35`). |
| `$TMPDIR/ember-update-<UUID>.zip` | Downloaded update zip | `UpdateEngine.swift:195` | **Never deleted** by the app (OS temp cleanup). |
| `$TMPDIR/ember-tinyasr-<UUID>/` | TinyASR scratch | `TinyASR.swift:190` | |
| `/Applications/Ember.app(.new|.bak)` | Swap siblings during update | `UpdateEngine.applyOnQuit`, `UpdaterService.selfHeal` | |
| `~/Library/Preferences/com.kslff.ember.plist` | UserDefaults (via cfprefsd) | everywhere | See §3. |
| `~/Library/Caches/com.kslff.ember/` (`Cache.db*`, `fsCachedData`, `WebKit/`) | URLSession shared cache + WKWebView cache | system, keyed by bundle id | |
| `~/Library/HTTPStorages/com.kslff.ember`, `~/Library/WebKit/com.kslff.ember` | Cookies / WKWebView data (summary editor) | system, keyed by bundle id | |
| Export folder (default `~/Documents/Ember`) | `<root>/<dd.MM.yyyy>/<title>.md` with YAML front-matter | `SummaryExport.swift`, key `ember.exportFolder` | Not data-of-record (DB is), but the live editor syncs edits from it. User has a custom folder set. |
| Unified log subsystem `com.kslff.ember` | categories `pipeline, live, audio, mic, calldetect, launch` | `Logger(subsystem:category:)` | os_log only. |

Not present / not used: no Containers (not sandboxed), no Saved Application State, no URL scheme, no sockets/ports, no lock files, no LaunchAgents plist (login item via `SMAppService.mainApp`).

Tauri-era (≤1.2.x) data lived in `~/Library/Application Support/com.kslff.ember/` (`meeting_minutes.sqlite`, `store.json` — `git show v1.2.1:frontend/src-tauri/src/database/manager.rs:42-60`). The native app **never migrated it**; that directory does not exist on this machine.

## 2. Database (`ember.sqlite`)

### 2.1 Open sequence (`MeetingStore.init`, `MeetingStore.swift:16-38`)
1. Create `<AS>` dir (ignore errors). Open `DatabaseQueue(path: <AS>/ember.sqlite)` with default GRDB `Configuration` (foreign keys ON, busy mode = immediate error, journal DELETE).
2. On failure → `$TMPDIR/ember-<UUID>.sqlite`, `degraded = true`. On failure → in-memory, `degraded = true` (in tests `inMemory: true` → not degraded).
3. `try? migrate()` (errors swallowed), then `reload()`.
All reads/writes are synchronous on the main actor; every mutating call is followed by `reload()` (full `SELECT * FROM meeting ORDER BY createdAt DESC`) except `saveTranscript`/`saveSummary`. **All errors are swallowed (`try?`)** — a failed write is silent.

### 2.2 Migrations (GRDB `DatabaseMigrator`, table `grdb_migrations(identifier TEXT NOT NULL PRIMARY KEY)`), in order
Observed rows on the real DB: exactly these 5.

| # | Identifier | DDL (`MeetingStore.swift:42-87`) |
|---|---|---|
| 1 | `v1` | `CREATE TABLE "meeting" ("id" TEXT PRIMARY KEY, "title" TEXT NOT NULL, "createdAt" DOUBLE NOT NULL, "updatedAt" DOUBLE NOT NULL, "duration" DOUBLE, "participants" INTEGER, "folderPath" TEXT)`; `CREATE TABLE "segment" ("id" TEXT PRIMARY KEY, "meetingId" TEXT NOT NULL, "text" TEXT NOT NULL, "startSeconds" DOUBLE NOT NULL, "endSeconds" DOUBLE NOT NULL, "idx" INTEGER NOT NULL)` + `CREATE INDEX "segment_on_meetingId" ON "segment"("meetingId")`; `CREATE TABLE "summary" ("meetingId" TEXT PRIMARY KEY, "tldr" TEXT NOT NULL, "decisions" TEXT NOT NULL, "tasks" TEXT NOT NULL, "markdown" TEXT NOT NULL)` |
| 2 | `v2-segment-source` | `ALTER TABLE "segment" ADD COLUMN "source" TEXT NOT NULL DEFAULT 'unknown'` |
| 3 | `v3-segment-speaker` | `ALTER TABLE "segment" ADD COLUMN "speaker" INTEGER NOT NULL DEFAULT 0` |
| 4 | `v4-summary-editedat` | `ALTER TABLE "summary" ADD COLUMN "editedAt" DOUBLE` |
| 5 | `v5-meeting-template` | `ALTER TABLE "meeting" ADD COLUMN "templateId" TEXT NOT NULL DEFAULT ''` |

GRDB semantics to replicate in Rust: create `grdb_migrations` if missing; for each identifier not present (in registration order) run its DDL **and** `INSERT INTO grdb_migrations VALUES(?)` in one transaction (GRDB wraps each migration in an immediate transaction; foreign-key checks deferred). Real schema text (as stored by GRDB, `.schema`):
```sql
CREATE TABLE grdb_migrations (identifier TEXT NOT NULL PRIMARY KEY);
CREATE TABLE IF NOT EXISTS "meeting" ("id" TEXT PRIMARY KEY, "title" TEXT NOT NULL, "createdAt" DOUBLE NOT NULL, "updatedAt" DOUBLE NOT NULL, "duration" DOUBLE, "participants" INTEGER, "folderPath" TEXT, "templateId" TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS "segment" ("id" TEXT PRIMARY KEY, "meetingId" TEXT NOT NULL, "text" TEXT NOT NULL, "startSeconds" DOUBLE NOT NULL, "endSeconds" DOUBLE NOT NULL, "idx" INTEGER NOT NULL, "source" TEXT NOT NULL DEFAULT 'unknown', "speaker" INTEGER NOT NULL DEFAULT 0);
CREATE INDEX "segment_on_meetingId" ON "segment"("meetingId");
CREATE TABLE IF NOT EXISTS "summary" ("meetingId" TEXT PRIMARY KEY, "tldr" TEXT NOT NULL, "decisions" TEXT NOT NULL, "tasks" TEXT NOT NULL, "markdown" TEXT NOT NULL, "editedAt" DOUBLE);
```
No foreign keys, no triggers, `PRAGMA user_version = 0`.

### 2.3 Column formats
- `meeting.id`, `segment.id`: `UUID().uuidString` → 36-char **uppercase** hyphenated UUID (observed len 36). Legacy demo ids start with `demo-` (purged once, §2.4).
- `createdAt`, `updatedAt`, `summary.editedAt`: REAL, Unix seconds (`Date.timeIntervalSince1970`, fractional). Not Apple reference-date.
- `meeting.duration`: REAL seconds, nullable (observed never null). `participants`: INTEGER nullable (observed **always NULL**). `folderPath`: TEXT nullable (observed always NULL; field exists on `Meeting` but nothing writes it).
- `meeting.templateId`: `""` until a template is applied, else template id (observed values `""` and `standard`).
- `segment.source`: `TranscriptSource.rawValue` ∈ `mic | system | unknown`; unknown string → `.unknown` on read (`MeetingStore.swift:219-220`). UI tags: mic → `[mic]`, system → `[mac]` (`TranscriptSegment.swift:13-19`).
- `segment.speaker`: **not mapped** by `SegmentRow` in 1.7.1 → every insert gets default `0` (diarization numbering removed in 1.6.0). Must keep the column; insert must omit it or write 0.
- `segment.idx`: 0-based array position at save time; reads `ORDER BY idx`.
- `summary.decisions`: JSON array of strings, produced by Swift `JSONEncoder` (default: no pretty print, **`/` escaped as `\/`**, non-ASCII raw UTF-8). Decode failure → `[]`.
- `summary.tasks`: JSON array of `SummaryTask` objects `{"id": String, "text": String, "assignee": String?}`; nil `assignee` is **omitted** (synthesized `encodeIfPresent`). `id` and `text` are required by the Swift decoder — writing objects without `id` makes the whole array decode to `[]` in Swift. Key order unspecified.
- Observed real data: all 150 summaries have `decisions = "[]"`, `tasks = "[]"`, `tldr = ""`, non-empty `markdown`, `editedAt NULL` — i.e. only `markdown` carries content today; the structured columns are legacy but must still be written as valid JSON (`"[]"`).
- Observed integrity quirks to tolerate: 6 meetings without a summary row; 3 orphan segment rows with no meeting.

### 2.4 Operations (exact SQL semantics)
| API | Behavior |
|---|---|
| `reload()` | `SELECT * FROM meeting ORDER BY createdAt DESC` → `meetings` (published). |
| `upsert(m)` | GRDB `save`: `UPDATE meeting SET title,createdAt,updatedAt,duration,participants,folderPath,templateId WHERE id=?`; if 0 rows changed → `INSERT` with those 8 columns. Then reload. Rust: `INSERT … ON CONFLICT(id) DO UPDATE SET <same 7 columns>`. |
| `rename(id,title)` | `UPDATE meeting SET title=?, updatedAt=<now unix> WHERE id=?`; reload. |
| `setMeetingTemplate(id,tpl)` | `UPDATE meeting SET templateId=? WHERE id=?` (does NOT bump updatedAt); reload. |
| `meeting(id)` | fetch by PK. |
| `delete(id)` | one write transaction: `DELETE FROM meeting WHERE id=?; DELETE FROM segment WHERE meetingId=?; DELETE FROM summary WHERE meetingId=?`; reload. |
| `saveTranscript(meetingId, segs)` | one transaction: `DELETE FROM segment WHERE meetingId=?` then `INSERT` each `(id,meetingId,text,startSeconds,endSeconds,idx,source)` with `idx = enumerate index`. No reload. |
| `transcript(meetingId)` | `SELECT … WHERE meetingId=? ORDER BY idx`. |
| `saveSummary(meetingId, s)` | GRDB `save` (update-else-insert) of all 6 columns. |
| `summary(meetingId)` | fetch by PK; nil if absent. |
| `purgeDemo()` | transaction: delete segments/summaries with `meetingId LIKE 'demo-%'`, meetings with `id LIKE 'demo-%'`; reload. Called once, guarded by `ember.purgedDemo` (`AppModel.swift:117-120`). |

Settings → "App data" row opens Finder selecting `<AS>/ember.sqlite` (or the folder if missing) via `NSWorkspace.activateFileViewerSelecting` (`SettingsView.swift:693-704`).

## 3. UserDefaults (domain `com.kslff.ember`, `UserDefaults.standard`)

Observed key set on the real machine (types from the plist): `NSNavPanelExpandedSizeForOpenMode` str, `NSOSPLastRootDirectory` data, `NSWindow Frame main` str, `ember.accent` str, `ember.calendarTitles` bool, `ember.deepseekModel` str, `ember.deferredProcessing` bool, `ember.exportFolder` str, `ember.language` str, `ember.launchAtLoginDefaulted` bool, `ember.liveOverlay` bool, `ember.notifyOnStart` bool, `ember.onboarded` bool, `ember.purgedDemo` bool, `ember.seededStarterTemplates.v1` bool, `ember.sidebarWidth` real, `ember.summaryModel` str, `ember.templatesLanguage` str, `ember.templatesVersion` int, `ember.tinyASRLanguage` str, `ember.update.lastAnnounced` str, `ember.update.lastCheck` **date**, `ember.whisperModel` str.

Full catalogue (all keys referenced by 1.7.1 code):

| Key | Type | Default when absent | Meaning | Written by / read by |
|---|---|---|---|---|
| `ember.onboarded` | Bool | false | Onboarding finished; gates AppShell vs Onboarding, What's New, launch update check | `@AppStorage` `EmberApp.swift:55`; `UpdaterService.swift:68` |
| `ember.language` | String `en|ru|zh` | first launch: `Locale.preferredLanguages.first` prefix `ru`→ru, `zh`→zh, else en — **written immediately** | UI language | `LocaleManager` `Localization.swift:50-69`; `AppLanguage.current` (`:39-41`, unknown→`en`) |
| `ember.theme` | String `light|dark|auto` | `auto` | Appearance | `ThemeManager` `AppTheme.swift:56-72`; `LiveOverlay.swift:200` |
| `ember.accent` | String `ember|emerald|blue|violet|pink|teal` | `ember` (unknown → ember) | Accent preset | `AppTheme.swift:41-48,77` |
| `ember.sidebarWidth` | Double | 266, clamped 220…460 on drag | Sidebar width | `@AppStorage` `AppShell.swift:15,19-20` |
| `ember.overlay.maxHeight` | Double | 260 | Live overlay feed max height (committed on mouse-up) | `@AppStorage` `LiveOverlay.swift:219` |
| `ember.summaryModel` | String | `SummaryCatalog.defaultId` = `qwen3:4b-2507` | Local summary model; `currentSummaryModelId()` falls back to default if not in catalog | `SettingsStore.swift:23,119,164-167` |
| `ember.whisperModel` | String | `TranscriptionCatalog.defaultId` = `openai_whisper-large-v3_turbo` | Transcription model id (any engine incl. `tinyasr-en-ru-uk`, gigaam ids) despite the name; invalid → default | `:24,120,169-172` |
| `ember.tinyASRLanguage` | String `interface|auto|en|ru|uk` | `interface` (invalid → interface) | TinyASR language; `interface` maps en/ru UI → code, zh UI → nil(auto) | `:25,121,174-181`, `TinyASRLanguage` `:4-17` |
| `ember.autoSummary` | Bool | true | Auto summary after transcription | `:26,122,191-193` |
| `ember.notifications` | Bool | true | Post local notifications | `:27,123,183-185` |
| `ember.notifyOnStart` | Bool | true | "Remind participants recording started" prompt | `:28,124,187-189` |
| `ember.exportFolder` | String path | `~/Documents/Ember` (also when stored "") | Markdown export root | `:29,125,231-240` |
| `ember.micDevice` | String CoreAudio UID | `""` = system default (`preferredMicUID()` → nil) | Preferred mic | `:30,126,222-225` |
| `ember.systemDevice` | String UID | `""` | Preferred system-audio device | `:31,127` |
| `ember.deferredProcessing` | Bool | false | Queue post-processing while recording | `:32,128,195-197` |
| `ember.summaryTemplate` | String | `standard` (also when "") | Default summary template id | `:33,129,216-219` |
| `ember.calendarTitles` | Bool | false | Calendar event titles | `:34,130,139-141` |
| `ember.deepseekModel` | String | `""` (= none) | DeepSeek model id from GET /models; **removed** when the key is deleted | `:35,131,153-162` |
| `ember.liveOverlay` | Bool | false | Live-context overlay | `:36,132,199-201` |
| `ember.liveOverlayModel` | String `auto|cloud|local` | `auto` (unknown → auto) | Overlay route | `:37,133,204-207` |
| `ember.liveOverlayLocalModel` | String | `qwen3:1.7b-dwq`; must be in `["qwen3:1.7b-dwq","qwen3:1.7b","qwen3:4b-2507","qwen3:4b"]` else default | Overlay local model | `:38,134-135,211-214`; `LiveContext.swift:27,34` |
| `ember.templatesLanguage` | String | nil | Language built-in templates were last seeded in | `BuiltinTemplates.swift:15,46,60` |
| `ember.templatesVersion` | Int | 0 | Built-in template content version; current **5** | `:17-18,47,61` |
| `ember.seededStarterTemplates.v1` | Bool | false | Built-ins seeded at least once (deleted built-ins stay deleted) | `:13,45,59` |
| `ember.purgedDemo` | Bool | false | One-time demo purge done | `AppModel.swift:117-118` |
| `ember.launchAtLoginDefaulted` | Bool | false | One-time `SMAppService.mainApp.register()` done | `AppModel.swift:125-127` |
| `ember.secret.deleted.<account>` | Bool | false | Tombstone after explicit secret delete (blocks keychain re-migration); removed on next `set` | `SecretStore.swift:43-45,78,88,139` |
| `ember.update.autoUpdate` | Bool | true | Auto download+stage updates | `UpdaterService.swift:25,38,253` |
| `ember.update.lastCheck` | **Date** (plist `<date>`) | nil | Time of last *successful* feed fetch; read with `object(forKey:) as? Date` | `:95,132,254` |
| `ember.update.pending.version` | String | nil | Version of the staged update | `:40-42,134,169,187,202,255` |
| `ember.update.pending.path` | String | nil | Path of staged `.app` (`<AS>/PendingUpdate/Ember.app`) | `:135,170,181,188,197,256` |
| `ember.update.lastAnnounced` | String version | nil | Last version whose What's New was shown/skipped | `:69-86,257` |
| `ember.update.notified` | String version | nil | Last version a "update available" notification was posted for | `:231-233` |
| `NSWindow Frame main` | String | — | AppKit autosave frame of SwiftUI `Window(id:"main")` | AppKit |
| `NSNavPanel…`, `NSOSPLastRootDirectory` | — | — | NSOpenPanel state | AppKit |

Bool keys use the pattern `(object(forKey:) as? Bool) ?? default` — so "absent" ≠ "false". Rust must distinguish missing vs false. Writes are immediate on every change (`didSet`).

**Type contract for Rust writes** (so a downgrade to Swift or mixed reads keep working): write through `NSUserDefaults`/`CFPreferences` (never edit the plist file directly — cfprefsd caches it), with Bool → `CFBoolean`, String → `CFString`, Double → `CFNumber(double)`, Int → `CFNumber(int)`, `ember.update.lastCheck` → `CFDate`. `NSUserDefaults.standardUserDefaults` only maps to `com.kslff.ember` when the process runs from a bundle whose `CFBundleIdentifier` is that; otherwise use `CFPreferencesCopyAppValue(key, "com.kslff.ember")` explicitly.

## 4. Secrets (`SecretStore.swift`)

- Location: `<AS>/Secrets/<account>`; dir created with `0700`, file chmod `0600` after an atomic write (`Data.write(options: .atomic)` = temp file + rename) (`:68-84, 98-107`).
- Accounts in use: only `deepseek-api-key` (`SettingsStore.swift:39`).
- Format: CryptoKit `AES.GCM.SealedBox.combined` = `nonce(12 B) ‖ ciphertext ‖ tag(16 B)`, AES-256-GCM, random nonce, no AAD. Plaintext = UTF-8 value.
- Key: `SHA256( UTF8( IOPlatformUUID + "com.kslff.ember.secret-store.v1" ) )` → 32-byte key (`:112-119`). `IOPlatformUUID` via `IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOPlatformExpertDevice"))` + `IORegistryEntryCreateCFProperty(entry, "IOPlatformUUID")` (uppercase hyphenated UUID string as returned by IOKit); on failure the literal `"ember-no-ioreg"` is used (`:121-131`). Rust: `io-kit-sys` / objc2-io-kit; `aes-gcm` + `sha2` crates reproduce it bit-exactly.
- `get(account)`: in-memory cache (incl. cached nil) → decrypt file → on any failure `migrateFromKeychain` (`:47-65`). `deepseekKey()` treats `""` as nil.
- `set`: encrypt, write, chmod; remove tombstone; `SecItemDelete` legacy item; update cache.
- `delete`: set tombstone `ember.secret.deleted.<account>=true`, `SecItemDelete`, cache nil, remove file. `SettingsStore.deleteDeepseekKey()` also removes `ember.deepseekModel`.
- **Legacy Keychain (builds ≤1.5.0)**: generic password, `kSecAttrService = "com.kslff.ember"`, `kSecAttrAccount = "deepseek-api-key"`. Migration (`:138-158`): skipped if tombstone set; at most one attempt per account per process; `SecItemCopyMatching` (ReturnData, MatchLimitOne); non-empty UTF-8 → `set()` (moves it to file + deletes the keychain item). May show one keychain prompt (ad-hoc cdhash partition list). Rationale for never using Keychain again: `SecretStore.swift:6-24`. On this machine the file already exists → migration path is dead here, but other users on ≤1.5.0 → 1.7.x upgrades might still have the keychain item.
- Copying the file to another Mac fails to decrypt (key derived from hardware UUID) → user re-enters the key.

## 5. OTA updater (identical engine in every native release 1.3.0 → 1.7.1)

`git diff v1.3.0 v1.7.1` on Updater/Update paths shows only: What's New (`notes(forVersion:)`, `lastAnnounced`) added in 1.5.1 (`c89dded`), background interval 6 h → 30 min, timer added to `.common` run-loop mode, and the cold-launch forced check. **Feed parsing, asset selection, checksum, staging and the swap script are byte-identical since 1.3.0.** So the compatibility contract (§8) is the same for every installed native version.

### 5.1 Feed
- `GET https://api.github.com/repos/kslive/ember/releases?per_page=20`, headers `Accept: application/vnd.github+json`, `User-Agent: Ember-Updater`, `URLSession.shared` (default timeouts 60 s request), unauthenticated (60 req/h/IP limit). Non-2xx → `UpdateError.badResponse` (`UpdateEngine.swift:12-23`).
- Decoding (`UpdateLogic.swift:67-90`), per release object (fields used: `tag_name`, `body?`, `prerelease`, `published_at?`, `assets[].{name, browser_download_url, size}`; `draft` ignored — drafts aren't visible anonymously):
  1. `zip` = **first** asset whose lowercased name ends with `.zip`; none → release dropped.
  2. `shaAsset` = **first** asset whose lowercased name ends with `.sha256`.
  3. `shaFromNotes` = `sha256(fromNotes: body)`.
  4. Neither sidecar nor notes hash → release dropped.
  5. `version` = `tag_name` minus one leading `v`/`V`.
- Real feed shape (2026-12-11): tags `vX.Y.Z`, `prerelease=false`, release name `Ember X.Y.Z`; assets `Ember-X.Y.Z.zip`, `Ember-X.Y.Z.zip.sha256` (65 B: 64 lowercase hex + `\n`), `Ember_X.Y.Z_aarch64.dmg`; 1.7.x also `ember-tinyasr-macos-arm64` and `tinyasr-cli-source.tar.gz`. v1.2.x assets: `Ember.app.tar.gz`, `.sig`, `latest.json`, dmg. Body = trilingual markdown (`## 🇬🇧 English — Ember X`, `## 🇷🇺 Русский — …`, `## 🇨🇳 中文 — …`), then `---`, then `SHA256: <hex>` (1.3.x used `SHA256 (Ember-1.3.x.zip): \`hex\``; 1.3.0 `SHA-256 \`Ember-1.3.0.zip\`: \`hex\``).

### 5.2 SHA parsing (`UpdateLogic.swift:53-64`)
1. Regex (case-insensitive) `sha-?256[^a-fA-F0-9\n]{0,8}([a-fA-F0-9]{64})(?![a-fA-F0-9])` → group 1 lowercased.
2. Else first match of `(?<![a-fA-F0-9])[a-fA-F0-9]{64}(?![a-fA-F0-9])` lowercased.
3. Else nil. (65+ hex run → nil, never truncated.) Note: the `SHA256 (Ember-…zip):` form fails rule 1 (`E` is hex / >8 chars) and is caught by rule 2. Rust `regex` lacks look-around → use `fancy-regex` or a manual boundary scan.

### 5.3 Version compare (`UpdateLogic.swift:6-48`)
- `core(s)`: trim spaces; drop one leading `v`/`V`; cut at first `-` (prerelease suffix ignored entirely); split on `.`; each part → `Int(part.filter(isNumber))` else 0. Compare component-wise, missing = 0. `1.5.0-beta.1 == 1.5.0`; `1.10.0 > 1.9.0`; `v2.0 > 1.9.9`.
- `isParseableVersion`: base (after v-strip, before `-`) contains a digit.
- `pickUpdate`: channel `.stable` (the only one ever used — `UpdaterService.swift:131`) drops `prerelease == true`; drops unparseable; keeps strictly newer than `currentVersion`; returns max by compare (ties → first max found by Swift `max`).
- `currentVersion` = `Bundle.main.infoDictionary["CFBundleShortVersionString"]`, fallback `"1.3.0"`.

### 5.4 Download + verify (`UpdateEngine.swift:40-70`)
1. If sidecar URL: GET (UA `Ember-Updater`), non-2xx → badResponse; `expected = sha256(fromNotes: text)`. If nil → `expected = shaFromNotes`. Still nil → `missingChecksum`. **Sidecar wins over notes.**
2. `URLSessionDownloadTask` on `browser_download_url` (follows 302 to objects.githubusercontent), progress callback `(totalBytesWritten, totalBytesExpectedToWrite)`; finished file moved to `$TMPDIR/ember-update-<UUID>.zip`.
3. SHA-256 of the whole file (read into memory), lowercase hex, compare to `expected.lowercased()`; mismatch → `checksumMismatch`.
4. Cancellation: task cancel → download task cancel + session invalidate.

### 5.5 Stage (`UpdateEngine.swift:74-87`)
`rm -rf <AS>/PendingUpdate`; mkdir; `/usr/bin/ditto -x -k <zip> <AS>/PendingUpdate` (non-zero → `installFailed("unzip: …")`); app = first entry of `contentsOfDirectory` with extension `app` (none → `noAppInArchive`); `/usr/bin/xattr -dr com.apple.quarantine <app>` (result ignored). Then `pending.version = release.version`, `pending.path = <app path>`, phase `.readyToInstall`.

### 5.6 Apply (quit-time swap) — `UpdateEngine.applyOnQuit` (`:91-121`)
Spawned via `Process` `/bin/sh -c <script>` (child survives parent exit; not `setsid`), script with `DST` = real running bundle path, `SRC` = staged app, `PID` = app pid:
```sh
DST="<dst>"; NEW="$DST.new"; BAK="$DST.bak"
while kill -0 <pid> 2>/dev/null; do sleep 0.2; done
sleep 0.3
rm -rf "$NEW" "$BAK"
if /usr/bin/ditto "<src>" "$NEW"; then
    /usr/bin/xattr -dr com.apple.quarantine "$NEW" 2>/dev/null
    trap 'if [ ! -d "$DST" ] && [ -d "$BAK" ]; then mv "$BAK" "$DST"; fi' EXIT INT TERM HUP
    if [ -d "$DST" ]; then mv "$DST" "$BAK" || exit 1; fi
    if mv "$NEW" "$DST"; then
        trap - EXIT INT TERM HUP
        rm -rf "$BAK"
        /usr/bin/open "$DST"          # only when relaunch == true
    else
        rm -rf "$DST"; [ -d "$BAK" ] && mv "$BAK" "$DST"
        trap - EXIT INT TERM HUP
    fi
else
    rm -rf "$NEW"
fi
rm -rf "<AS>/PendingUpdate"
```
- `installDestination()` = `Bundle.main.bundleURL.resolvingSymlinksInPath().path`; nil (refuse) if it starts with `/private/var/folders/` or contains `/AppTranslocation/` (`UpdaterService.swift:208-212`) → `update.err.translocated`.
- Requires write access to the bundle's parent (admin user for `/Applications`); failure → old app kept (rollback via `.bak`), no UI feedback (helper is fire-and-forget). Staging dir removed regardless.
- Relaunch = `/usr/bin/open <DST>` (LaunchServices). No codesign verification of the new bundle.
- `selfHeal()` at every launch (`:217-227`): if own bundle exists → delete `<bundle>.bak` and `<bundle>.new`; else if `.bak` exists → move it back.

### 5.7 State machine (`UpdaterService`)
Phases: `idle | checking | upToDate(Date) | available(Release) | downloading(Double 0…1) | readyToInstall(Release) | installing | failed(String)` (`UpdateModels.swift:46-55`).

Init (`UpdaterService.swift:37-62`), runs at app start (`@StateObject` in `EmberApp`):
1. `autoUpdate` ← key (default true). If `lastCheck` exists → `phase = .upToDate(lastCheck)`.
2. If `pending.version == currentVersion` → remove both pending keys (update applied).
3. `selfHeal()`.
4. Observe `NSApplication.didBecomeActiveNotification` → `checkInBackground()`.
5. Repeating `Timer` 1800 s added to main run loop `.common` → `checkInBackground()`.
6. After 1.5 s → `check(silent: true)` (cold launch, **bypasses throttle**, even before onboarding).
7. `maybeLoadWhatsNew()` (§5.8).
Also `EmberApp` window `.task { if onboarded { checkInBackground() } }`.

`checkInBackground()`: only if `lastCheck == nil || now − lastCheck ≥ 1800 s`.
`checkNow()` (Settings button): `check(silent:false)`.
`check(silent)`: ignore if phase is `downloading`/`installing`; cancel current task; if `!silent` → `.checking`. Fetch → on success write `lastCheck = now`; no update → `.upToDate(now)`; update found and `pending.version == release.version` and `pending.path` exists → `.readyToInstall` (reuse staged); else if `silent && autoUpdate` → `downloadAndInstall`; else `.available(release)` and, if silent, `notifyAvailable(version)` (once per version via `ember.update.notified`; `UNMutableNotificationContent` title `Ember`, body `update.notify` with `{v}`, default sound, identifier random UUID, immediate trigger). Errors: cancellation ignored; silent → phase unchanged; manual → `.failed(localized)`.
`downloadAndInstall`: cancel task, `.downloading(0)`, stream progress → `.downloading(fraction)` (fraction = received/total clamped, 0 if total ≤ 0), `.installing` while staging, then pending keys + `.readyToInstall`. Errors (also in silent auto mode) → `.failed(msg)`.
`update()` (banner/Settings "Download"): only in `.available`.
`restart()`: `prepareForRestart()` — path = staged or `pending.path`; dest nil → `.failed(update.err.translocated)`; remove pending keys; `applyOnQuit(relaunch:true)`; then `NSApplication.terminate`.
`applyPendingOnQuit()` (static, from `applicationWillTerminate`, `EmberApp.swift:34-37`): if `pending.path` exists and dest OK → `applyOnQuit(relaunch:false)` and remove pending keys (update lands on next manual launch).
Error → string key: checksumMismatch `update.err.checksum`, missingChecksum `update.err.missingChecksum`, noAppInArchive `update.err.noApp`, installFailed `update.err.install`, anything else `update.err.network` (`:241-250`).

### 5.8 What's New (`UpdaterService.swift:67-88`, `ReleaseNotes.swift`, `WhatsNewView.swift`)
- If `ember.onboarded` false → set `lastAnnounced = currentVersion`, stop (fresh installs never announce).
- If `lastAnnounced == currentVersion` → stop.
- `GET https://api.github.com/repos/kslive/ember/releases/tags/v<currentVersion>` (same headers). 404 → nil; other non-2xx → throw. Body nil/blank → mark announced. Network error → not marked (retry next launch). Else publish `whatsNew(version, body)`.
- `dismissWhatsNew()` (button `whatsnew.ok` or backdrop tap) → `lastAnnounced = currentVersion`.
- Text: `ReleaseNotes.localizedSection(body, language: UI language)`: `stripFooter` drops everything from the **last** line equal to `---` (trimmed), trims. Then scan lines: a `## ` line containing a marker of the wanted language (`en: 🇬🇧|English`, `ru: 🇷🇺|Русск`, `zh: 🇨🇳|中文`) starts collecting (heading itself skipped); another `## ` line containing any marker ends it; result trimmed; empty → whole stripped body.
- UI: dim `black 0.5` full-window (tap = close); card width 560, `surface2`, radius 14, shadow black .35 r70 y30; header padding 24: icon `.sparkle` 19pt in 40×40 `accentWeak` r11, title `whatsnew.title` (`{v}`) semibold 17 tracking −0.2; notes padded h24 b20 inside `ViewThatFits` max height 380 (scroll w/o indicators); 1pt border divider; footer right-aligned primary button height 38, padding h24 v14. Mini markdown: `### ` semibold 13.5 top 5; `## ` semibold 14.5 top 7; `- `/`* ` → `—` (accentText) + text regular 13.5 text2 lineSpacing 3, HStack spacing 10; blank → 3pt spacer; other → regular 13.5 text2; inline markdown via `AttributedString(markdown:, .inlineOnlyPreservingWhitespace)`; VStack spacing 7. Transition opacity+scale 0.97 (`AppShell.swift:46-52`).

### 5.9 UI triggers
- Home header update pill (`AppShell.swift:118-133`): `.available` → `update.available {v}` (tap = download); `.downloading(p)` → `update.downloading {p}` (Int(p*100)); `.installing` → `update.downloading` with `100`; `.readyToInstall` → `update.readyToInstall {v}` (tap = restart); else hidden.
- Settings → Updates (`SettingsView.swift:472-516`): title per phase (`update.checking`, `update.available`, `update.downloading`, `update.readyToInstall`, failed message, idle/upToDate → `settings.upToDate`), subtitle `settings.version` + app version (mono 12); action: available → primary `update.download`; ready → primary `update.restart`; checking/downloading/installing → small spinner; else secondary `settings.checkUpdates`; toggle row `settings.autoUpdate` bound to `ember.update.autoUpdate`.
- Notifications are presented even when frontmost (`willPresent` → `[.banner,.sound,.list]`, `EmberApp.swift:39-43`).

## 6. Historical Tauri 1.2 → native 1.3 bridge

- Tauri ≤1.2.1 (same bundle id `com.kslff.ember`, product `Ember`) used `tauri-plugin-updater` v2 (`frontend/src-tauri/Cargo.toml:155` at `v1.2.1`) with endpoint `https://github.com/kslive/ember/releases/latest/download/latest.json` and minisign pubkey id `768B8FDF9AF51758` (`tauri.conf.json`). Client: `check()` every 24 h + at start (`useUpdater.ts`), `download_and_install` (extracts `Ember.app.tar.gz` over the running bundle — [INFERENCE] plugin standard behavior), then `xattr -dr com.apple.quarantine <bundle>` and `app.restart()` (`src-tauri/src/updater.rs`). latest.json shape: `{version, notes, pub_date, platforms: {"darwin-aarch64": {url, signature}}}`.
- Plan in `scripts/package.sh:64-95`: for a native release, also produce `Ember.app.tar.gz` (tar czf of `Ember.app`), sign with `tauri signer sign --private-key-path ~/.ember-updater-private.key`, write `latest.json` pointing to `…/download/v<ver>/Ember.app.tar.gz`. In 1.3.0 this step was mandatory (fail hard); since 1.3.1 (`502b3cf`) optional/skipped when the CLI or key is missing.
- **Reality**: no native release (1.3.0…1.7.1) carries `latest.json`/`tar.gz` (feed check). `releases/latest/download/latest.json` → 302 → 404 today, so Tauri 1.2.x installs are stranded (they show no update). 1.3.0 notes told 1.2 users to install the DMG manually. Native never migrated Tauri data (`~/Library/Application Support/com.kslff.ember/meeting_minutes.sqlite`). The minisign key file is **not present** on this machine and no `tauri` CLI is installed.
- If the Rust port ever wants to rescue 1.2.x users it must attach `latest.json` + signed `Ember.app.tar.gz` to the release marked "latest" — requires that private key (owner decision). Out of scope otherwise.

## 7. Packaging (`scripts/package.sh`) and bundle facts

Steps: tuist install → `patch-sherpa-onnx.sh` (delete onnxruntime `module.modulemap` duplicate) → tuist generate → `xcodebuild -scheme Ember -configuration Release -derivedDataPath /tmp/ember-release-dd` → copy to `native/dist/Ember.app` → copy `Cmlx.framework/Versions/A/Resources/default.metallib` → `mlx.metallib` → sign: `codesign --force --deep --sign "Ember Signing"` if that identity exists, else `codesign --force --deep --sign -` → `xattr -cr` → `ditto -c -k --sequesterRsrc --keepParent Ember.app Ember-<v>.zip` → `shasum -a 256 | awk '{print $1}' > Ember-<v>.zip.sha256` → optional Tauri bridge → DMG `hdiutil create -volname "Ember <v>" -srcfolder <stage with Ember.app + /Applications symlink> -format UDZO Ember_<v>_aarch64.dmg` → prints `gh release create v<v> -R kslive/ember -t "Ember <v>" <zip> <zip.sha256> [bridge] <dmg> -n "Ember <v>. SHA256: <sha>"` (notes are then replaced by the hand-written trilingual body).

Installed 1.7.1 bundle (observed): `Contents/{Info.plist, PkgInfo, MacOS/Ember, Frameworks/*.framework (Cmlx, GRDB, GRDBSQLite, Generation, Hub, Jinja, MLX, MLXLLM, MLXLMCommon, MLXNN, MLXOptimizers, Models, TensorUtils, Tokenizers, WhisperKit), Resources/{AppIcon.icns, Assets.car, Ember_DesignSystem.bundle, Ember_MeetingsFeature.bundle}, _CodeSignature}`, 149 MB, executable **universal (x86_64 + arm64)**, `Signature=adhoc`, flags `0x2(adhoc)` → **no hardened runtime and no embedded entitlements** (the `--deep --sign -` re-sign drops them; `Ember.entitlements` only applies to Xcode builds). Designated requirement = `cdhash H"…"` → TCC grants are per-build. `Ember Signing` identity is not present on this machine (0 valid identities).

Info.plist (built values): `CFBundleIdentifier com.kslff.ember`, `CFBundleExecutable Ember`, `CFBundleName Ember`, `CFBundleDisplayName Ember`, `CFBundlePackageType APPL`, `CFBundleShortVersionString 1.7.1`, `CFBundleVersion 18` (build numbers: 1.3.0=1, 1.3.4=5, 1.4.0=6, 1.5.0=10, 1.6.0=14, 1.7.0=17, 1.7.1=18), `CFBundleDevelopmentRegion en`, `CFBundleIconFile/IconName AppIcon`, `LSMinimumSystemVersion 14.4`, `LSApplicationCategoryType public.app-category.productivity`, `NSHighResolutionCapable true`, `NSPrincipalClass NSApplication`, `NSHumanReadableCopyright "Ember — privacy-first local AI meeting assistant."`, usage strings: `NSMicrophoneUsageDescription` "Ember needs access to your microphone to record meeting audio.", `NSAudioCaptureUsageDescription` "Ember needs to capture system audio to record what the other participants say.", `NSCalendarsUsageDescription` + `NSCalendarsFullAccessUsageDescription` "Ember reads your calendar only at recording start, to name the meeting after the event happening at that time." No `LSUIElement` (Dock app + MenuBarExtra), no `CFBundleURLTypes`, no `LSMultipleInstancesProhibited`.
Entitlements file (dev builds): sandbox false, `device.audio-input`, `device.microphone`, `cs.disable-library-validation`, `cs.allow-jit`, `network.client`, `personal-information.calendars`. Project: `CODE_SIGN_IDENTITY "-"`, `ENABLE_HARDENED_RUNTIME YES`, deployment 14.4 (`Project.swift:5-16`).

## 8. (A) OTA compatibility contract — what a Rust-built release MUST satisfy

Goal: every installed native Ember 1.3.0…1.7.1 auto-updates to the Rust build, keeps all data/settings/models, and the Rust build keeps receiving updates.

**Release object (GitHub `kslive/ember`)**
1. Tag `v<MAJOR.MINOR.PATCH>` strictly greater than 1.7.1 by §5.3 numeric compare (e.g. `v2.0.0`; never rely on a `-suffix` to order — it is ignored). `prerelease: false`, published (not draft). Must be within the newest 20 releases.
2. Exactly one asset ending in `.zip` (case-insensitive) — the app zip — or at minimum the app zip must be the **first** `.zip` in the asset list (upload it first). Never attach other `*.zip` (e.g. model/tool archives) — old clients would pick them. Same for `.sha256`: the first `*.sha256` asset must be the app zip's checksum. Recommended names unchanged: `Ember-<v>.zip`, `Ember-<v>.zip.sha256` (content: 64 lowercase hex + `\n`).
3. Also put `SHA256: <hex>` after a final `---` line in the body (fallback + footer stripping for What's New). Body trilingual with `## 🇬🇧 English — …`, `## 🇷🇺 Русский — …`, `## 🇨🇳 中文 — …` headings for What's New.
4. Do not delete/rename the v1.7.1 asset `ember-tinyasr-macos-arm64` (hard-coded download URL in 1.7.x `TinyASR.swift:20`).

**Zip layout**
5. Created with `ditto -c -k --sequesterRsrc --keepParent Ember.app` (or any zip that `ditto -x -k` extracts) yielding a single top-level `Ember.app` (no other `.app` at the top level). Old clients copy it to the *current* bundle path (whatever its name), then `open` it.

**Bundle**
6. `CFBundleIdentifier = com.kslff.ember` (UserDefaults domain, TCC, login item, notifications, caches all key off it). `CFBundleExecutable` may differ technically, but keep `Ember` (process name, Activity Monitor, call-detect logs). `CFBundleName/DisplayName = Ember`.
7. `CFBundleShortVersionString` = the tag version exactly (else: the old `pending.version == currentVersion` cleanup fails, and the Rust app would re-offer/re-install the same release forever). `CFBundleVersion` > 18, monotonically increasing.
8. `LSMinimumSystemVersion ≤ 14.4` (or users on 14.4–x get an unlaunchable app after the swap — no rollback happens once the swap succeeded). Keep the four usage-description keys (TCC aborts the process on mic/calendar/system-audio access without them).
9. Architecture: must contain arm64. Installed builds are universal; an arm64-only Rust build will not launch on an Intel Mac that somehow runs 1.3+ (MLX made Intel unusable anyway — accept, but note).
10. Must be validly signed (arm64 requires at least ad-hoc) with a sealed bundle — the old helper does `ditto` + `open` with no repair. Strip all xattrs before zipping (`xattr -cr`). Gatekeeper: quarantine is stripped by the old client, so ad-hoc is fine. If signed with hardened runtime, include the entitlements needed (audio-input, calendars, allow-jit / disable-library-validation for MLX/ONNX dylibs); simplest compatible choice: same as today (ad-hoc, no runtime).
11. TCC: with an ad-hoc signature the DR is the cdhash → mic / calendar / system-audio (`kTCCServiceAudioCapture`) / notifications prompts re-appear after the update exactly as with every Swift update today. A stable self-signed identity ("Ember Signing") would make grants survive future updates (but the first switch still re-prompts). Rust app must handle "permission previously granted but now notDetermined" (calendar re-request at launch exists: `AppModel.swift:129-134`).
12. The new bundle must not depend on files outside the bundle being at fixed paths (e.g. `mlx.metallib` must ship inside it).

**Data/settings (the Rust app on first launch over Swift data)**
13. Open the same `<AS>/ember.sqlite`; respect `grdb_migrations`; add new migrations only as new identifiers appended after `v5-meeting-template`; never rename/drop columns; new columns nullable or with defaults (a manual downgrade to Swift does `UPDATE … SET <its columns>`/`INSERT (<its columns>)`). Keep REAL unix timestamps, uppercase UUID strings, JSON encodings of §2.3, and keep journal mode DELETE (switching to WAL is safe for Swift readers but leaves `-wal/-shm` files — avoid unless needed).
14. Read every key of §3 with identical defaults and fallback rules; write with identical types (Date for `lastCheck`!). Respect one-shot flags (`ember.launchAtLoginDefaulted`, `ember.purgedDemo`, `ember.seededStarterTemplates.v1`, template language/version) so the Rust app doesn't re-register login items, re-seed deleted templates, etc. Keep `templatesVersion` semantics (bump only when built-in text changes; Rust build with the same texts keeps 5).
15. Secrets: decrypt `<AS>/Secrets/deepseek-api-key` with §4 exactly; keep the keychain migration path for users jumping from ≤1.5.0 (service `com.kslff.ember`, account `deepseek-api-key`) and the tombstone semantics.
16. Models: keep all model paths of §1 byte-for-byte (`<AS>/models/{gigaam,tinyasr,argmaxinc/whisperkit-coreml}/…`, `~/Library/Caches/models/<repo>`); TinyASR "installed" detection must still accept the files 1.7.1 placed (same size constants or a migration that re-verifies by hash rather than forcing a re-download).
17. Updater state hand-off: on first launch clear `pending.*` if `pending.version == current`; run `selfHeal` (`.bak`/`.new`); honor a `pending.path` left by Swift only if it points to an existing bundle; handle What's New for the new version (onboarded=true, `lastAnnounced` ≠ current → fetch tag notes; first 2.x after 1.x → the built-in 2.0 showcase instead, no fetch — `UpdateLogic::whats_new_plan`).
18. Login item: `SMAppService.mainApp` status carries over (BTM entry keyed by bundle id/path) — do not register again unless `ember.launchAtLoginDefaulted` is absent.

**Rust updater must keep the chain alive**
19. Implement §5 verbatim: same feed URL, selection, checksum rules, staging dir `<AS>/PendingUpdate`, quit-time detached `/bin/sh` swap script with `.new/.bak` + rollback + `open`, translocation refusal, cold-launch check after 1.5 s, 30-min throttle/timer, didBecomeActive check, pending/lastCheck/notified/lastAnnounced keys. Future releases then must satisfy this same contract. Spawn the helper so it survives app exit (`std::process::Command` with `/bin/sh -c`; consider `setsid`/`process_group(0)` so a terminal Ctrl-C doesn't kill it — harmless deviation).
20. `applicationWillTerminate` equivalent must run `applyPendingOnQuit` and `purgeRecordings` (NSApplicationDelegate `applicationWillTerminate:` via objc2, after the quit drain in `applicationShouldTerminate:` returning `NSTerminateLater`).

## 9. (B) Side-by-side isolation (installed Ember + dev Rust build on the same Mac)

| Resource | Collision if shared | Dev flavor MUST |
|---|---|---|
| Bundle id `com.kslff.ember` | LaunchServices treats both as one app (`open` may activate the running installed one); TCC, notifications, login item, caches, WebKit data, cfprefs domain all merge | Use `com.kslff.ember.dev` (CFBundleName e.g. `Ember Dev`, distinct icon badge). Never run the dev binary unbundled (UNUserNotificationCenter / SMAppService / TCC need a bundle). |
| UserDefaults domain | All `ember.*` keys (onboarded, models, launchAtLoginDefaulted, update.*) | Automatically separate with the dev bundle id; when reading via `CFPreferences` don't hard-code `com.kslff.ember` — use the running bundle id. |
| `<AS>` = `~/Library/Application Support/Ember` (DB, Secrets, Templates, models, live.log, PendingUpdate) | Two processes on one SQLite (DELETE journal, busy=immediate error → silently dropped writes); template seeding rewrites real templates; `live.log` truncation; secrets readable (same device key) | Root data dir derived from flavor: `~/Library/Application Support/Ember Dev` (or env override `EMBER_DATA_DIR`). For realistic data, copy (not link) `ember.sqlite` into the dev dir. |
| Models (`<AS>/models/…`, `~/Library/Caches/models/<repo>` — **not app-namespaced**) | Dev "delete model" / failed download cleanup (`removeItem(mlxModelDir)`) would destroy the user's GBs | Dev uses its own model roots (`~/Library/Caches/Ember Dev/models/…`); to avoid re-downloading, copy models into the dev root (copying is allowed), never symlink to the real dirs with write access. |
| `~/Library/Caches/Ember/rec` + legacy `<AS>/recordings` | `purgeRecordings()` on launch/quit deletes **all** files → a dev launch would wipe the installed app's in-flight recording audio (and vice versa) | Dev uses `~/Library/Caches/Ember Dev/rec` and must not purge the legacy `Ember/recordings` path. |
| Export folder (default `~/Documents/Ember`, user's custom path in real defaults) | Same `<date>/<title>.md` names → overwrite real exports; live editor file watch cross-talk | Dev default `~/Documents/Ember Dev` (dev defaults domain starts empty anyway). |
| Keychain item `com.kslff.ember`/`deepseek-api-key` | Dev `set`/`delete` calls `SecItemDelete` on the real service; migration read prompts | Dev secret service/salt `com.kslff.ember.dev` (and dev Secrets dir). Never touch the real item. |
| Secret key derivation (IOPlatformUUID + salt) | Same key → dev could decrypt real secrets if pointed at them | Different salt `com.kslff.ember.dev.secret-store.v1` + separate dir. |
| Launch at login (`SMAppService.mainApp`) | Dev's first launch (`launchAtLoginDefaulted` absent) registers itself → dev build autostarts at login | Dev: skip the one-time default registration (flag compiled out). |
| Updater | Dev version < 1.7.1 → would download v1.7.1 Swift zip and **replace the dev bundle**; also hits What's New and rate limit | Dev: updater disabled by default (or feed overridable to a local/fake server for testing); never swap any bundle outside the dev path; translocation guard stays. |
| Notifications (`UNUserNotificationCenter`) | Attributed to whichever bundle id; duplicate "Ember" banners | Separate by bundle id; title "Ember Dev" optional. |
| **Call-detect auto-record** | Installed Ember polls CoreAudio `kAudioHardwarePropertyProcessObjectList` / `kAudioProcessPropertyIsRunningInput` and ignores only its own pid and processes whose bundle id == `com.kslff.ember` (`CallDetectService.swift:127-176`). A dev build with another bundle id that captures the mic (or possibly uses a process tap) for >3 s is a "call" → the **installed Ember auto-records into the user's real DB** (kept if ≥25 s, `AppModel.swift:475`). There is no setting to disable auto-record. Symmetrically the dev build would auto-record the installed app. | Dev: ignore pids whose bundle id starts with `com.kslff.ember` and default auto-record OFF (dev-only toggle). Unavoidable on the installed side: keep dev mic tests < 25 s or accept phantom meetings appear in the real app (coordinate with the user; never delete them from the real DB yourself). |
| Menu bar extra, Dock icon | Two identical waveform icons | Dev icon/badge. |
| Window autosave `NSWindow Frame main` | Separate per domain automatically | — |
| URL schemes / ports / sockets / single-instance locks | None registered by Ember (outbound `sage://open?path=&root=` only; Sage bundle `com.sage.app`) | Nothing to isolate; both may open Sage — harmless. |
| Unified log subsystem `com.kslff.ember` | Mixed logs | Dev subsystem `com.kslff.ember.dev`. |
| URLSession/WebKit caches (`~/Library/Caches/<bundleid>`, `HTTPStorages`, `WebKit`) | — | Separate by bundle id automatically. |
| TinyASR helper process / temp dirs | Unique UUID temp dirs; exec lives in model dir | Follows the dev model root. |
| `/Applications/Ember.app` | Dev must never be installed there or swap it | Dev bundle lives in the build dir / `~/Applications/Ember Dev.app`. |

Recommended mechanism: one compile-time `Flavor { Prod, Dev }` providing `bundle_id`, `data_dir_name` ("Ember" / "Ember Dev"), caches subdir, secret salt/service, log subsystem, updater enabled, launch-at-login default, call-detect default — every path/identifier in §1/§3/§4 is derived from it; prod values are exactly the 1.7.1 constants.

## 10. Port risks / hard parts
1. **cfprefs type fidelity**: wrong CF types (e.g. Double instead of Date for `lastCheck`, String "true" for bools) silently change behavior (`as? Date` → nil → check-throttle disabled). Missing-vs-false must be preserved.
2. **GRDB behavior emulation** (migration table, per-migration transactions, `save` = update-else-insert) with rusqlite; keep DELETE journal; all errors currently swallowed — decide whether Rust surfaces them (behavioral 1:1 says swallow, plus the degraded fallback chain + toast).
3. **JSON column compatibility** (`\/` escaping tolerated; `SummaryTask.id` required).
4. **Secret decryption** must be bit-exact (CryptoKit combined format, SHA-256 of UUID+salt, IOKit UUID string form).
5. **Updater regexes** need look-around (fancy-regex) — subtle differences change which hash is picked.
6. **Detached swap helper** must survive app exit and run after the Rust app fully exits (quit drain). Rust process must actually exit (no lingering threads keeping the pid alive, otherwise the helper waits forever).
7. **Signing**: the first Rust release re-prompts all TCC permissions (same as every Swift update) — and if the Rust bundle layout breaks the seal (e.g. modifying files after `codesign`), `open` fails after the swap with no rollback. Validate with `codesign --verify --deep --strict` before zipping.
8. **Release hygiene**: any extra `.zip`/`.sha256` asset or a prerelease mis-flag breaks/strands every installed client; that's unrecoverable for users who can't update.
9. **Auto-record cross-trigger** between installed and dev builds can write phantom meetings into the user's real DB.
10. Download is fully buffered for hashing (40 MB) — fine; Rust should stream-hash.
11. The OTA swap needs write access to the bundle's parent dir; non-admin users silently never update (existing behavior).

## 11. Open questions
1. Should the Rust app keep the universal-binary property (x86_64 slice) or ship arm64-only? (MLX requires Apple Silicon; recommend arm64-only, owner to confirm.)
2. Is a stable signing identity ("Ember Signing") going to be used for Rust releases? It's referenced in `package.sh` but absent here; 1.7.1 shipped ad-hoc.
3. Rescue Tauri 1.2.x users? Requires the minisign private key (`~/.ember-updater-private.key`, not on this machine).
4. Should Rust clean up the leaked `$TMPDIR/ember-update-*.zip` (harmless improvement) or stay 1:1?
5. Should the stale `segment.speaker` / `meeting.participants` / `meeting.folderPath` / `summary.tldr|decisions|tasks` columns be kept written as today (yes for downgrade safety) — confirm no future use.
6. Orphan segment rows (3 observed) — leave as is (1:1) or clean in a migration?

## 12. Behavioral test checklist
Persistence
- [ ] Fresh install: `<AS>` and `ember.sqlite` created; `grdb_migrations` has the 5 ids in order; schema text identical to §2.2.
- [ ] Open a copy of the real 1.7.1 DB: no migration runs, all meetings listed newest-first, transcripts ordered by `idx`, sources mapped (`mic/system/unknown`), summaries render from `markdown`.
- [ ] DB unwritable/locked path → temp-file fallback + `toast.persistenceDegraded`.
- [ ] rename bumps `updatedAt`; set template does not; delete removes meeting+segments+summary; saveTranscript replaces all segments; saveSummary upserts; `editedAt` round-trips.
- [ ] Rust-written rows are readable by Swift 1.7.1 (open a Rust-modified copy with the Swift test target or GRDB): JSON columns decode, `speaker` = 0.
- [ ] `demo-%` purge happens once (flag set), never again.
Settings
- [ ] Each key of §3: absent → default; stored → value; invalid → documented fallback; writes immediately with the right CF type (`defaults read-type`).
- [ ] Language first-run resolution from system locale and persisted immediately.
- [ ] `deleteDeepseekKey` removes `ember.deepseekModel`.
Secrets
- [ ] Decrypt a file produced by Swift (on the same Mac, in a scratch copy) → same plaintext; Rust-encrypted file decrypts in Swift.
- [ ] set → file 0600, dir 0700, tombstone removed, legacy keychain item deleted; delete → tombstone, file removed; keychain item present + no file + no tombstone → migrated once per launch; tombstone blocks migration.
OTA
- [ ] Version compare/parseable/pick tests from `UpdateLogicTests.swift` all pass (incl. `1.5.0-beta.1 == 1.5.0`, garbage tag ignored, prerelease ignored on stable).
- [ ] SHA parsing: labelled, bare sidecar `hex\n`, 65-hex rejected, `SHA256 (Ember-x.zip): \`hex\`` found.
- [ ] Release without zip or without any hash is skipped; sidecar preferred over notes.
- [ ] Cold launch → check after 1.5 s even if lastCheck is recent; focus → throttled 30 min; timer every 30 min.
- [ ] Auto-update ON: silent download → banner shows `Downloading… N%` → `Version X is ready` → tap = restart → app quits, swap, relaunch new version, pending keys cleared, `.bak/.new` gone, PendingUpdate removed.
- [ ] Auto-update OFF: banner `Version X is available`, one notification per version; "Download" → progress → ready.
- [ ] Quit with staged update → swapped on quit, not relaunched; next launch is new version.
- [ ] Checksum mismatch → `update.err.checksum`; missing → `update.err.missingChecksum`; bad zip → `update.err.noApp`/`update.err.install`; offline manual check → `update.err.network`; offline silent → no change.
- [ ] Translocated app → `update.err.translocated` on restart.
- [ ] Interrupted swap (bundle missing, `.bak` present) → selfHeal restores on next launch.
- [ ] End-to-end compat: install Swift 1.3.0 and 1.7.1 copies in a scratch location (not /Applications, not the real data — under a separate user account or VM), point them at a test release built from Rust → both update, relaunch into Rust, keep data, then Rust updates to a later test release.
What's New
- [ ] Fresh (not onboarded) → never shown, lastAnnounced set. Updated → shown once with the UI-language section, footer stripped; dismiss via button/backdrop persists; offline → shown next launch; 404/empty body → marked, not shown; non-trilingual body → whole stripped body.
Isolation
- [ ] Dev build runs alongside installed Ember: separate defaults domain, data dir, caches, models, export folder, keychain service; no login-item registration; updater off; no deletion in `~/Library/Caches/Ember/rec`; dev call-detect ignores `com.kslff.ember*`.

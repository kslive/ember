# Ember Rust port — architecture & agent contract

Read with `PLAN.md` (decisions, Russian) and the specs in `docs/rust-port/specs/` + research in `docs/rust-port/research/`.
Source of truth for behavior/visuals: Swift Ember 1.7.1 in `native/` (branch `rust-port` == `release/1.7.1`).

## 1. Ground rules for every agent

- **Parity first.** Port behavior and visuals 1:1, including the quirks listed in `PLAN.md` §9. Do not "fix" or simplify Swift behavior; if something looks wrong, port it and note it in your crate's `PORTING_NOTES.md`.
- **Mirror the Swift module.** Each crate ports specific Swift files (table §3). Keep Swift type/method names (snake_case), constants, ordering, thresholds, strings, file formats. Cite the Swift `file:line` in doc comments for non-obvious logic.
- **Extract text mechanically.** Localization tables, built-in templates, prompts, the editor bundle: generate from the Swift/resource sources with a script checked in next to the output (`gen/`), never retype.
- **Port the Swift tests** that cover your files into Rust `#[test]`s with the same cases and expectations.
- **Edit only your own crate(s)** plus files explicitly assigned to you. Need something from another crate? Message its owner (`write agent://<Name>`); until it lands, code against the contract here.
- **No git state changes**: no commit/checkout/reset/stash/clean/rebase. The orchestrator commits.
- **Builds**: `export PATH="$HOME/.cargo/bin:$PATH"`; use your own target dir: `CARGO_TARGET_DIR=/Users/kslff/ember-rs/rust/target/<YourAgentName>` (avoids lock contention between agents). Build/test only your crates (`-p <crate>`). Toolchain: Rust 1.100.1, edition 2024, `MACOSX_DEPLOYMENT_TARGET=14.4` (set in `rust/.cargo/config.toml`). No Xcode on this Mac (Command Line Tools + SDK 26.5 only; no `metal` compiler, no `xcodebuild`, no `actool`).
- **Pin** ML-critical deps exactly (`=x.y.z`). Prefer objc2 0.6 / objc2-* 0.3 for Apple APIs. Keep `unsafe` inside small safe wrappers.
- **User data is off-limits**: never write/delete under `~/Library/Application Support/Ember`, `~/Library/Caches/Ember`, `~/Library/Caches/models`, defaults domain `com.kslff.ember`, the user's export folder, or `/Applications/Ember.app`. Never quit/kill/launch the installed Ember. Read-only inspection is fine; copy fixtures into your own scratch dir (`/Users/kslff/ember-rs-lab/<YourAgentName>/`). Never print secrets or meeting contents.
- **No placeholders in final code**: no `todo!()`, stubs, mocks posing as implementations. Intermediate `todo!()` while you work is fine; none may remain when you report done.
- **Never push, publish, or create releases/PRs.**
- **Progress (Russian, plain words)**: `orca-progress ticket update <T> --stage <Build|Review|Fixes|Verify>` at stage changes; `orca-progress activity add "<one sentence>" --ticket <T>` at milestones; deliverables (reports/screenshots) via `orca-progress deliverable add "<title>" <abs path> --ticket <T>`. If the CLI says the chat is unknown, add `--session bc769791-a2d5-41b8-9881-7f8423401098` right after `orca-progress`. Never change ticket status to done yourself — the orchestrator does.

## 2. Workspace

```
rust/
  Cargo.toml              workspace (members = crates/*, tools/*), shared [workspace.dependencies]
  .cargo/config.toml      MACOSX_DEPLOYMENT_TARGET=14.4
  crates/<crate>/         see §3
  resources/              fonts/ (7 Geist TTF), editor/ (index.html, editor.js, fonts), icon/ (AppIcon.icns), mlx/ (metallib + SHA256SUMS)
  scripts/                build-app.sh, build-mlx.sh, dev-import.sh, dev-reset.sh
  tools/                  swiftui-ref, swiftui-ref-{shell,meeting,settings,overlay}: SwiftUI reference renders
                          compiled from the original Swift sources with `swiftc`
  crates/ember-visual-diff  pixel diff of Rust renders vs those references (HTML report)
  target/<AgentName>/     per-agent build dirs (gitignored)
```

### Flavor (compile time)

Cargo features on `ember-platform`: exactly one of `prod` / `dev` (compile_error otherwise); `ember-app` forwards them. `ember_platform::flavor::identity()` is the single source of every identifier and path root:

| Field | prod (== Ember 1.7.1, byte-for-byte) | dev ("Ember RS") |
|---|---|---|
| bundle_id | `com.kslff.ember` | `com.kslff.ember.rs` |
| app_name / CFBundleName | `Ember` | `Ember RS` |
| executable | `Ember` | `Ember RS` |
| dir_name (App Support, Caches) | `Ember` | `Ember RS` |
| MLX models root | `~/Library/Caches/models` | `~/Library/Caches/Ember RS/models` |
| secret salt / keychain service | 1.7.1 values (`specs/08` §4) | same strings with `com.kslff.ember` → `com.kslff.ember.rs` |
| log subsystem | `com.kslff.ember` | `com.kslff.ember.rs` |
| default export dir | `~/Documents/Ember` | `~/Documents/Ember RS` |
| updater_enabled | true | false (feed may be overridden with env `EMBER_UPDATE_FEED` for tests) |
| register login item on first launch | true (`ember.launchAtLoginDefaulted` flow) | false |
| call-detect ignores | own pid + bundle id `com.kslff.ember` | own pid + any bundle id starting with `com.kslff.ember` |

UserDefaults keys keep their `ember.*` names in both flavors (the domain differs via bundle id).

## 3. Crates, owners, Swift sources

| Crate | Ticket / agent | Ports (native/…) | Tests to port |
|---|---|---|---|
| `ember-platform` | T09 PlatformStore | `Core/Models/ModelPaths`, `Core/Utilities/Format`, `Core/Integrations/{CalendarTitles,LaunchAtLogin,SageIntegration}` + OS services below | FormatTests, CalendarTitlesTests |
| `ember-store` | T09 PlatformStore | `Services/Persistence/MeetingStore`, `Core/Settings/SecretStore`, `Core/Summary/TemplateStore` (+ dev import) | SettingsStoreTests (secret parts) |
| `ember-core` | T08 CoreLogic | `Core/Logic/{AppLogic,Diarization,SummaryGrounding}`, `Core/Models/*` (except ModelPaths), `Core/Localization/*`, `Core/Summary/{SummaryTemplates,BuiltinTemplates}`, `Core/Settings/SettingsStore`, `Core/Theme/AppTheme` (state, not colors), `Core/Toast/ToastInfo`, `Core/Export/SummaryExport` | DiarizationLogicTests, LocalizationTests, OnboardingTests, SummaryLogicTests, SummaryTemplatesTests, TranscriptionLogicTests, SummaryExportTests, SettingsStoreTests, EmberTests (logic parts) |
| `ember-audio` | T12 Audio | `Services/Audio/*`, `Core/Audio/*`, `Services/CallDetect/*` | AudioMixerTests, CallDetectTests |
| `ember-asr` | T13 Whisper (`src/whisper/**`) + T13 Transcription (rest) | `Services/Transcription/*` (+ WhisperKit 0.14.1 pipeline, see `research/whisperkit-coreml-findings.md`), `Core/Models/GigaAMFiles` usage | TranscriptionLogicTests (service parts) |
| `ember-mlx` | T14 LLM | mlx-c FFI + MLX 0.31.1 static (research/ml-stack.md §2.3) | — |
| `ember-llm` | T14 LLM | mlx-swift-lm 3.31.4 subset (Qwen3, caches, sampling, generation), `Services/Summary/ModelIO`; Rust-port additions: Qwen3.5 (`qwen35.rs`, `gated_delta.rs`) and DeepSeek-V3/GigaChat (`deepseek_v3.rs`) ported from mlx-lm | — |
| `ember-summary` | T15 Summary | `Services/Summary/{SummaryService,SummaryPrompts,DeepSeekClient,LiveLLM}`, `Core/Summary/LiveContext`, `App/LiveContextEngine` (UI-free part) | DeepSeekClientTests, LiveContextTests |
| `ember-updater` | T16 Updater | `Services/Updater/*`, `Core/Update/*`, `Core/Logic/ReleaseNotes` | UpdateLogicTests, ReleaseNotesTests |
| `ember-ui` | T10 UIEngine | SwiftUI-equivalent engine on AppKit/Core Animation (research/ui-framework.md §5, §8) | — |
| `ember-design` | T11 DesignSystem | `Core/DesignSystem/**`, `Core/Theme/AppTheme` (colors) | — |
| `ember-app` | T17–T21 | `App/*`, `Features/*` | MainFlowTests, SummaryEditorTests, OnboardingTests (UI parts) |

Dependency direction: `ember-platform` ← `ember-core` ← {`ember-store`, `ember-audio`, `ember-asr`, `ember-llm` (← `ember-mlx`), `ember-summary`, `ember-updater`} ; `ember-ui` (← platform) ← `ember-design` ← `ember-app` (depends on everything). No cycles; `ember-platform` depends on no workspace crate.

## 4. Shared contracts

### 4.1 Threads and state
- All UI and the app model (`AppModel`, ported from `App/Sources/AppModel.swift`) live on the main thread (AppKit run loop), exactly like `@MainActor` in Swift.
- Service crates expose `Clone + Send + Sync` handles. Long work runs on the service's own threads; results/events are delivered through callbacks `Arc<dyn Fn(Event) + Send + Sync>`; the app hops to main with `ember_platform::main_thread::run_on_main`.
- Preserve Swift ordering and abort semantics (explicit abort flags for ASR windows/MLX tokens, quit drain with an in-flight counter — `specs/04`).

### 4.2 `ember-platform` API (owner PlatformStore; signatures are the contract)
```rust
pub mod flavor { pub enum Flavor { Prod, Dev } pub fn flavor() -> Flavor; pub fn identity() -> &'static Identity; }
pub mod paths {           // NSFileManager-based; prod values == ModelPaths.swift / specs/08 §1
    pub fn app_support() -> PathBuf; pub fn caches() -> PathBuf; pub fn rec_dir() -> PathBuf;
    pub fn legacy_recordings_dir() -> PathBuf; pub fn db_path() -> PathBuf; pub fn secrets_dir() -> PathBuf;
    pub fn templates_dir() -> PathBuf; pub fn models_root() -> PathBuf;
    pub fn whisper_variant_dir(variant: &str) -> PathBuf; pub fn whisper_download_base() -> PathBuf;
    pub fn gigaam_dir() -> PathBuf; pub fn tinyasr_dir() -> PathBuf;
    pub fn mlx_models_root() -> PathBuf; pub fn mlx_model_dir(repo_id: &str) -> PathBuf;
    pub fn pending_update_dir() -> PathBuf; pub fn live_log() -> PathBuf; pub fn default_export_dir() -> PathBuf;
}
pub mod main_thread { pub fn run_on_main(f: impl FnOnce() + Send + 'static); pub fn run_on_main_after(d: Duration, f: impl FnOnce() + Send + 'static); pub fn is_main_thread() -> bool; }
pub mod prefs {           // NSUserDefaults.standardUserDefaults with exact CF types; missing != false
    pub fn contains(key: &str) -> bool; pub fn remove(key: &str);
    pub fn bool(key: &str) -> Option<bool>; pub fn set_bool(key: &str, v: bool);
    pub fn string(key: &str) -> Option<String>; pub fn set_string(key: &str, v: &str);
    pub fn f64(key: &str) -> Option<f64>; pub fn set_f64(key: &str, v: f64);
    pub fn i64(key: &str) -> Option<i64>; pub fn set_i64(key: &str, v: i64);
    pub fn date(key: &str) -> Option<SystemTime>; pub fn set_date(key: &str, v: SystemTime);
    pub fn data(key: &str) -> Option<Vec<u8>>; pub fn set_data(key: &str, v: &[u8]);
    pub fn strings(key: &str) -> Option<Vec<String>>; pub fn set_strings(key: &str, v: &[String]);
}
pub mod http {            // NSURLSession; blocking; must not be called on the main thread
    pub struct Request { pub url: String, pub method: String, pub headers: Vec<(String, String)>, pub body: Option<Vec<u8>>, pub timeout: Option<Duration> }
    pub struct Response { pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8> }
    pub fn send(req: Request) -> Result<Response, HttpError>;
    #[derive(Clone)] pub struct CancelToken(/* Arc<AtomicBool> */); impl CancelToken { pub fn new() -> Self; pub fn cancel(&self); pub fn is_cancelled(&self) -> bool; }
    pub fn download(url: &str, headers: &[(String, String)], progress: &(dyn Fn(u64, Option<u64>) + Sync), cancel: &CancelToken) -> Result<PathBuf /* temp file */, HttpError>;
}
pub mod notify; pub mod calendar; pub mod login_item; pub mod sage; pub mod workspace; pub mod pasteboard;
pub mod keychain; pub mod hw /* platform_uuid() */; pub mod fswatch; pub mod format; pub mod log;
```
Exact signatures of the modules without bodies above are up to the owner; document them in `crates/ember-platform/API.md` as soon as they exist.

### 4.3 `ember-ui` (owner UIEngine)
A declarative, SwiftUI-shaped Rust API rendered into retained `CALayer`/`NSView` trees on AppKit, with SwiftUI's layout algorithm and Core Animation animations. The owner designs the API and documents it in `crates/ember-ui/API.md` (with a SwiftUI → ember-ui translation table) before downstream work starts. It must cover every SwiftUI construct used in `native/App` + `native/Modules` (the owner inventories them), plus: windows, the overlay `NSPanel`, status item + `NSMenu`, `NSPopover`, context menus, `NSPopUpButton`, text/secure fields with focus, `WKWebView` host with script-message bridge, file open panel, key monitors, cursors, appearance switching, tooltips, and an offscreen snapshot API used by `crates/ember-visual-diff`.

### 4.4 Service crates
Mirror the public API of the Swift class you port (names, semantics, state fields as getters, events for what Swift `@Published`/callbacks signal). Document it in `crates/<crate>/API.md`. The app agents will code against that file.

## 5. Build & bundle

- `scripts/build-mlx.sh [--app] [--x86_64]` builds MLX 0.31.1 (JIT, static) + mlx-c `0726ca9` into `rust/vendor/build/mlx-install[-app][-x86_64]` (cached; recipe in `research/ml-stack.md` §2.3; uses `resources/mlx/mlx.metallib` vendored from Ember 1.7.1 with sha256). `--x86_64` = the Intel slice with the Metal backend, like the x86_64 slice of 1.7.1's `Cmlx.framework`.
- `scripts/build-app.sh --flavor dev|prod [--universal] [--install]` → `rust/dist/<Name>.app` (`EMBER_DIST_DIR` overrides): Info.plist (keys from `native/App/Resources/Info.plist`, version from `rust/Cargo.toml` workspace `package.version` = marketing version), `Contents/MacOS/{<Name>, ember-mcp}`, `Contents/Resources/{AppIcon.icns, fonts, editor, mlx.metallib}`, ad-hoc `codesign --force --deep --sign -` (no hardened runtime, like 1.7.1), `codesign --verify --deep --strict`. `--universal` links each target against its own MLX install (sherpa-onnx libs are already arm64+x86_64) and `lipo`s both binaries. `--flavor prod --universal` also writes the release assets `Ember-<v>.zip` (`ditto -c -k --sequesterRsrc --keepParent`), `Ember-<v>.zip.sha256` and `Ember_<v>_aarch64.dmg` (prod without `--universal` writes none). `--install` (dev only) copies to `~/Applications/Ember RS.app`.
- Resources are looked up via `NSBundle.mainBundle` resource paths; when running unbundled (tests), fall back to `rust/resources/`.

# ember-updater API (T16)

Port of `Services/Updater/{UpdateEngine,UpdaterService}.swift`, `Core/Update/{UpdateLogic,UpdateModels}.swift`,
`Core/Logic/ReleaseNotes.swift`. Binding contract: `docs/rust-port/specs/08-persistence-settings-ota.md` §5–§8.

## App wiring (replaces `@StateObject UpdaterService` in `EmberApp`)

```rust
use ember_updater::{UpdaterService, UpdaterEvent, UpdaterPhase, WhatsNew, ReleaseNotes};

// At launch (Swift: UpdaterService.init). None => updater disabled (dev flavor without
// EMBER_UPDATE_FEED) — then hide the Settings "Updates" actions/pill exactly as if idle.
let updater: Option<UpdaterService> = UpdaterService::system(Arc::new(move |ev: UpdaterEvent| {
    ember_platform::main_thread::run_on_main(move || model.apply_updater_event(ev)); // never call back into the service synchronously
}));
```
`new` does init steps synchronously (autoUpdate, `phase = UpToDate(lastCheck)`, clear applied pending keys, `selfHeal`),
then starts the 30-min timer, the 1.5 s cold-launch `check(silent)` and What's New loading on worker threads.

| Swift | Rust |
|---|---|
| `@Published phase` | `phase() -> UpdaterPhase` + `UpdaterEvent::Phase(..)` |
| `@Published whatsNew` | `whats_new() -> Option<WhatsNew{version, body, showcase}>` + `UpdaterEvent::WhatsNew(..)`; `showcase` = built-in 2.0 screen (empty body), decided by `UpdateLogic::whats_new_plan(onboarded, last_announced, current)` |
| `autoUpdate` (get/set, persisted) | `auto_update()`, `set_auto_update(bool)` + `UpdaterEvent::AutoUpdate` |
| `currentVersion`, `lastCheck` | `current_version()`, `last_check()` |
| didBecomeActive observer | app calls `did_become_active()` from `NSApplicationDidBecomeActiveNotification` |
| window `.task { if onboarded { checkInBackground() } }` | `check_in_background()` |
| Settings "Check for updates" | `check_now()` |
| banner/Settings "Download" | `update()` (only in `Available`) |
| "Restart" | `restart()` (arms helper with relaunch, then `NSApplication.terminate` via main thread) |
| `dismissWhatsNew()` | `dismiss_whats_new()` |
| `UpdaterService.applyPendingOnQuit()` (applicationWillTerminate) | `if ember_updater::is_enabled() { UpdaterService::apply_pending_on_quit(&ember_updater::SystemHost) }` |

`UpdaterPhase { Idle, Checking, UpToDate(SystemTime), Available(UpdateRelease), Downloading(f64 0…1), ReadyToInstall(UpdateRelease), Installing, Failed(String /*already localized*/) }`.
UI mapping (spec 08 §5.9): pill `Available` → `update.available {v}`; `Downloading(p)` → `update.downloading {Int(p*100)}`;
`Installing` → `update.downloading` with 100; `ReadyToInstall` → `update.readyToInstall {v}`; else hidden.

What's New text: `ReleaseNotes::localized_section(&wn.body, ember_core::AppLanguage)`; `ReleaseNotes::strip_footer`.

Events are emitted from worker threads while the service's state lock is held (keeps ordering) — the sink must only enqueue/hop to main.

## Lower level
- `UpdateLogic::{compare_versions, is_newer, is_parseable_version, pick_update, sha256_from_notes, decode_github_releases, should_check}`; `UpdateRelease`, `UpdateProgress{received,total}.fraction()`, `UpdateChannel`, `UpdateError` (+ `error_key(&e)` → `update.err.*`).
- `UpdateEngine::github()` / `with_feed(url, staging_dir)`: `check_for_update`, `notes(version)`, `download_and_verify(release, &progress, &CancelToken)`, `stage(zip)`, `UpdateEngine::apply_on_quit(src, dst, relaunch)`.
- `engine::{swap_script, spawn_swap_helper, install_destination_for, self_heal_at, sha256_hex_of_file}`; `resolving_symlinks_in_path`.
- `UpdaterHost` trait (defaults, bundle path, version, notify, localized, terminate, apply_on_quit); `SystemHost` = real app. Tests use sandbox hosts.
- `keys::*` (`ember.update.autoUpdate` Bool, `.lastCheck` Date, `.pending.version`/`.pending.path`/`.lastAnnounced`/`.notified` String).
- Flavor: prod → GitHub feed always; dev → only with env `EMBER_UPDATE_FEED=<GitHub-style /releases list URL>` (notes URL = feed without query + `/tags/v<ver>`), staging `ember_platform::paths::pending_update_dir()`.

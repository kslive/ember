# ember-platform — porting notes

- **prefs**: `bool()` mirrors `object(forKey:) as? Bool` (the pattern of every Ember Bool key), `string()` mirrors
  `string(forKey:)`. Domain = `standardUserDefaults` inside the flavor's bundle, else a suite named after the bundle
  id (tests/tools). Dev builds assert they never write `com.kslff.ember`.
- **http**: one NSURLSession per call (default or ephemeral config) with a Rust delegate instead of
  `URLSession.shared` / async APIs; same stack, cache (keyed by bundle id), proxies. `download` reports progress per
  `didWriteData` like `UpdateEngine.DownloadDelegate`; the finished file is moved to `$TMPDIR/ember-dl-<UUID>`
  (callers move it on, e.g. the updater to `ember-update-<UUID>.zip`). `stream_lines` reproduces Foundation's
  `AsyncLineSequence` splitting (CR/LF/CRLF/VT/FF/NEL/LS/PS, empty lines skipped).
- **hw::platform_uuid**: same IOKit calls as SecretStore.swift, same `"ember-no-ioreg"` fallback; verified equal to
  `ioreg -rd1 -c IOPlatformExpertDevice`.
- **log**: os_log via a 15-line C shim (`csrc/oslog.c`, built with `cc`) because os_log's format/argument buffers are
  compile-time macros. `Logger.warning` maps to the error level like Swift's `os.Logger`.
- **notify**: `UNUserNotificationCenter` throws in unbundled processes, so all calls are no-ops there (tests).
- **calendar**: `EKEvent.title` read as optional (`?? ""`); `pick` keeps Swift `max(by:)` semantics (last of equal maxima).
- **fswatch**: kqueue `EVFILT_VNODE`/`NOTE_WRITE` on the directory with a dedicated thread instead of a GCD vnode
  source on the main queue; the debounce (re-armed per event) runs on that thread and `on_main` hops to the main
  queue to call the handler — same observable timing (event + 0.3 s quiet → one reload).
- **format**: real `NSDateFormatter` / `NSCalendar.currentCalendar` like Swift, formatter cache keyed `bcp47|format`.
  Language is passed as a raw value / bcp47 string because this crate can't depend on `ember-core`.
- Added for tools: `flavor::{prod_identity, dev_identity}`, `paths::{app_support_of, caches_of, mlx_models_root_of}`
  (non-creating), `prefs::{copy_persistent_domain, persistent_domain_keys}`.

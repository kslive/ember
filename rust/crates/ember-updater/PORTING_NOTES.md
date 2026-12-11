# ember-updater porting notes

Quirks kept as-is (1:1 with Swift 1.7.1):
- Version compare ignores the `-suffix` entirely (`1.5.0-beta.1 == 1.5.0`); ties in `pick_update` keep the first max.
- First `.zip` / first `.sha256` asset win; sidecar hash wins over the notes hash; 65+ hex runs are rejected.
- `$TMPDIR/ember-update-<UUID>.zip` is never deleted (Swift leaks it too).
- Silent check errors leave the phase untouched; errors in silent auto-download DO surface as `Failed`.
- Cold-launch check bypasses the throttle and runs even before onboarding.
- `installDestination` uses `NSURL.resolvingSymlinksInPath`, which strips a leading `/private` — so the
  `/private/var/folders/` prefix test practically never matches; only the `/AppTranslocation/` test protects. Kept.
- Swap script byte-identical (incl. blank relaunch line when `relaunch == false`). Script quirk: if the shell gets
  SIGTERM/HUP during `mv NEW DST`, the trap restores `.bak` but the shell then continues into the `else` branch and
  `rm -rf "$DST"` removes the restored bundle. Ported unchanged; a SIGKILL mid-swap is recovered by `selfHeal`.
- Notification: title "Ember" (both flavors), body `update.notify` with `{v}`, once per version (`ember.update.notified`).

Deviations (harmless):
- Helper spawned with `process_group(0)` (own process group) and stdin=/dev/null — survives terminal Ctrl-C (spec 08 §8.19).
- SHA-256 is streamed from the downloaded file in 1 MiB chunks instead of loading it whole.
- Swift task cancellation → generation counter + `CancelToken`; stale worker results are dropped.
- Unknown content length reported as `total = -1` (like `NSURLSessionTransferSizeUnknown`) → fraction 0.
- Dev flavor: disabled unless `EMBER_UPDATE_FEED` is set (prod ignores the env var).
- Install-destination safety guard (both flavors): besides the translocation checks, refuse unless the resolved
  bundle path ends in `.app` and its `Info.plist` `CFBundleIdentifier` equals the flavor's bundle id — a
  `cargo run` binary in `target/` or a foreign bundle is never swapped. Real installs always pass.
- Non-2xx zip download: hashed like Swift (`download_any_status`) → `checksumMismatch`.

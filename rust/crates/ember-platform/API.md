# ember-platform — API (owner: PlatformStore, T09)

macOS services shared by all crates. No workspace dependencies. Features: `prod` (Ember 1.7.1
identity) or `dev` / none (side-by-side "Ember RS"); both → compile error.
All functions are safe wrappers; anything blocking says so. Swift sources cited in doc comments.

## flavor
```rust
pub enum Flavor { Prod, Dev }
pub struct Identity { flavor, bundle_id, app_name, executable, dir_name, secret_salt, keychain_service,
                      log_subsystem, updater_enabled, register_login_item_on_first_launch,
                      call_detect_ignore_bundle_prefix: Option<&'static str> }
pub fn flavor() -> Flavor;  pub fn identity() -> &'static Identity;
```

## paths (NSFileManager; prod == ModelPaths.swift)
`app_support()` (created on access), `caches()`, `rec_dir()`, `legacy_recordings_dir()`, `db_path()`,
`secrets_dir()`, `templates_dir()`, `models_root()`,
`gigaam_dir(v)`, `tinyasr_dir(v)`, `mlx_models_root()`, `mlx_model_dir(repo)`, `pending_update_dir()`,
`live_log()`, `default_export_dir()`, `dir_size(&Path) -> u64`. (Not created unless noted.)
Other flavor, read-only, never created: `app_support_of(&Identity)`, `caches_of(&Identity)`,
`mlx_models_root_of(&Identity)`; identities via `flavor::{prod_identity(), dev_identity()}`.

## main_thread
```rust
pub fn run_on_main(f: impl FnOnce() + Send + 'static);                 // DispatchQueue.main.async
pub fn run_on_main_after(d: Duration, f: impl FnOnce() + Send + 'static); // asyncAfter
pub fn run_on_main_sync<R: Send>(f: impl FnOnce() -> R + Send) -> R;   // direct call if already on main
pub fn is_main_thread() -> bool;
```

## prefs (UserDefaults, exact CF types; missing ≠ false)
Free functions on the flavor domain: `contains, remove, bool/set_bool, string/set_string, f64/set_f64,
i64/set_i64, date/set_date (SystemTime ↔ CFDate), data/set_data, strings/set_strings`.
- `bool(k)` = Swift `object(forKey:) as? Bool` (NSNumber 0/1 → Some, strings → None).
- `string(k)` = `string(forKey:)` (a stored number comes back as its string).
- `f64/i64` = None if absent, else `double(forKey:)` / `integer(forKey:)`.
- `date(k)` = `object(forKey:) as? Date`.
- Writes: Bool→CFBoolean, String→CFString, f64→CFNumber(double), i64→CFNumber(SInt64), Date→CFDate.
Domain: `standardUserDefaults` when running inside the flavor's bundle, else suite `<bundle_id>`.
**Tests**: set env `EMBER_DEFAULTS_SUITE=<scratch suite>` (must not be `com.kslff.ember`) or use
`prefs::Defaults::suite("com.kslff.ember.rs.<yourcrate>-tests")` directly — otherwise unit tests write
the Ember RS domain. Dev builds assert they never write `com.kslff.ember`.
```rust
pub struct Defaults; impl Defaults { pub fn suite(name) -> Option<Defaults>; pub fn domain(&self) -> &str;
  /* same getters/setters as methods */ pub fn synchronize(&self) -> bool;
  pub fn copy_value_from(&self, src: &Defaults, key) -> bool; }
pub fn standard() -> &'static Defaults;
pub fn persistent_domain_keys(domain: &str) -> Vec<String>;   // read-only listing
pub const PROD_DOMAIN: &str = "com.kslff.ember";
```

## http (NSURLSession; blocking — never on the main thread, debug-asserted)
```rust
#[derive(Default)] pub enum Redirects { Follow /*default*/, RelativeOnly /*swift-transformers*/, None }
#[derive(Default)] pub struct Request { pub url: String, pub method: String /*"" = GET*/,
    pub headers: Vec<(String,String)>, pub body: Option<Vec<u8>>, pub timeout: Option<Duration>,
    pub redirect: Redirects, pub ephemeral: bool /*URLSessionConfiguration.ephemeral; timeout also
    sets timeoutIntervalForRequest+Resource (DeepSeekClient)*/ }
impl Request { pub fn get(url) -> Self }
pub struct Response { pub status: u16, pub headers: Vec<(String,String)>, pub body: Vec<u8>, pub url: String /*final*/ }
impl Response { pub fn header(&self, name) -> Option<&str> /*case-insensitive*/; pub fn is_success(&self) -> bool }
pub enum HttpError { Status(u16), Cancelled, Network { code: i64 /*NSURLError*/, message: String }, Io(String), Url(String) }
#[derive(Clone, Default)] pub struct CancelToken; impl CancelToken { new, cancel, is_cancelled }

pub fn send(req: Request) -> Result<Response, HttpError>;            // any status is Ok (URLSession.data(for:))
pub fn send_cancellable(req: Request, cancel: &CancelToken) -> Result<Response, HttpError>;
pub fn download(url, headers: &[(String,String)], progress: &(dyn Fn(u64, Option<u64>) + Sync),
                cancel: &CancelToken) -> Result<PathBuf, HttpError>; // non-2xx → Err(Status); 206 ok
pub fn download_any_status(..same..) -> Result<(PathBuf, u16), HttpError>;
pub fn download_append(url, headers, dest: &Path, timeout: Option<Duration>, progress, cancel)
    -> Result<u16, HttpError>;   // resumable: appends chunks to dest; non-2xx → Err before writing
pub fn stream_lines(req: Request, cancel: &CancelToken) -> Result<LineStream, HttpError>;
pub struct LineStream { pub status: u16, pub headers: Vec<(String,String)> }  // + header(name)
impl Iterator for LineStream { type Item = Result<String, HttpError>; }       // AsyncLineSequence rules
```
Downloads: `URLSessionDownloadTask`, progress = `(totalBytesWritten, totalBytesExpectedToWrite>0)` per
chunk on the calling thread, redirects followed, file moved to `$TMPDIR/ember-dl-<UUID>` (caller owns it).
Line splitting: LF, CR, CRLF, VT, FF, NEL, LS, PS; empty lines skipped; trailing partial line yielded.
Each call uses its own session (default config = shared URL cache of the bundle id) and invalidates it.

## hw
`platform_uuid() -> String` (IOPlatformUUID exactly as SecretStore.swift, fallback `hw::NO_IOREG` =
"ember-no-ioreg"), `physical_memory() -> u64`, `thermal_state() -> ThermalState { Nominal, Fair, Serious, Critical }`,
`is_apple_silicon()` (machine, `hw.optional.arm64`; true under Rosetta too), `with_apple_silicon(bool, f)` (per-thread override for tests).

## log (os_log; subsystem = identity().log_subsystem)
`Logger::new(category)`; `.notice/.info/.debug/.warning/.error/.fault(&str)` (public), `.error_private`,
`.log(Level, msg, public)`. Categories in 1.7.1: pipeline, live, audio, mic, calldetect, launch.

## keychain (legacy migration only)
`generic_password(service, account) -> Result<Option<Vec<u8>>, i32 /*OSStatus*/>`,
`delete_generic_password(service, account) -> i32`, `add_generic_password(service, account, data) -> i32` (tests).

## notify (UNUserNotificationCenter; no-ops when the process has no bundle id)
`request_authorization(done: Fn(bool)+Send+Sync)` ([.alert,.sound]), `authorization_status(done: Fn(AuthStatus))`
(`AuthStatus { NotDetermined, Denied, Authorized, Provisional, Ephemeral }`), `post(title, body)` (default sound,
id = new UUID, immediate), `install_foreground_presentation()` (delegate: willPresent → [.banner,.sound,.list]).
Callbacks run on arbitrary threads.

## calendar (CalendarTitles.swift)
`Access { NotDetermined, Granted, Denied }`, `access_status()`, `request_access(done: Fn(bool)+Send+Sync)`,
`event_title(at: SystemTime) -> Option<String>`, `Candidate { title, start, end, is_all_day }` + `Candidate::new`,
`pick(&[Candidate], at) -> Option<String>`, `START_TOLERANCE` (180 s).

## login_item (LaunchAtLogin.swift)
`is_enabled()`, `needs_approval()`, `set_enabled(on) -> bool /*actual state*/`, `open_system_settings()`.

## sage (SageIntegration.swift)
`BUNDLE_ID`, `app_url() -> Option<PathBuf>`, `is_installed()`, `open_url(path, root: Option<&str>) -> Option<String>`,
`open(file: &Path, root: Option<&str>)`.

## workspace
`open_url(&str) -> bool`, `open_file(&Path) -> bool`, `reveal(&[PathBuf])` (activateFileViewerSelecting),
`url_for_application(bundle_id)`, `url_for_application_to_open(url)`, `open_application(&Path)`,
`bundle_id_for_pid(i32) -> Option<String>`, `main_bundle_id()`, `main_bundle_path()`,
`main_bundle_info_string(key)` (e.g. CFBundleShortVersionString),
`url_with_query(scheme, host, &[(k, v)]) -> Option<String>` (URLComponents encoding; obsidian://, sage://).

## pasteboard
`set_string(&str) -> bool` (clearContents + setString .string), `string() -> Option<String>`.

## fswatch (Templates folder / export-folder watcher semantics)
```rust
pub struct DirWatcher;  // drop = stop + close fd
impl DirWatcher {
  pub fn new(dir: &Path, debounce: Duration, handler: impl Fn() + Send + 'static) -> Option<Self>; // handler on watcher thread
  pub fn on_main(dir: &Path, debounce: Duration, handler: impl Fn() + 'static, mtm: MainThreadMarker) -> Option<Self>;
}
```
kqueue EVFILT_VNODE NOTE_WRITE on the directory (entries added/removed/renamed, incl. atomic replace);
each event re-arms the debounce (Swift uses 0.3 s); `None` if the dir can't be opened.

## format (Format.swift; NSDateFormatter output)
`timecode(f64)`, `duration(f64, lang_raw: "en"|"ru")` (anything else English), `clock(SystemTime, bcp47)`,
`date(SystemTime, pattern, bcp47)`, `date_current_locale(SystemTime, pattern)` (DateFormatter() w/o locale),
`DateGroup { Today, Yesterday, Day(SystemTime /*startOfDay*/) }` + `DateGroup::of(SystemTime)`.

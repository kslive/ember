//! Networking + staging + quit-time install — port of `Services/Updater/Sources/UpdateEngine.swift`.
//! The running bundle is NEVER modified in-process; the swap happens in a detached `/bin/sh`
//! helper after the app has exited ([`UpdateEngine::apply_on_quit`]).

use std::fs::File;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ember_platform::http::{self, CancelToken, Request};
use sha2::{Digest, Sha256};

use crate::logic::{UpdateChannel, UpdateError, UpdateLogic, UpdateProgress, UpdateRelease};

const REPO: &str = "kslive/ember";
/// `/usr/bin/open` — relaunch through LaunchServices (`UpdateEngine.swift:94`).
pub const OPEN_BIN: &str = "/usr/bin/open";
pub const USER_AGENT: &str = "Ember-Updater";
const ACCEPT: &str = "application/vnd.github+json";

/// Feed + staging configuration. `github()` is the 1.7.1 feed; `with_feed` points at any
/// GitHub-shaped releases list (tests, `EMBER_UPDATE_FEED`).
#[derive(Clone, Debug)]
pub struct UpdateEngine {
    feed_url: String,
    staging_dir: PathBuf,
}

impl UpdateEngine {
    /// `https://api.github.com/repos/kslive/ember/releases?per_page=20`, staging
    /// `ember_platform::paths::pending_update_dir()` (`<AS>/PendingUpdate`).
    pub fn github() -> Self {
        Self::with_feed(format!("https://api.github.com/repos/{REPO}/releases?per_page=20"), ember_platform::paths::pending_update_dir())
    }

    /// Custom feed URL (a GitHub-style `/releases` list). The tag-notes URL is the feed URL
    /// without its query + `/tags/v<version>`.
    pub fn with_feed(feed_url: impl Into<String>, staging_dir: impl Into<PathBuf>) -> Self {
        Self { feed_url: feed_url.into(), staging_dir: staging_dir.into() }
    }

    pub fn feed_url(&self) -> &str {
        &self.feed_url
    }

    pub fn staging_dir(&self) -> &Path {
        &self.staging_dir
    }

    fn notes_url(&self, version: &str) -> String {
        let base = self.feed_url.split('?').next().unwrap_or(&self.feed_url).trim_end_matches('/');
        format!("{base}/tags/v{version}")
    }

    fn get(url: &str, accept: bool) -> Result<http::Response, UpdateError> {
        let mut headers = Vec::new();
        if accept {
            headers.push(("Accept".to_string(), ACCEPT.to_string()));
        }
        headers.push(("User-Agent".to_string(), USER_AGENT.to_string()));
        let mut req = Request::get(url);
        req.headers = headers;
        http::send(req).map_err(|e| UpdateError::Network(format!("{e:?}")))
    }

    /// `UpdateEngine.swift:12-23`. Blocking; never call on the main thread.
    pub fn check_for_update(&self, current: &str, channel: UpdateChannel) -> Result<Option<UpdateRelease>, UpdateError> {
        let resp = Self::get(&self.feed_url, true)?;
        if !(200..300).contains(&resp.status) {
            return Err(UpdateError::BadResponse);
        }
        let releases = UpdateLogic::decode_github_releases(&resp.body)?;
        Ok(UpdateLogic::pick_update(&releases, current, channel))
    }

    /// Release body of one tag; `None` on 404. `UpdateEngine.swift:27-37`.
    pub fn notes(&self, version: &str) -> Result<Option<String>, UpdateError> {
        let resp = Self::get(&self.notes_url(version), true)?;
        if resp.status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err(UpdateError::BadResponse);
        }
        #[derive(serde::Deserialize)]
        struct TagRelease {
            body: Option<String>,
        }
        Ok(serde_json::from_slice::<TagRelease>(&resp.body)?.body)
    }

    /// Sidecar (wins) → notes hash → download with progress → streaming SHA-256 compare.
    /// Returns `$TMPDIR/ember-update-<UUID>.zip` (left behind like Swift). `UpdateEngine.swift:40-70`.
    pub fn download_and_verify(
        &self,
        release: &UpdateRelease,
        progress: &(dyn Fn(UpdateProgress) + Sync),
        cancel: &CancelToken,
    ) -> Result<PathBuf, UpdateError> {
        let mut expected = None;
        if let Some(sha_url) = &release.sha256_asset_url {
            let resp = Self::get(sha_url, false)?;
            if !(200..300).contains(&resp.status) {
                return Err(UpdateError::BadResponse);
            }
            // `String(bytes:encoding:.utf8) ?? ""`
            let text = String::from_utf8(resp.body).unwrap_or_default();
            expected = UpdateLogic::sha256_from_notes(&text);
        }
        if expected.is_none() {
            expected = release.sha256.clone();
        }
        let expected = expected.ok_or(UpdateError::MissingChecksum)?;
        if cancel.is_cancelled() {
            return Err(UpdateError::Cancelled);
        }
        let headers = [("User-Agent".to_string(), USER_AGENT.to_string())];
        let on_bytes = |rec: u64, tot: Option<u64>| {
            // URLSession reports NSURLSessionTransferSizeUnknown (-1) when the length is unknown.
            progress(UpdateProgress { received: rec as i64, total: tot.map_or(-1, |t| t as i64) });
        };
        // URLSessionDownloadTask finishes on any status: a 404/500 error body is hashed and fails
        // as checksumMismatch, exactly like Swift.
        let (tmp, _status) = http::download_any_status(&release.download_url, &headers, &on_bytes, cancel).map_err(|e| {
            if cancel.is_cancelled() { UpdateError::Cancelled } else { UpdateError::Network(format!("{e:?}")) }
        })?;
        let dest = std::env::temp_dir().join(format!("ember-update-{}.zip", uuid::Uuid::new_v4().to_string().to_uppercase()));
        if std::fs::rename(&tmp, &dest).is_err() {
            std::fs::copy(&tmp, &dest)?;
            let _ = std::fs::remove_file(&tmp);
        }
        let actual = sha256_hex_of_file(&dest)?;
        if actual != expected.to_lowercase() {
            return Err(UpdateError::ChecksumMismatch);
        }
        Ok(dest)
    }

    /// Unzip into the staging dir, strip quarantine, return the `.app`. `UpdateEngine.swift:74-87`.
    pub fn stage(&self, zip: &Path) -> Result<PathBuf, UpdateError> {
        let staging = &self.staging_dir;
        let _ = std::fs::remove_dir_all(staging);
        std::fs::create_dir_all(staging)?;
        let (code, _, err) = run(&["/usr/bin/ditto", "-x", "-k", &zip.to_string_lossy(), &staging.to_string_lossy()]);
        if code != 0 {
            return Err(UpdateError::InstallFailed(format!("unzip: {err}")));
        }
        let app = std::fs::read_dir(staging)
            .map(|it| it.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "app")))
            .ok()
            .flatten()
            .ok_or(UpdateError::NoAppInArchive)?;
        let _ = run(&["/usr/bin/xattr", "-dr", "com.apple.quarantine", &app.to_string_lossy()]);
        Ok(app)
    }

    /// Arms the detached helper that waits for `pid` to exit, then swaps `dst` with `src`
    /// (`.new`/`.bak` + rollback), optionally relaunches, and removes the staging dir.
    /// `UpdateEngine.swift:91-121`. The helper runs in its own process group so it survives
    /// the app's exit and a terminal Ctrl-C (spec 08 §8.19).
    pub fn apply_on_quit(staged_app: &str, dest: &str, relaunch: bool) {
        spawn_swap_helper(&swap_script(staged_app, dest, std::process::id(), relaunch, OPEN_BIN), &[]);
    }
}

/// The exact 1.7.1 helper script; `opener` is `/usr/bin/open` in the app.
pub fn swap_script(src: &str, dst: &str, pid: u32, relaunch: bool, opener: &str) -> String {
    let staging_parent = Path::new(src).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let open_line = if relaunch { format!("{opener} \"{dst}\"") } else { String::new() };
    format!(
        "DST=\"{dst}\"; NEW=\"$DST.new\"; BAK=\"$DST.bak\"
while kill -0 {pid} 2>/dev/null; do sleep 0.2; done
sleep 0.3
rm -rf \"$NEW\" \"$BAK\"
if /usr/bin/ditto \"{src}\" \"$NEW\"; then
    /usr/bin/xattr -dr com.apple.quarantine \"$NEW\" 2>/dev/null
    trap 'if [ ! -d \"$DST\" ] && [ -d \"$BAK\" ]; then mv \"$BAK\" \"$DST\"; fi' EXIT INT TERM HUP
    if [ -d \"$DST\" ]; then mv \"$DST\" \"$BAK\" || exit 1; fi
    if mv \"$NEW\" \"$DST\"; then
        trap - EXIT INT TERM HUP
        rm -rf \"$BAK\"
        {open_line}
    else
        rm -rf \"$DST\"; [ -d \"$BAK\" ] && mv \"$BAK\" \"$DST\"
        trap - EXIT INT TERM HUP
    fi
else
    rm -rf \"$NEW\"
fi
rm -rf \"{staging_parent}\""
    )
}

/// `/bin/sh -c <script>`, not waited on, own process group. `env` adds variables (tests).
pub fn spawn_swap_helper(script: &str, env: &[(&str, &str)]) {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(script).stdin(Stdio::null()).process_group(0);
    for (k, v) in env {
        cmd.env(k, v);
    }
    // `try? task.run()`; the Child handle is dropped without waiting (launchd reaps it).
    let _ = cmd.spawn();
}

/// `/private/var/folders/…` or `…/AppTranslocation/…` → refuse. Input must already be
/// symlink-resolved (see [`crate::resolving_symlinks_in_path`]). `UpdaterService.swift:208-212`.
///
/// Port addition (safety, both flavors): also refuse unless the path is a `.app` bundle whose
/// `CFBundleIdentifier` equals this flavor's bundle id — an unbundled `cargo run` binary in
/// `target/` or another app's bundle is never swapped. Real installs always pass.
pub fn install_destination_for(resolved_bundle: &str) -> Option<String> {
    if resolved_bundle.starts_with("/private/var/folders/") || resolved_bundle.contains("/AppTranslocation/") {
        return None;
    }
    if !resolved_bundle.ends_with(".app") {
        return None;
    }
    if bundle_identifier(resolved_bundle).as_deref() != Some(ember_platform::flavor::identity().bundle_id) {
        return None;
    }
    Some(resolved_bundle.to_string())
}

/// `CFBundleIdentifier` read fresh from `<bundle>/Contents/Info.plist` (XML or binary plist).
pub fn bundle_identifier(bundle: &str) -> Option<String> {
    use objc2_foundation::{NSDictionary, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&format!("{bundle}/Contents/Info.plist")));
    // SAFETY: plain property-list read; values are only downcast-checked below.
    let dict = unsafe { NSDictionary::<NSString, objc2::runtime::AnyObject>::dictionaryWithContentsOfURL_error(&url) }.ok()?;
    let id = dict.objectForKey(&NSString::from_str("CFBundleIdentifier"))?;
    id.downcast::<NSString>().ok().map(|s| s.to_string())
}

/// Repairs an interrupted swap: bundle present → drop `.bak`/`.new`; missing but `.bak`
/// present → restore it. `UpdaterService.swift:217-227`.
pub fn self_heal_at(resolved_bundle: &str) {
    let app = Path::new(resolved_bundle);
    let bak = PathBuf::from(format!("{resolved_bundle}.bak"));
    let new = PathBuf::from(format!("{resolved_bundle}.new"));
    if app.exists() {
        remove_item(&bak);
        remove_item(&new);
    } else if bak.exists() {
        let _ = std::fs::rename(&bak, app);
        remove_item(&new);
    }
}

fn remove_item(p: &Path) {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            let _ = std::fs::remove_dir_all(p);
        }
        Ok(_) => {
            let _ = std::fs::remove_file(p);
        }
        Err(_) => {}
    }
}

fn run(argv: &[&str]) -> (i32, String, String) {
    match Command::new(argv[0]).args(&argv[1..]).stdin(Stdio::null()).output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8(o.stdout).unwrap_or_default(),
            String::from_utf8(o.stderr).unwrap_or_default(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

/// Lowercase hex SHA-256, streamed in 1 MiB chunks.
pub fn sha256_hex_of_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

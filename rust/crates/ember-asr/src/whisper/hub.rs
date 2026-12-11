//! Port of the swift-transformers 0.1.24 `HubApi` subset WhisperKit uses (Sources/Hub/HubApi.swift,
//! Downloader.swift): `getFilenames`, `snapshot` (per-file HEAD metadata, `.cache/huggingface/download`
//! metadata files, resumable `*.incomplete` downloads, offline-mode integrity check) and
//! `localRepoLocation`. Line refs are into HubApi.swift unless noted.

use std::ffi::{CString, c_char, c_int};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ember_platform::http::{self, CancelToken, HttpError, Redirects, Request};

use super::error::HubError;
use super::netmon;

/// `Hub.Repo` with `type = .models` (the only type WhisperKit uses).
#[derive(Clone, Debug)]
pub(crate) struct Repo {
    pub(crate) id: String,
}

impl Repo {
    pub(crate) fn model(id: &str) -> Repo {
        Repo { id: id.to_owned() }
    }
}

const REPO_TYPE: &str = "models";
const REVISION: &str = "main";
const SHA256_PATTERN_LEN: usize = 64;
const COMMIT_HASH_PATTERN_LEN: usize = 40;
/// `Downloader.download(..., timeout: 10, numRetries: 5)`.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_RETRIES: usize = 5;
/// `Downloader.chunkSize` (10 MiB): the retry budget resets after each chunk written.
const DOWNLOAD_CHUNK_SIZE: u64 = 10 * 1024 * 1024;

/// Process-wide set of files currently being downloaded, with a condvar to wait for a slot.
static FILES_IN_FLIGHT: LazyLock<(Mutex<std::collections::HashSet<PathBuf>>, Condvar)> =
    LazyLock::new(|| (Mutex::new(std::collections::HashSet::new()), Condvar::new()));

/// Holds the per-destination download slot until dropped.
struct PathLock(PathBuf);

impl PathLock {
    fn acquire(path: &Path) -> PathLock {
        let (set, cv) = &*FILES_IN_FLIGHT;
        let mut guard = set.lock().unwrap_or_else(|p| p.into_inner());
        while guard.contains(path) {
            guard = cv.wait(guard).unwrap_or_else(|p| p.into_inner());
        }
        guard.insert(path.to_path_buf());
        PathLock(path.to_path_buf())
    }
}

impl Drop for PathLock {
    fn drop(&mut self) {
        let (set, cv) = &*FILES_IN_FLIGHT;
        set.lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.0);
        cv.notify_all();
    }
}

/// `HubApi` (HubApi.swift:60-100).
pub(crate) struct HubApi {
    download_base: PathBuf,
    hf_token: Option<String>,
    endpoint: String,
}

/// `HubApi.FileMetadata` (HubApi.swift:647-662).
struct FileMetadata {
    commit_hash: Option<String>,
    etag: Option<String>,
    location: String,
    size: Option<u64>,
}

/// `LocalDownloadFileMetadata`.
struct LocalMetadata {
    commit_hash: String,
    etag: String,
}

impl HubApi {
    /// `HubApi(downloadBase:)`: token from the environment, endpoint `HF_ENDPOINT` or huggingface.co.
    pub(crate) fn new(download_base: PathBuf) -> HubApi {
        Self::with_endpoint(download_base, None)
    }

    /// `HubApi(downloadBase:hfToken:nil, endpoint:)`.
    pub(crate) fn with_endpoint(download_base: PathBuf, endpoint: Option<&str>) -> HubApi {
        netmon::start_monitoring();
        HubApi {
            download_base,
            hf_token: hf_token_from_env(),
            endpoint: endpoint.map(str::to_owned).unwrap_or_else(|| {
                std::env::var("HF_ENDPOINT").unwrap_or_else(|_| "https://huggingface.co".into())
            }),
        }
    }

    /// `localRepoLocation` (HubApi.swift:293-295): `<downloadBase>/models/<repo id>`.
    pub(crate) fn local_repo_location(&self, repo: &Repo) -> PathBuf {
        self.download_base.join(REPO_TYPE).join(&repo.id)
    }

    fn auth_headers(&self) -> Vec<(String, String)> {
        self.hf_token
            .iter()
            .map(|t| ("Authorization".to_owned(), format!("Bearer {t}")))
            .collect()
    }

    /// `httpGet(for:)` (HubApi.swift:152-180). Cancellable like Swift's async `URLSession.data(for:)`.
    fn http_get(&self, url: &str, cancel: &CancelToken) -> Result<http::Response, HubError> {
        let req = Request {
            url: url.to_owned(),
            method: "GET".into(),
            headers: self.auth_headers(),
            ..Default::default()
        };
        let resp = http::send_cancellable(req, cancel).map_err(|e| match e {
            HttpError::Cancelled => HubError::Cancelled,
            e => HubError::DownloadError(http_error_message(&e)),
        })?;
        match resp.status {
            200..=299 => Ok(resp),
            401 | 403 => Err(HubError::AuthorizationRequired),
            404 => Err(HubError::FileNotFound(last_path_component(url))),
            s => Err(HubError::HttpStatusCode(s as i64)),
        }
    }

    /// `httpHead(for:)` (HubApi.swift:183-205): only relative redirects are followed (`RedirectDelegate`).
    fn http_head(&self, url: &str, cancel: &CancelToken) -> Result<http::Response, HubError> {
        let mut headers = self.auth_headers();
        headers.push(("Accept-Encoding".into(), "identity".into()));
        let req = Request {
            url: url.to_owned(),
            method: "HEAD".into(),
            headers,
            redirect: Redirects::RelativeOnly,
            ..Default::default()
        };
        let resp = http::send_cancellable(req, cancel).map_err(network_error)?;
        match resp.status {
            200..=399 => Ok(resp),
            401 | 403 => Err(HubError::AuthorizationRequired),
            404 => Err(HubError::FileNotFound(last_path_component(url))),
            s => Err(HubError::HttpStatusCode(s as i64)),
        }
    }

    /// `getFilenames(from:revision:matching:)` (HubApi.swift:207-220): the repo's `siblings`, filtered by
    /// `fnmatch(glob, name, 0)` for any glob. Swift returns `Array(Set)` (unordered); sorted here.
    pub(crate) fn get_filenames(
        &self,
        repo: &Repo,
        globs: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<String>, HubError> {
        let url = format!(
            "{}/api/{REPO_TYPE}/{}/revision/{REVISION}",
            self.endpoint, repo.id
        );
        let resp = self.http_get(&url, cancel)?;
        let json: serde_json::Value =
            serde_json::from_slice(&resp.body).map_err(|e| HubError::ParseError(e.to_string()))?;
        let siblings = json
            .get("siblings")
            .and_then(|s| s.as_array())
            .ok_or_else(|| HubError::ParseError("keyNotFound(\"siblings\")".into()))?;
        let mut names = Vec::with_capacity(siblings.len());
        for s in siblings {
            let name = s
                .get("rfilename")
                .and_then(|n| n.as_str())
                .ok_or_else(|| HubError::ParseError("keyNotFound(\"rfilename\")".into()))?;
            names.push(name.to_owned());
        }
        if globs.is_empty() {
            return Ok(names);
        }
        let mut selected: Vec<String> = names
            .into_iter()
            .filter(|n| globs.iter().any(|g| fnmatch(g, n)))
            .collect();
        selected.sort();
        selected.dedup();
        Ok(selected)
    }

    /// `getFileMetadata(url:)` (HubApi.swift:686-699).
    fn get_file_metadata(&self, url: &str, cancel: &CancelToken) -> Result<FileMetadata, HubError> {
        let resp = self.http_head(url, cancel)?;
        let location = if resp.status == 302 {
            resp.header("Location").map(str::to_owned)
        } else {
            Some(resp.url.clone())
        };
        let etag = resp
            .header("X-Linked-Etag")
            .or_else(|| resp.header("Etag"))
            .map(normalize_etag);
        let size = resp
            .header("X-Linked-Size")
            .or_else(|| resp.header("Content-Length"))
            .and_then(|s| s.parse::<u64>().ok());
        Ok(FileMetadata {
            commit_hash: resp.header("X-Repo-Commit").map(str::to_owned),
            etag,
            location: location.unwrap_or_else(|| url.to_owned()),
            size,
        })
    }

    /// `snapshot(from:revision:matching:progressHandler:)` (HubApi.swift:523-604). Returns the local repo
    /// location. `progress` receives `Progress.fractionCompleted` (files done + current file fraction).
    /// A cancelled `cancel` token after a file ends the loop early without error (Swift `Task.isCancelled`).
    pub(crate) fn snapshot(
        &self,
        repo: &Repo,
        globs: &[&str],
        progress: &(dyn Fn(f64) + Sync),
        cancel: Option<&CancelToken>,
    ) -> Result<PathBuf, HubError> {
        let owned_cancel = CancelToken::new();
        let cancel = cancel.unwrap_or(&owned_cancel);
        let repo_destination = self.local_repo_location(repo);
        let repo_metadata_destination = repo_destination
            .join(".cache")
            .join("huggingface")
            .join("download");

        if netmon::should_use_offline_mode() {
            return offline_snapshot(&repo_destination, &repo_metadata_destination);
        }

        let filenames = self.get_filenames(repo, globs, cancel)?;
        let total = filenames.len().max(1) as f64;
        for (i, filename) in filenames.iter().enumerate() {
            let file_progress = |f: f64| progress((i as f64 + f.clamp(0.0, 1.0)) / total);
            self.download_file(
                repo,
                &repo_destination,
                &repo_metadata_destination,
                filename,
                &file_progress,
                cancel,
            )?;
            if cancel.is_cancelled() {
                return Ok(repo_destination);
            }
            progress((i + 1) as f64 / total);
        }
        progress(if filenames.is_empty() { 0.0 } else { 1.0 });
        Ok(repo_destination)
    }

    /// `HubFileDownloader.download(progressHandler:)` (HubApi.swift:446-519).
    fn download_file(
        &self,
        repo: &Repo,
        repo_destination: &Path,
        repo_metadata_destination: &Path,
        relative_filename: &str,
        progress: &(dyn Fn(f64) + Sync),
        cancel: &CancelToken,
    ) -> Result<PathBuf, HubError> {
        let source = format!(
            "{}/{}/resolve/{REVISION}/{}",
            self.endpoint,
            repo.id,
            encode_path(relative_filename)
        );
        let destination = repo_destination.join(relative_filename);
        // Serialize concurrent downloads of the same file in this process (e.g. a model-card download and
        // a load of the same variant). Swift's FileHandle writes at its own offsets, so two concurrent
        // downloaders write identical bytes; our append-mode resume would duplicate them instead.
        let _file_lock = PathLock::acquire(&destination);
        let metadata_destination =
            repo_metadata_destination.join(format!("{relative_filename}.metadata"));
        let downloaded = destination.exists();

        let local = read_download_metadata(&metadata_destination)?;
        let remote = self.get_file_metadata(&source, cancel)?;

        let local_commit = local.as_ref().map(|m| m.commit_hash.as_str()).unwrap_or("");
        let remote_commit = remote.commit_hash.as_deref().unwrap_or("");
        if is_hex_hash(remote_commit, COMMIT_HASH_PATTERN_LEN)
            && downloaded
            && local.is_some()
            && local_commit == remote_commit
        {
            return Ok(destination);
        }

        let (Some(remote_commit), Some(remote_etag), Some(remote_size)) =
            (remote.commit_hash.clone(), remote.etag.clone(), remote.size)
        else {
            return Err(HubError::InvalidMetadataError(
                "File metadata must have been retrieved from server".into(),
            ));
        };
        if remote.location.is_empty() {
            return Err(HubError::InvalidMetadataError(
                "File metadata must have been retrieved from server".into(),
            ));
        }

        if downloaded {
            if local.as_ref().is_some_and(|m| m.etag == remote_etag) {
                write_download_metadata(&remote_commit, &remote_etag, &metadata_destination)?;
                return Ok(destination);
            }
            if is_hex_hash(&remote_etag, SHA256_PATTERN_LEN)
                && compute_file_hash(&destination)? == remote_etag
            {
                write_download_metadata(&remote_commit, &remote_etag, &metadata_destination)?;
                return Ok(destination);
            }
        }

        let incomplete =
            repo_metadata_destination.join(format!("{relative_filename}.{remote_etag}.incomplete"));
        prepare_cache_destination(&incomplete)?;
        self.download_resumable(
            &source,
            &destination,
            &incomplete,
            remote_size,
            progress,
            cancel,
        )?;
        write_download_metadata(&remote_commit, &remote_etag, &metadata_destination)?;
        Ok(destination)
    }

    /// `Downloader.setUpDownload` + `httpGet(request:tempFile:numRetries:)` (Downloader.swift:97-292):
    /// resume from the incomplete file's size with `Range`; transport errors before any byte arrived
    /// (Swift: `session.bytes(for:)` throwing outside the retry `do`) fail at once; errors mid-stream retry
    /// after 1 s with a budget of 5 that resets after every 10 MiB written; verify the final size; move
    /// into place. Unlike Swift (which resends its stale `Range`), each retry recomputes `Range` from the
    /// bytes actually on disk.
    fn download_resumable(
        &self,
        source: &str,
        destination: &Path,
        incomplete: &Path,
        expected_size: u64,
        progress: &(dyn Fn(f64) + Sync),
        cancel: &CancelToken,
    ) -> Result<(), HubError> {
        // A leftover larger than the file can never resume (416 forever); start it over.
        if file_size(incomplete) > expected_size {
            std::fs::write(incomplete, b"").map_err(|e| HubError::FileSystem(e.to_string()))?;
        }
        let mut retries_left = DOWNLOAD_RETRIES;
        loop {
            let resume = file_size(incomplete);
            let mut headers = self.auth_headers();
            if resume > 0 {
                headers.push(("Range".into(), format!("bytes={resume}-")));
            }
            progress(if expected_size > 0 {
                resume as f64 / expected_size as f64
            } else {
                0.0
            });
            let received = AtomicU64::new(0);
            let on_bytes = |got: u64, _total: Option<u64>| {
                received.store(got, Ordering::Relaxed);
                if expected_size > 0 {
                    progress((resume + got) as f64 / expected_size as f64);
                }
            };
            match http::download_append(
                source,
                &headers,
                incomplete,
                Some(DOWNLOAD_TIMEOUT),
                &on_bytes,
                cancel,
            ) {
                Ok(_) => break,
                Err(HttpError::Cancelled) => return Err(HubError::Cancelled),
                // Non-2xx → `DownloadError.unexpectedError`.
                Err(HttpError::Status(_)) => return Err(HubError::UnexpectedError),
                Err(HttpError::Network { code, message }) => {
                    let got = received.load(Ordering::Relaxed);
                    if got == 0 {
                        return Err(HubError::Network { code, message });
                    }
                    if got >= DOWNLOAD_CHUNK_SIZE {
                        retries_left = DOWNLOAD_RETRIES;
                    }
                    if retries_left == 0 {
                        return Err(HubError::Network { code, message });
                    }
                    retries_left -= 1;
                    std::thread::sleep(Duration::from_secs(1));
                    if cancel.is_cancelled() {
                        return Err(HubError::Cancelled);
                    }
                }
                Err(e) => return Err(HubError::FileSystem(http_error_message(&e))),
            }
        }
        if file_size(incomplete) != expected_size {
            return Err(HubError::UnexpectedError);
        }
        if cancel.is_cancelled() {
            return Err(HubError::Cancelled);
        }
        move_downloaded_file(incomplete, destination)
    }
}

/// The offline branch of `snapshot` (HubApi.swift:533-563): every visible regular file under the repo
/// must have metadata, and LFS files (sha256 etag) must hash to it.
fn offline_snapshot(
    repo_destination: &Path,
    repo_metadata_destination: &Path,
) -> Result<PathBuf, HubError> {
    if !repo_destination.exists() {
        return Err(HubError::OfflineModeError(
            "Repository not available locally".into(),
        ));
    }
    let files = visible_regular_files(repo_destination);
    if files.is_empty() {
        return Err(HubError::OfflineModeError(
            "No files available locally for this repository".into(),
        ));
    }
    for file in files {
        let rel = file.strip_prefix(repo_destination).unwrap_or(&file);
        let metadata_path = PathBuf::from(format!(
            "{}.metadata",
            repo_metadata_destination.join(rel).display()
        ));
        let Some(local) = read_download_metadata(&metadata_path)? else {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(HubError::OfflineModeError(format!(
                "Metadata not available for {name}"
            )));
        };
        if is_hex_hash(&local.etag, SHA256_PATTERN_LEN) && compute_file_hash(&file)? != local.etag {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(HubError::FileIntegrityError(format!(
                "Hash mismatch for {name}"
            )));
        }
    }
    Ok(repo_destination.to_path_buf())
}

/// `FileManager.getFileUrls(at:)` with `.skipsHiddenFiles` (HubApi.swift:902-930).
fn visible_regular_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => out.extend(visible_regular_files(&path)),
            Ok(t) if t.is_file() => out.push(path),
            _ => {}
        }
    }
    out
}

/// `readDownloadMetadata(metadataPath:)` (HubApi.swift:306-348): an unreadable/invalid file is removed and
/// treated as missing.
fn read_download_metadata(path: &Path) -> Result<Option<LocalMetadata>, HubError> {
    if !path.exists() {
        return Ok(None);
    }
    let parsed = std::fs::read_to_string(path).ok().and_then(|contents| {
        // `components(separatedBy: .newlines)`
        let lines: Vec<&str> = contents
            .split([
                '\n', '\r', '\u{2028}', '\u{2029}', '\u{0085}', '\u{000B}', '\u{000C}',
            ])
            .collect();
        if lines.len() < 3 {
            return None;
        }
        lines[2].trim().parse::<f64>().ok()?;
        Some(LocalMetadata {
            commit_hash: lines[0].trim().to_owned(),
            etag: lines[1].trim().to_owned(),
        })
    });
    match parsed {
        Some(m) => Ok(Some(m)),
        None => {
            std::fs::remove_file(path).map_err(|e| {
                HubError::InvalidMetadataError(format!(
                    "Could not remove corrupted metadata file: {e}"
                ))
            })?;
            Ok(None)
        }
    }
}

/// `writeDownloadMetadata` (HubApi.swift:388-396): `"<commit>\n<etag>\n<timeIntervalSince1970>\n"`.
fn write_download_metadata(commit: &str, etag: &str, path: &Path) -> Result<(), HubError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let content = format!("{commit}\n{etag}\n{now}\n");
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // `atomically: true` → write a sibling temp file, then rename.
        // Unique per write (threads of one process may write the same metadata concurrently).
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let tmp = path.with_extension(format!(
            "metadata.tmp{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&tmp, content.as_bytes())?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        HubError::FileWriteError(format!(
            "Failed to write metadata to {}: {e}",
            path.display()
        ))
    })
}

/// `prepareCacheDestination` (HubApi.swift:434-440).
fn prepare_cache_destination(incomplete: &Path) -> Result<(), HubError> {
    let io = || -> std::io::Result<()> {
        if let Some(parent) = incomplete.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if !incomplete.exists() {
            std::fs::write(incomplete, b"")?;
        }
        Ok(())
    };
    io().map_err(|e| HubError::FileSystem(e.to_string()))
}

/// `FileManager.moveDownloadedFile` (Downloader.swift:349-358).
fn move_downloaded_file(src: &Path, dst: &Path) -> Result<(), HubError> {
    let io = || -> std::io::Result<()> {
        if dst.exists() {
            if dst.is_dir() {
                std::fs::remove_dir_all(dst)?
            } else {
                std::fs::remove_file(dst)?
            }
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(src, dst)
    };
    io().map_err(|e| HubError::FileSystem(e.to_string()))
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// `isValidHash(hash:pattern:)` for `^[0-9a-f]{40}$` / `^[0-9a-f]{64}$`.
fn is_hex_hash(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `normalizeEtag`: drop a `W/` prefix, then trim quotes.
fn normalize_etag(etag: &str) -> String {
    etag.strip_prefix("W/")
        .unwrap_or(etag)
        .trim_matches('"')
        .to_owned()
}

#[repr(C)]
struct CcSha256Ctx {
    count: [u32; 2],
    hash: [u32; 8],
    wbuf: [u32; 16],
}

unsafe extern "C" {
    fn CC_SHA256_Init(c: *mut CcSha256Ctx) -> c_int;
    fn CC_SHA256_Update(c: *mut CcSha256Ctx, data: *const u8, len: u32) -> c_int;
    fn CC_SHA256_Final(md: *mut u8, c: *mut CcSha256Ctx) -> c_int;
    #[link_name = "fnmatch"]
    fn libc_fnmatch(pattern: *const c_char, string: *const c_char, flags: c_int) -> c_int;
}

/// `computeFileHash(file:)` (HubApi.swift:356-386): SHA-256 in 1 MiB chunks, lowercase hex.
pub(crate) fn compute_file_hash(path: &Path) -> Result<String, HubError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut f = std::fs::File::open(path).map_err(|_| HubError::FileNotFound(name))?;
    let mut ctx = CcSha256Ctx {
        count: [0; 2],
        hash: [0; 8],
        wbuf: [0; 16],
    };
    unsafe { CC_SHA256_Init(&mut ctx) };
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        unsafe { CC_SHA256_Update(&mut ctx, buf.as_ptr(), n as u32) };
    }
    let mut md = [0u8; 32];
    unsafe { CC_SHA256_Final(md.as_mut_ptr(), &mut ctx) };
    Ok(md.iter().map(|b| format!("{b:02x}")).collect())
}

/// `[String].matching(glob:)` = `fnmatch(glob, name, 0) == 0`.
fn fnmatch(glob: &str, name: &str) -> bool {
    let (Ok(g), Ok(n)) = (CString::new(glob), CString::new(name)) else {
        return false;
    };
    unsafe { libc_fnmatch(g.as_ptr(), n.as_ptr(), 0) == 0 }
}

/// `HubApi.hfTokenFromEnv()` (HubApi.swift:109-138).
fn hf_token_from_env() -> Option<String> {
    let env = |k: &str| std::env::var(k).ok();
    let read = |p: PathBuf| std::fs::read_to_string(p).ok();
    let expand = |p: String| -> PathBuf {
        match p.strip_prefix("~") {
            Some(rest) => PathBuf::from(format!(
                "{}{rest}",
                std::env::var("HOME").unwrap_or_default()
            )),
            None => PathBuf::from(p),
        }
    };
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let candidates: [Box<dyn Fn() -> Option<String>>; 6] = [
        Box::new(|| env("HF_TOKEN")),
        Box::new(|| env("HUGGING_FACE_HUB_TOKEN")),
        Box::new(|| env("HF_TOKEN_PATH").and_then(|p| read(expand(p)))),
        Box::new(|| env("HF_HOME").and_then(|p| read(expand(p).join("token")))),
        Box::new(|| read(home.join(".cache/huggingface/token"))),
        Box::new(|| read(home.join(".huggingface/token"))),
    ];
    candidates
        .iter()
        .filter_map(|c| c())
        .find(|t| !t.is_empty())
}

fn last_path_component(url: &str) -> String {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned()
}

/// `URL.appending(path:)` percent-encodes characters not allowed in a path.
fn encode_path(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for b in p.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b'/'
            | b'!'
            | b'$'
            | b'&'
            | b'\''
            | b'('
            | b')'
            | b'*'
            | b'+'
            | b','
            | b';'
            | b'='
            | b':'
            | b'@' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn network_error(e: HttpError) -> HubError {
    match e {
        HttpError::Cancelled => HubError::Cancelled,
        HttpError::Network { code, message } => HubError::Network { code, message },
        e => HubError::Network {
            code: -1,
            message: http_error_message(&e),
        },
    }
}

fn http_error_message(e: &HttpError) -> String {
    match e {
        HttpError::Network { message, .. } => message.clone(),
        HttpError::Status(s) => format!("HTTP error with status code: {s}"),
        HttpError::Cancelled => "cancelled".into(),
        HttpError::Io(m) | HttpError::Url(m) => m.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whisperkit_globs_match_like_fnmatch() {
        assert!(fnmatch(
            "*openai_whisper-small/*",
            "openai_whisper-small/AudioEncoder.mlmodelc/weights/weight.bin"
        ));
        assert!(!fnmatch(
            "*openai_whisper-small/*",
            "openai_whisper-small.en/config.json"
        ));
        assert!(fnmatch(
            "*openai_whisper-small/*",
            "distil-whisper_openai_whisper-small/config.json"
        ));
        assert!(fnmatch("config.json", "config.json"));
        assert!(!fnmatch("config.json", "sub/config.json"));
    }

    #[test]
    fn etag_and_hash_helpers() {
        assert_eq!(normalize_etag("W/\"abc\""), "abc");
        assert_eq!(normalize_etag("\"abc\""), "abc");
        assert!(is_hex_hash(&"a".repeat(40), 40));
        assert!(!is_hex_hash(&"A".repeat(40), 40));
        assert_eq!(encode_path("a b/c.json"), "a%20b/c.json");
    }

    #[test]
    fn metadata_roundtrip_and_corrupt_removal() {
        let dir = std::env::temp_dir().join(format!("ember-whisper-hub-{}", std::process::id()));
        let p = dir.join("x/y.bin.metadata");
        write_download_metadata(&"0".repeat(40), "etag1", &p).unwrap();
        let m = read_download_metadata(&p).unwrap().unwrap();
        assert_eq!(m.commit_hash, "0".repeat(40));
        assert_eq!(m.etag, "etag1");
        std::fs::write(&p, "only-one-line").unwrap();
        assert!(read_download_metadata(&p).unwrap().is_none());
        assert!(!p.exists());
        let f = dir.join("hash.txt");
        std::fs::write(&f, b"abc").unwrap();
        assert_eq!(
            compute_file_hash(&f).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

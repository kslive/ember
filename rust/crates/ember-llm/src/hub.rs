//! `HubFetch` (`Services/Summary/ModelIO.swift:11-55`) + `isDownloaded`
//! (`SummaryService.swift:43-47`). Downloads land in `ember_platform::paths::mlx_model_dir(repo)`
//! (the caller passes that directory).
//!
//! Rust-port additions: an optional pinned `revision` (commit sha; listing via
//! `/api/models/<repo>/revision/<sha>`, files via `resolve/<sha>/`) so a third-party repo
//! cannot swap weights under a catalog entry, and integrity checks of every transferred file
//! against the listing (byte size; SHA-256 of LFS files).
use crate::LlmError;
use ember_platform::http::{self, CancelToken, HttpError, Request};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// Production Hugging Face endpoint.
pub const HF_ENDPOINT: &str = "https://huggingface.co";

/// One repo file from `GET /api/models/<repo>?blobs=true`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct RepoFile {
    pub rfilename: String,
    pub size: Option<i64>,
    /// Present for LFS-tracked files (weights, large tokenizers).
    #[serde(default)]
    pub lfs: Option<LfsInfo>,
}

/// `lfs` object of a listing entry: SHA-256 (hex) of the file content.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct LfsInfo {
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
struct RepoInfo {
    /// Commit the listing was resolved at.
    #[serde(default)]
    sha: Option<String>,
    siblings: Vec<RepoFile>,
}

/// Swift surfaces `error.localizedDescription` only (no NSURLError code suffix).
fn http_err(e: HttpError) -> LlmError {
    match e {
        HttpError::Cancelled => LlmError::Cancelled,
        HttpError::Network { message, .. } => LlmError::Http(message),
        HttpError::Io(m) | HttpError::Url(m) => LlmError::Http(m),
        HttpError::Status(_) => LlmError::BadServerResponse,
    }
}

/// Drops dotfiles and README* (case-insensitive) — `HubFetch.files` filter.
pub fn filter_files(files: Vec<RepoFile>) -> Vec<RepoFile> {
    files
        .into_iter()
        .filter(|f| !f.rfilename.starts_with('.') && !f.rfilename.to_lowercase().starts_with("readme"))
        .collect()
}

fn listing_url(endpoint: &str, repo: &str, revision: Option<&str>) -> String {
    match revision {
        Some(rev) => format!("{endpoint}/api/models/{repo}/revision/{rev}?blobs=true"),
        None => format!("{endpoint}/api/models/{repo}?blobs=true"),
    }
}

fn file_url(endpoint: &str, repo: &str, revision: Option<&str>, file: &str) -> String {
    format!("{endpoint}/{repo}/resolve/{}/{file}", revision.unwrap_or("main"))
}

/// `HubFetch.files(repo:)` (no status check: a non-JSON body fails decoding, like Swift).
/// With a pinned `revision` the listing must report exactly that commit.
pub fn files(repo: &str, revision: Option<&str>, cancel: &CancelToken) -> Result<Vec<RepoFile>, LlmError> {
    files_at(HF_ENDPOINT, repo, revision, cancel)
}

fn files_at(endpoint: &str, repo: &str, revision: Option<&str>, cancel: &CancelToken) -> Result<Vec<RepoFile>, LlmError> {
    let url = listing_url(endpoint, repo, revision);
    let resp = http::send_cancellable(Request::get(url), cancel).map_err(http_err)?;
    let info: RepoInfo = serde_json::from_slice(&resp.body).map_err(|e| decoding_error(&e))?;
    if let Some(rev) = revision
        && info.sha.as_deref() != Some(rev)
    {
        return Err(LlmError::Http(format!(
            "The model listing is for revision {}, expected {rev}.",
            info.sha.as_deref().unwrap_or("(none)")
        )));
    }
    Ok(filter_files(info.siblings))
}

/// `DecodingError.localizedDescription`: keyNotFound/valueNotFound → "…it is missing.",
/// typeMismatch/dataCorrupted → "…isn’t in the correct format."
fn decoding_error(e: &serde_json::Error) -> LlmError {
    let msg = e.to_string();
    if msg.starts_with("missing field") || msg.starts_with("invalid type: null") {
        LlmError::Http("The data couldn’t be read because it is missing.".into())
    } else {
        LlmError::Http("The data couldn’t be read because it isn’t in the correct format.".into())
    }
}

/// Foundation-style text for a failed `createDirectory` / `moveItem` of `path`.
fn file_error(path: &Path, e: std::io::Error) -> LlmError {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    LlmError::Http(match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            format!("You don’t have permission to save the file “{name}” in the folder “{folder}”.")
        }
        std::io::ErrorKind::StorageFull => {
            format!("The file “{name}” couldn’t be saved because there isn’t enough space.")
        }
        _ => format!("The file “{name}” couldn’t be saved in the folder “{folder}”."),
    })
}

fn sha256_hex(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The transferred file `tmp` matches the listing entry: byte size, and SHA-256 for LFS files.
fn verify(tmp: &Path, file: &RepoFile) -> Result<(), LlmError> {
    let corrupted = || LlmError::Http(format!("The downloaded file “{}” is corrupted.", file.rfilename));
    let len = std::fs::metadata(tmp).map_err(|_| corrupted())?.len();
    if let Some(size) = file.size
        && len as i64 != size
    {
        return Err(corrupted());
    }
    if let Some(lfs) = &file.lfs
        && !sha256_hex(tmp).map_err(|_| corrupted())?.eq_ignore_ascii_case(&lfs.sha256)
    {
        return Err(corrupted());
    }
    Ok(())
}

/// `HubFetch.download(repo:into:)`: sequential; skips files whose on-disk size equals the
/// listed size; requires HTTP 200; creates parent dirs; replaces the destination.
/// Cancellation is checked before each file (`Task.checkCancellation()`) and aborts the
/// in-flight transfer. `revision`: pinned commit (see module docs), `None` = `main`.
/// Every transferred file is verified against the listing before it enters `dir`.
///
/// `in_flight(bytes)` reports the bytes written so far for the file being transferred (it
/// lives in a temp file outside `dir` until complete) and `0` once that file is in `dir`.
/// Deliberate fix (PLAN.md §9): Swift's progress poll counts only `dir`, so a single-file
/// 1 GB model sat at "2 / 1000 MB · 0%" for the whole transfer and looked frozen.
pub fn download(
    repo: &str,
    revision: Option<&str>,
    dir: &Path,
    cancel: &CancelToken,
    in_flight: &(dyn Fn(u64) + Sync),
) -> Result<(), LlmError> {
    download_from(HF_ENDPOINT, repo, revision, dir, cancel, in_flight)
}

/// [`download`] against another Hub-compatible endpoint (tests: a local mock server).
pub fn download_from(
    endpoint: &str,
    repo: &str,
    revision: Option<&str>,
    dir: &Path,
    cancel: &CancelToken,
    in_flight: &(dyn Fn(u64) + Sync),
) -> Result<(), LlmError> {
    std::fs::create_dir_all(dir).map_err(|e| file_error(dir, e))?;
    for file in files_at(endpoint, repo, revision, cancel)? {
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }
        let dest = dir.join(&file.rfilename);
        if let Some(size) = file.size
            && let Ok(meta) = std::fs::metadata(&dest)
            && meta.len() as i64 == size
        {
            continue;
        }
        let src = file_url(endpoint, repo, revision, &file.rfilename);
        let result = http::download_any_status(&src, &[], &|written, _| in_flight(written), cancel);
        in_flight(0);
        let (tmp, status) = result.map_err(http_err)?;
        if status != 200 {
            let _ = std::fs::remove_file(&tmp);
            return Err(LlmError::BadServerResponse);
        }
        if let Err(e) = verify(&tmp, &file) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| file_error(parent, e))?;
        }
        let _ = std::fs::remove_file(&dest);
        if std::fs::rename(&tmp, &dest).is_err() {
            // `moveItem` across volumes = copy + delete.
            let copied = std::fs::copy(&tmp, &dest);
            let _ = std::fs::remove_file(&tmp);
            copied.map_err(|e| file_error(&dest, e))?;
        }
    }
    Ok(())
}

/// `isDownloaded`: the top-level listing contains `config.json` and any `*.safetensors`.
pub fn is_downloaded(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.iter().any(|n| n == "config.json") && names.iter().any(|n| n.ends_with(".safetensors"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn f(n: &str) -> RepoFile {
        RepoFile { rfilename: n.into(), size: None, lfs: None }
    }

    #[test]
    fn filters_dotfiles_and_readme() {
        let kept = filter_files(vec![f(".gitattributes"), f("README.md"), f("readme.txt"), f("config.json"), f("sub/README.md")]);
        assert_eq!(kept, vec![f("config.json"), f("sub/README.md")]);
    }

    #[test]
    fn parses_listing() {
        let body = r#"{"id":"x","sha":"abc","siblings":[{"rfilename":"config.json","size":937},{"rfilename":"model.safetensors"},
            {"rfilename":"w.safetensors","size":5,"lfs":{"sha256":"ff","size":5,"pointerSize":134}}]}"#;
        let info: RepoInfo = serde_json::from_str(body).unwrap();
        assert_eq!(info.sha.as_deref(), Some("abc"));
        assert_eq!(info.siblings[0].size, Some(937));
        assert_eq!(info.siblings[1].size, None);
        assert_eq!(info.siblings[2].lfs, Some(LfsInfo { sha256: "ff".into() }));
    }

    #[test]
    fn pinned_urls() {
        let rev = Some("8b028531cd856d0b558c0c26d273dc298b4bc3a4");
        assert_eq!(
            listing_url(HF_ENDPOINT, "o/r", rev),
            "https://huggingface.co/api/models/o/r/revision/8b028531cd856d0b558c0c26d273dc298b4bc3a4?blobs=true"
        );
        assert_eq!(
            file_url(HF_ENDPOINT, "o/r", rev, "config.json"),
            "https://huggingface.co/o/r/resolve/8b028531cd856d0b558c0c26d273dc298b4bc3a4/config.json"
        );
        assert_eq!(listing_url(HF_ENDPOINT, "o/r", None), "https://huggingface.co/api/models/o/r?blobs=true");
        assert_eq!(file_url(HF_ENDPOINT, "o/r", None, "a/b.json"), "https://huggingface.co/o/r/resolve/main/a/b.json");
    }

    #[test]
    fn is_downloaded_requires_config_and_safetensors() {
        let dir = std::env::temp_dir().join(format!("ember-llm-hub-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_downloaded(&dir));
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        assert!(!is_downloaded(&dir));
        std::fs::write(dir.join("model.safetensors"), "").unwrap();
        assert!(is_downloaded(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn listing_errors_use_swift_decoding_text() {
        let missing = serde_json::from_str::<RepoInfo>("{}").unwrap_err();
        assert_eq!(decoding_error(&missing).to_string(), "The data couldn’t be read because it is missing.");
        let bad = serde_json::from_str::<RepoInfo>("<html>").unwrap_err();
        assert_eq!(decoding_error(&bad).to_string(), "The data couldn’t be read because it isn’t in the correct format.");
    }

    fn sha256_of(data: &[u8]) -> String {
        Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Minimal Hub: serves `routes[path]` with 200, anything else 404; records request paths.
    fn mock_hub(routes: HashMap<String, Vec<u8>>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                log.lock().unwrap().push(path.clone());
                let (status, body) = match routes.get(&path) {
                    Some(b) => ("200 OK", b.clone()),
                    None => ("404 Not Found", b"not found".to_vec()),
                };
                let mut s = stream;
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        (format!("http://{addr}"), seen)
    }

    const REV: &str = "8b028531cd856d0b558c0c26d273dc298b4bc3a4";

    fn listing(sha: &str, weights: &[u8], lfs_sha: &str, weights_size: usize) -> Vec<u8> {
        serde_json::json!({
            "sha": sha,
            "siblings": [
                {"rfilename": ".gitattributes", "size": 3},
                {"rfilename": "config.json", "size": 2},
                {"rfilename": "model.safetensors", "size": weights_size,
                 "lfs": {"sha256": lfs_sha, "size": weights.len(), "pointerSize": 134}},
            ]
        })
        .to_string()
        .into_bytes()
    }

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ember-llm-hub-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn pinned_download_uses_revision_and_verifies_files() {
        let weights = b"pinned weights".to_vec();
        let routes = HashMap::from([
            (format!("/api/models/o/r/revision/{REV}?blobs=true"), listing(REV, &weights, &sha256_of(&weights), weights.len())),
            (format!("/o/r/resolve/{REV}/config.json"), b"{}".to_vec()),
            (format!("/o/r/resolve/{REV}/model.safetensors"), weights.clone()),
            // `main` moved on to different weights: must never be requested.
            ("/o/r/resolve/main/model.safetensors".into(), b"swapped".to_vec()),
        ]);
        let (endpoint, seen) = mock_hub(routes);
        let dir = tmp_dir("ok");
        download_from(&endpoint, "o/r", Some(REV), &dir, &CancelToken::new(), &|_| {}).unwrap();
        assert_eq!(std::fs::read(dir.join("model.safetensors")).unwrap(), weights);
        assert_eq!(std::fs::read(dir.join("config.json")).unwrap(), b"{}");
        assert!(!dir.join(".gitattributes").exists());
        let seen = seen.lock().unwrap().clone();
        assert!(seen.iter().all(|p| p.contains(REV)), "{seen:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pinned_download_rejects_swapped_or_truncated_content() {
        let weights = b"pinned weights".to_vec();
        let good_sha = sha256_of(&weights);
        let listing_path = format!("/api/models/o/r/revision/{REV}?blobs=true");
        let cases: Vec<(&str, Vec<u8>, Vec<u8>)> = vec![
            // Same size, different bytes → SHA-256 mismatch.
            ("hash", listing(REV, &weights, &good_sha, weights.len()), b"swapped weight".to_vec()),
            // Truncated transfer → size mismatch.
            ("size", listing(REV, &weights, &good_sha, weights.len()), b"pinned".to_vec()),
            // Listing resolved at another commit.
            ("rev", listing("0000000000000000000000000000000000000000", &weights, &good_sha, weights.len()), weights.clone()),
        ];
        for (tag, list, served) in cases {
            let routes = HashMap::from([
                (listing_path.clone(), list),
                (format!("/o/r/resolve/{REV}/config.json"), b"{}".to_vec()),
                (format!("/o/r/resolve/{REV}/model.safetensors"), served),
            ]);
            let (endpoint, _) = mock_hub(routes);
            let dir = tmp_dir(tag);
            let err = download_from(&endpoint, "o/r", Some(REV), &dir, &CancelToken::new(), &|_| {}).unwrap_err();
            match tag {
                "rev" => assert!(err.to_string().contains("expected 8b028531"), "{err}"),
                _ => assert_eq!(err.to_string(), "The downloaded file “model.safetensors” is corrupted."),
            }
            assert!(!dir.join("model.safetensors").exists(), "{tag}: rejected file must not land in the model dir");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn unpinned_download_uses_main() {
        let routes = HashMap::from([
            ("/api/models/o/r?blobs=true".to_string(), br#"{"siblings":[{"rfilename":"config.json","size":2}]}"#.to_vec()),
            ("/o/r/resolve/main/config.json".to_string(), b"{}".to_vec()),
        ]);
        let (endpoint, seen) = mock_hub(routes);
        let dir = tmp_dir("main");
        download_from(&endpoint, "o/r", None, &dir, &CancelToken::new(), &|_| {}).unwrap();
        assert_eq!(std::fs::read(dir.join("config.json")).unwrap(), b"{}");
        assert_eq!(seen.lock().unwrap().as_slice(), ["/api/models/o/r?blobs=true", "/o/r/resolve/main/config.json"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! `HubFetch` (`Services/Summary/ModelIO.swift:11-55`) + `isDownloaded`
//! (`SummaryService.swift:43-47`). Downloads land in `ember_platform::paths::mlx_model_dir(repo)`
//! (the caller passes that directory).
use crate::LlmError;
use ember_platform::http::{self, CancelToken, HttpError, Request};
use serde::Deserialize;
use std::path::Path;

/// One repo file from `GET /api/models/<repo>?blobs=true`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct RepoFile {
    pub rfilename: String,
    pub size: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RepoInfo {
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

/// `HubFetch.files(repo:)` (no status check: a non-JSON body fails decoding, like Swift).
pub fn files(repo: &str, cancel: &CancelToken) -> Result<Vec<RepoFile>, LlmError> {
    let url = format!("https://huggingface.co/api/models/{repo}?blobs=true");
    let resp = http::send_cancellable(Request::get(url), cancel).map_err(http_err)?;
    let info: RepoInfo = serde_json::from_slice(&resp.body).map_err(|e| decoding_error(&e))?;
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

/// `HubFetch.download(repo:into:)`: sequential; skips files whose on-disk size equals the
/// listed size; requires HTTP 200; creates parent dirs; replaces the destination.
/// Cancellation is checked before each file (`Task.checkCancellation()`) and aborts the
/// in-flight transfer.
///
/// `in_flight(bytes)` reports the bytes written so far for the file being transferred (it
/// lives in a temp file outside `dir` until complete) and `0` once that file is in `dir`.
/// Deliberate fix (PLAN.md §9): Swift's progress poll counts only `dir`, so a single-file
/// 1 GB model sat at "2 / 1000 MB · 0%" for the whole transfer and looked frozen.
pub fn download(repo: &str, dir: &Path, cancel: &CancelToken, in_flight: &(dyn Fn(u64) + Sync)) -> Result<(), LlmError> {
    std::fs::create_dir_all(dir).map_err(|e| file_error(dir, e))?;
    for file in files(repo, cancel)? {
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
        let src = format!("https://huggingface.co/{repo}/resolve/main/{}", file.rfilename);
        let result = http::download_any_status(&src, &[], &|written, _| in_flight(written), cancel);
        in_flight(0);
        let (tmp, status) = result.map_err(http_err)?;
        if status != 200 {
            let _ = std::fs::remove_file(&tmp);
            return Err(LlmError::BadServerResponse);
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

    #[test]
    fn filters_dotfiles_and_readme() {
        let f = |n: &str| RepoFile { rfilename: n.into(), size: None };
        let kept = filter_files(vec![f(".gitattributes"), f("README.md"), f("readme.txt"), f("config.json"), f("sub/README.md")]);
        assert_eq!(kept, vec![f("config.json"), f("sub/README.md")]);
    }

    #[test]
    fn parses_listing() {
        let body = r#"{"id":"x","siblings":[{"rfilename":"config.json","size":937},{"rfilename":"model.safetensors"}]}"#;
        let info: RepoInfo = serde_json::from_str(body).unwrap();
        assert_eq!(info.siblings[0].size, Some(937));
        assert_eq!(info.siblings[1].size, None);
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
}

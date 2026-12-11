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

#[derive(Deserialize)]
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
    let info: RepoInfo = serde_json::from_slice(&resp.body).map_err(|e| LlmError::Http(format!("repo listing: {e}")))?;
    Ok(filter_files(info.siblings))
}

/// `HubFetch.download(repo:into:)`: sequential; skips files whose on-disk size equals the
/// listed size; requires HTTP 200; creates parent dirs; replaces the destination.
/// Cancellation is checked before each file (`Task.checkCancellation()`) and aborts the
/// in-flight transfer.
pub fn download(repo: &str, dir: &Path, cancel: &CancelToken) -> Result<(), LlmError> {
    std::fs::create_dir_all(dir)?;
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
        let (tmp, status) = http::download_any_status(&src, &[], &|_, _| {}, cancel).map_err(http_err)?;
        if status != 200 {
            let _ = std::fs::remove_file(&tmp);
            return Err(LlmError::BadServerResponse);
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let _ = std::fs::remove_file(&dest);
        if std::fs::rename(&tmp, &dest).is_err() {
            // `moveItem` across volumes = copy + delete.
            std::fs::copy(&tmp, &dest)?;
            let _ = std::fs::remove_file(&tmp);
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
}

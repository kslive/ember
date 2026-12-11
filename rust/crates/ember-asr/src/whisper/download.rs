//! `WhisperKit.download(variant:downloadBase:...)` (Core/WhisperKit.swift:241-297) and Ember's download
//! progress semantics (TranscriptionService.swift: 0.5 s poller, `min(0.99, dirSize / (sizeMB * 1e6))`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use ember_platform::http::CancelToken;

use super::error::{HubError, WhisperError};
use super::hub::{HubApi, Repo};

/// `WhisperKit.download(from:)` default repo.
pub const DEFAULT_MODEL_REPO: &str = "argmaxinc/whisperkit-coreml";
/// `Constants.defaultRemoteEndpoint`.
pub const DEFAULT_REMOTE_ENDPOINT: &str = "https://huggingface.co";
/// Ember's progress poll interval (`Task.sleep(0.5 s)`).
pub const PROGRESS_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// `WhisperKit.download(variant:downloadBase:useBackgroundSession:false from:repo token:nil endpoint:progressCallback:)`.
///
/// Lists `*<variant>/*` (HF API call), disambiguates with `*openai*<variant>/*` when several folders match,
/// then snapshots every matching file into `<downloadBase>/models/<repo>/`. Returns
/// `<downloadBase>/models/<repo>/<variant folder>`. `progress` gets `Progress.fractionCompleted`; Ember
/// ignores it and polls `dir_size` instead (see [`download_progress`]).
pub fn download(
    variant: &str,
    download_base: &Path,
    progress: &(dyn Fn(f64) + Sync),
    cancel: Option<&CancelToken>,
) -> Result<PathBuf, HubOrWhisper> {
    let hub = HubApi::with_endpoint(download_base.to_path_buf(), Some(DEFAULT_REMOTE_ENDPOINT));
    let owned_cancel = CancelToken::new();
    let cancel = cancel.unwrap_or(&owned_cancel);
    let repo = Repo::model(DEFAULT_MODEL_REPO);
    let mut search = format!("*{variant}/*");
    let files = hub.get_filenames(&repo, &[&search], cancel)?;
    let mut unique = unique_top_level(&files);
    let variant_path = if unique.len() == 1 {
        unique.pop()
    } else {
        search = format!("*openai*{variant}/*");
        let files = hub.get_filenames(&repo, &[&search], cancel)?;
        unique = unique_top_level(&files);
        if unique.len() == 1 {
            unique.pop()
        } else {
            None
        }
    };
    let Some(variant_path) = variant_path else {
        let which = if unique.len() > 1 { "Multiple" } else { "No" };
        return Err(HubOrWhisper::Whisper(WhisperError::ModelsUnavailable(
            format!("{which} models found matching \"{search}\" in {DEFAULT_MODEL_REPO}"),
        )));
    };
    let folder = hub.snapshot(&repo, &[&search], progress, Some(cancel))?;
    Ok(folder.join(variant_path))
}

/// Errors of [`download`]: WhisperKit rethrows Hub errors as-is from `download`, and wraps them in
/// `modelsUnavailable("Model not found…")` only inside `setupModels` (see [`HubOrWhisper::into_setup_error`]).
#[derive(Debug, Clone, PartialEq)]
pub enum HubOrWhisper {
    Hub(HubError),
    Whisper(WhisperError),
}

impl From<HubError> for HubOrWhisper {
    fn from(e: HubError) -> Self {
        HubOrWhisper::Hub(e)
    }
}

impl std::fmt::Display for HubOrWhisper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HubOrWhisper::Hub(e) => write!(f, "{e}"),
            HubOrWhisper::Whisper(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for HubOrWhisper {}

impl HubOrWhisper {
    /// `WhisperKit.setupModels` catch block (WhisperKit.swift:338-345).
    pub fn into_setup_error(self) -> WhisperError {
        let described = match &self {
            HubOrWhisper::Hub(e) => e.swift_description(),
            HubOrWhisper::Whisper(e) => swift_case(e),
        };
        WhisperError::ModelsUnavailable(format!(
            "Model not found. Please check the model or repo name and try again.\nError: {described}"
        ))
    }
}

/// Swift `"\(error)"` of a `WhisperError` case, e.g. `modelsUnavailable("…")`.
fn swift_case(e: &WhisperError) -> String {
    match e {
        WhisperError::ModelsUnavailable(m) => format!("modelsUnavailable({m:?})"),
        other => format!("{other}"),
    }
}

fn unique_top_level(files: &[String]) -> Vec<String> {
    let mut v: Vec<String> = files
        .iter()
        .map(|f| f.split('/').next().unwrap_or("").to_owned())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Ember's progress value for a Whisper download: `min(0.99, dirSize(dir) / (sizeMB * 1_000_000))`.
/// Only completed files count: in-flight bytes live in `<repo>/.cache/huggingface/download/…incomplete`,
/// outside the variant dir, so progress advances file by file (as in 1.7.1).
pub fn download_progress(variant_dir: &Path, size_mb: i64) -> f64 {
    let size = ember_platform::paths::dir_size(variant_dir) as f64;
    (size / (size_mb as f64 * 1_000_000.0)).min(0.99)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_folders() {
        let files = vec![
            "openai_whisper-small/config.json".to_owned(),
            "openai_whisper-small/AudioEncoder.mlmodelc/weights/weight.bin".to_owned(),
        ];
        assert_eq!(
            unique_top_level(&files),
            vec!["openai_whisper-small".to_owned()]
        );
    }

    #[test]
    fn progress_is_capped() {
        let dir =
            std::env::temp_dir().join(format!("ember-whisper-progress-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.bin"), vec![0u8; 2_000_000]).unwrap();
        assert!((download_progress(&dir, 4) - 0.5).abs() < 1e-9);
        assert_eq!(download_progress(&dir, 1), 0.99);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn setup_error_text() {
        let e = HubOrWhisper::Hub(HubError::HttpStatusCode(500)).into_setup_error();
        assert_eq!(
            e.to_string(),
            "Model not found. Please check the model or repo name and try again.\nError: httpStatusCode(500)"
        );
    }
}

//! On-disk locations. Prod values are byte-for-byte those of Ember 1.7.1
//! (`native/Modules/Core/Core/Sources/Models/ModelPaths.swift`, `RecordingEngine.swift:362-376`,
//! `LiveContextEngine.swift:475`, `UpdateEngine.swift:123-127`); the dev flavor swaps the
//! directory name (and keeps MLX models out of the shared `~/Library/Caches/models`).

use std::path::PathBuf;

use objc2_foundation::{NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask};

use crate::flavor::{Flavor, identity};

fn user_dir(kind: NSSearchPathDirectory) -> PathBuf {
    let fm = NSFileManager::defaultManager();
    let url = fm
        .URLsForDirectory_inDomains(kind, NSSearchPathDomainMask::UserDomainMask)
        .firstObject()
        .unwrap_or_else(|| fm.temporaryDirectory());
    url.path().map(|p| PathBuf::from(p.to_string())).unwrap_or_else(std::env::temp_dir)
}

fn ensure(dir: PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `~/Library/Application Support/<dir_name>`, created on access (`ModelPaths.appSupport()`).
pub fn app_support() -> PathBuf {
    ensure(user_dir(NSSearchPathDirectory::ApplicationSupportDirectory).join(identity().dir_name))
}

/// `~/Library/Caches/<dir_name>` (not created on access).
pub fn caches() -> PathBuf {
    user_dir(NSSearchPathDirectory::CachesDirectory).join(identity().dir_name)
}

/// Temporary per-session CAF files; wiped on every launch and quit (`RecordingEngine.recordingsDir()`).
pub fn rec_dir() -> PathBuf {
    caches().join("rec")
}

/// Pre-1.4 recordings folder, also purged by `RecordingEngine.purgeRecordings()`.
pub fn legacy_recordings_dir() -> PathBuf {
    user_dir(NSSearchPathDirectory::ApplicationSupportDirectory)
        .join(identity().dir_name)
        .join("recordings")
}

pub fn db_path() -> PathBuf {
    app_support().join("ember.sqlite")
}

pub fn secrets_dir() -> PathBuf {
    app_support().join("Secrets")
}

pub fn templates_dir() -> PathBuf {
    app_support().join("Templates")
}

pub fn models_root() -> PathBuf {
    app_support().join("models")
}

/// WhisperKit `downloadBase`; WhisperKit appends `models/argmaxinc/whisperkit-coreml/<variant>`.
pub fn whisper_download_base() -> PathBuf {
    app_support()
}

pub fn whisper_variant_dir(variant: &str) -> PathBuf {
    models_root().join("argmaxinc/whisperkit-coreml").join(variant)
}

pub fn gigaam_dir(variant: &str) -> PathBuf {
    models_root().join("gigaam").join(variant)
}

pub fn tinyasr_dir(variant: &str) -> PathBuf {
    models_root().join("tinyasr").join(variant)
}

/// Root of the MLX model folders: `~/Library/Caches/models` in prod (shared, not app-namespaced —
/// kept for models downloaded by earlier versions), `~/Library/Caches/Ember RS/models` in dev.
pub fn mlx_models_root() -> PathBuf {
    match identity().flavor {
        Flavor::Prod => user_dir(NSSearchPathDirectory::CachesDirectory).join("models"),
        Flavor::Dev => caches().join("models"),
    }
}

/// `<mlx_models_root>/<repoId>` (`ModelPaths.mlxModelDir`).
pub fn mlx_model_dir(repo_id: &str) -> PathBuf {
    mlx_models_root().join(repo_id)
}

/// Staging directory of a downloaded OTA update (`UpdateEngine.stagingDir()`).
pub fn pending_update_dir() -> PathBuf {
    app_support().join("PendingUpdate")
}

/// Live-context engine debug log (`LiveContextEngine.swift:475`).
pub fn live_log() -> PathBuf {
    app_support().join("live.log")
}

/// Default export folder when `ember.exportFolder` is unset: `~/Documents/Ember` (prod),
/// `~/Documents/Ember RS` (dev — never the user's real export folder).
pub fn default_export_dir() -> PathBuf {
    user_dir(NSSearchPathDirectory::DocumentDirectory).join(identity().dir_name)
}

/// Recursive byte size of everything under `dir` (download progress, `ModelPaths.dirSize`).
pub fn dir_size(dir: &std::path::Path) -> u64 {
    fn walk(p: &std::path::Path, total: &mut u64) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                walk(&e.path(), total);
            } else {
                *total += md.len();
            }
        }
    }
    let mut total = 0;
    walk(dir, &mut total);
    total
}

/// `~/Library/Application Support/<id.dir_name>` for any identity — NOT created (read-only
/// access to the other flavor's data, e.g. the dev import).
pub fn app_support_of(id: &crate::flavor::Identity) -> PathBuf {
    user_dir(NSSearchPathDirectory::ApplicationSupportDirectory).join(id.dir_name)
}

/// `~/Library/Caches/<id.dir_name>` for any identity (not created).
pub fn caches_of(id: &crate::flavor::Identity) -> PathBuf {
    user_dir(NSSearchPathDirectory::CachesDirectory).join(id.dir_name)
}

/// MLX models root for any identity (not created): prod `~/Library/Caches/models`, dev
/// `~/Library/Caches/Ember RS/models`.
pub fn mlx_models_root_of(id: &crate::flavor::Identity) -> PathBuf {
    match id.flavor {
        Flavor::Prod => user_dir(NSSearchPathDirectory::CachesDirectory).join("models"),
        Flavor::Dev => caches_of(id).join("models"),
    }
}

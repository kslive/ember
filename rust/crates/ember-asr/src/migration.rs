//! Ember 2.0 one-time cleanup after dropping Whisper (PLAN.md §10).
//!
//! Runs on the first launch of 2.0 (guarded by [`WHISPER_REMOVED_KEY`]):
//! 1. `ember.whisperModel` holding an id outside the 2.0 catalog (any `openai_whisper-*`) is
//!    rewritten to [`TranscriptionCatalog::DEFAULT_ID`] (TinyASR). An unset key stays unset (it
//!    already resolves to TinyASR) and GigaAM / TinyASR selections are kept.
//!    `ember.tinyASRLanguage` is NOT touched: Whisper users never saw that picker, so it holds its
//!    default `interface` (= the UI language, en or ru).
//! 2. WhisperKit's re-downloadable model caches under the Application Support root are deleted:
//!    `models/argmaxinc/whisperkit-coreml/` (CoreML models + Hub metadata) and
//!    `models/openai/whisper-*` (tokenizers written by WhisperKit); the `argmaxinc` / `openai`
//!    parents are removed only when left empty. Nothing else is touched.
//!
//! [`TranscriptionService::new`](crate::TranscriptionService::new) runs it before the service scans
//! disk, and starts the TinyASR download when the selection was switched and TinyASR is missing.

use std::fs;
use std::path::{Path, PathBuf};

use ember_core::{SettingsStore, TranscriptionCatalog, prefs};

use crate::service::ModelLocations;

/// `true` once the 2.0 Whisper cleanup ran (never reset).
pub const WHISPER_REMOVED_KEY: &str = "ember.whisperRemoved";

/// What [`drop_whisper`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WhisperMigration {
    /// The stored `ember.whisperModel` before the migration.
    pub previous_model: Option<String>,
    /// The selection was rewritten to TinyASR.
    pub reselected: bool,
    /// Directories that were deleted.
    pub removed: Vec<PathBuf>,
    /// Bytes freed (sum of the deleted directories).
    pub freed_bytes: u64,
}

/// Runs the cleanup once against `prefs::standard()` and `locations.app_support()`. `None` when it
/// already ran.
pub fn drop_whisper(locations: &ModelLocations) -> Option<WhisperMigration> {
    let p = prefs::standard();
    if p.bool(WHISPER_REMOVED_KEY) == Some(true) {
        return None;
    }
    let log = crate::diag::log();
    let mut report = WhisperMigration { previous_model: p.string(SettingsStore::WHISPER_KEY), ..Default::default() };
    if let Some(id) = &report.previous_model
        && TranscriptionCatalog::spec(id).is_none()
    {
        p.set_string(SettingsStore::WHISPER_KEY, TranscriptionCatalog::DEFAULT_ID);
        report.reselected = true;
    }

    let models = locations.app_support().join("models");
    let mut targets = vec![models.join("argmaxinc").join("whisperkit-coreml")];
    if let Ok(rd) = fs::read_dir(models.join("openai")) {
        let mut tokenizers: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("whisper-"))
            .map(|e| e.path())
            .collect();
        tokenizers.sort();
        targets.extend(tokenizers);
    }
    for dir in targets {
        let Ok(meta) = fs::symlink_metadata(&dir) else { continue };
        if !meta.is_dir() {
            continue;
        }
        let size = ember_platform::paths::dir_size(&dir);
        match fs::remove_dir_all(&dir) {
            Ok(()) => {
                report.freed_bytes += size;
                report.removed.push(dir);
            }
            Err(e) => log.error(&format!("whisper cleanup: could not remove {}: {e}", dir.display())),
        }
    }
    for parent in [models.join("argmaxinc"), models.join("openai")] {
        remove_if_empty(&parent);
    }

    p.set_bool(WHISPER_REMOVED_KEY, true);
    log.notice(&format!(
        "whisper cleanup (2.0): previous model={:?} reselected={} removed {} dir(s), {:.1} MB: {:?}",
        report.previous_model,
        report.reselected,
        report.removed.len(),
        report.freed_bytes as f64 / 1e6,
        report.removed
    ));
    Some(report)
}

/// Removes `dir` when it exists and is empty (ignoring a lone `.DS_Store`).
fn remove_if_empty(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let entries: Vec<_> = rd.flatten().map(|e| e.file_name()).collect();
    if entries.iter().all(|n| n == ".DS_Store") {
        let _ = fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ember_core::{MemoryPrefs, PrefsBackend};

    use super::*;
    use crate::segment::uuid_string;

    struct Root(PathBuf);
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn root() -> Root {
        let r = std::env::temp_dir().join(format!("ember-asr-migration-{}", uuid_string()));
        fs::create_dir_all(&r).unwrap();
        Root(r)
    }

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    /// A pre-2.0 Application Support tree: WhisperKit models + tokenizer + the models we keep.
    fn legacy_tree(r: &Path) {
        let wk = r.join("models/argmaxinc/whisperkit-coreml");
        write(&wk.join("openai_whisper-large-v3_turbo/AudioEncoder.mlmodelc/weights/weight.bin"), 1000);
        write(&wk.join("openai_whisper-small/TextDecoder.mlmodelc/model.mil"), 200);
        write(&wk.join(".cache/huggingface/download/openai_whisper-small/config.json.metadata"), 10);
        write(&r.join("models/openai/whisper-large-v3/tokenizer.json"), 50);
        write(&r.join("models/openai/not-whisper/keep.txt"), 5);
        write(&r.join("models/tinyasr/tinyasr-en-ru-uk/en-ru-uk.tzf"), 30);
        write(&r.join("models/gigaam/gigaam-v3-rnnt/tokens.txt"), 3);
        write(&r.join("Ember.sqlite"), 4);
    }

    fn run(stored: Option<&str>, r: &Path) -> (Option<WhisperMigration>, Arc<MemoryPrefs>) {
        let p = Arc::new(MemoryPrefs::new());
        if let Some(id) = stored {
            p.set_string(SettingsStore::WHISPER_KEY, id);
        }
        let out = prefs::with_backend(p.clone(), |_| drop_whisper(&ModelLocations::rooted(r)));
        (out, p)
    }

    #[test]
    fn every_old_whisper_id_moves_to_tinyasr_and_caches_are_deleted() {
        for id in ["openai_whisper-small", "openai_whisper-medium", "openai_whisper-large-v3_turbo"] {
            let r = root();
            legacy_tree(&r.0);
            let (report, p) = run(Some(id), &r.0);
            let report = report.expect("first launch runs");
            assert_eq!(report.previous_model.as_deref(), Some(id));
            assert!(report.reselected);
            assert_eq!(p.string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::TINY_ASR_ID));
            assert_eq!(p.bool(WHISPER_REMOVED_KEY), Some(true));
            assert_eq!(report.freed_bytes, 1000 + 200 + 10 + 50);
            assert!(!r.0.join("models/argmaxinc").exists());
            assert!(!r.0.join("models/openai/whisper-large-v3").exists());
            // Everything else stays.
            assert!(r.0.join("models/openai/not-whisper/keep.txt").exists());
            assert!(r.0.join("models/tinyasr/tinyasr-en-ru-uk/en-ru-uk.tzf").exists());
            assert!(r.0.join("models/gigaam/gigaam-v3-rnnt/tokens.txt").exists());
            assert!(r.0.join("Ember.sqlite").exists());
            assert_eq!(p.string(ember_core::settings::keys::TINY_ASR_LANGUAGE), None, "language untouched");
        }
    }

    #[test]
    fn fresh_install_sets_flag_only() {
        let r = root();
        let (report, p) = run(None, &r.0);
        let report = report.unwrap();
        assert!(!report.reselected);
        assert!(report.removed.is_empty());
        assert_eq!(p.string(SettingsStore::WHISPER_KEY), None);
        assert_eq!(p.bool(WHISPER_REMOVED_KEY), Some(true));
        assert_eq!(fs::read_dir(&r.0).unwrap().count(), 0, "creates nothing");
    }

    #[test]
    fn catalog_selections_are_kept_and_empty_parent_removed() {
        for id in [TranscriptionCatalog::TINY_ASR_ID, TranscriptionCatalog::GIGAAM_ID] {
            let r = root();
            write(&r.0.join("models/argmaxinc/whisperkit-coreml/openai_whisper-small/x.bin"), 9);
            let (report, p) = run(Some(id), &r.0);
            let report = report.unwrap();
            assert!(!report.reselected);
            assert_eq!(p.string(SettingsStore::WHISPER_KEY).as_deref(), Some(id));
            assert_eq!(report.freed_bytes, 9);
            assert!(!r.0.join("models/argmaxinc").exists());
            assert!(!r.0.join("models/openai").exists());
        }
    }

    #[test]
    fn already_migrated_is_a_no_op() {
        let r = root();
        legacy_tree(&r.0);
        let p = Arc::new(MemoryPrefs::new());
        p.set_bool(WHISPER_REMOVED_KEY, true);
        p.set_string(SettingsStore::WHISPER_KEY, "openai_whisper-medium");
        let out = prefs::with_backend(p.clone(), |_| drop_whisper(&ModelLocations::rooted(&r.0)));
        assert!(out.is_none());
        assert_eq!(p.string(SettingsStore::WHISPER_KEY).as_deref(), Some("openai_whisper-medium"));
        assert!(r.0.join("models/argmaxinc/whisperkit-coreml").exists());
    }

    #[test]
    fn second_launch_does_nothing() {
        let r = root();
        legacy_tree(&r.0);
        let p = Arc::new(MemoryPrefs::new());
        p.set_string(SettingsStore::WHISPER_KEY, "openai_whisper-small");
        prefs::with_backend(p.clone(), |_| {
            assert!(drop_whisper(&ModelLocations::rooted(&r.0)).is_some());
            write(&r.0.join("models/argmaxinc/whisperkit-coreml/late/x"), 1);
            assert!(drop_whisper(&ModelLocations::rooted(&r.0)).is_none());
        });
        assert!(r.0.join("models/argmaxinc/whisperkit-coreml/late/x").exists());
    }
}

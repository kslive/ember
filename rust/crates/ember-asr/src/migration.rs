//! Ember 2.0 one-time cleanup after dropping Whisper (PLAN.md §10).
//!
//! Runs on the first launch of 2.0 (guarded by [`WHISPER_REMOVED_KEY`]):
//! 1. `ember.whisperModel` holding an id outside the 2.0 catalog (any `openai_whisper-*`) is
//!    rewritten to [`TranscriptionCatalog::default_id`]: TinyASR on Apple Silicon, GigaAM on Intel
//!    Macs (TinyASR's helper is arm64-only). An onboarded install with the
//!    key unset was on 1.7.1's implicit default (`openai_whisper-large-v3_turbo`; Swift's
//!    `SettingsStore.init` never persists it) and is treated the same way. A never-onboarded
//!    install with the key unset stays unset (it resolves to the default; onboarding picks), and
//!    GigaAM / TinyASR selections are kept.
//!    `ember.tinyASRLanguage` is NOT touched here: Whisper users never saw that picker, so it holds
//!    its default `interface` (= the UI language, en or ru; a former zh UI is pinned to `auto` by
//!    `ember_core::chinese_removal`, matching 1.7.1's auto-detect).
//! 2. WhisperKit's re-downloadable model caches under the Application Support root are deleted:
//!    `models/argmaxinc/whisperkit-coreml/` (CoreML models, Hub metadata, partial downloads) and
//!    `models/openai/whisper-*` (tokenizers written by WhisperKit); the `argmaxinc` / `openai`
//!    parents are removed only when left empty. Nothing else is touched, and nothing is reached
//!    through a symlink: `models`, `argmaxinc`, `openai` and every deleted directory must be real
//!    directories, so a link pointing out of the data root is never followed (it stays as is).
//!
//! [`TranscriptionService::new`](crate::TranscriptionService::new) runs it before the service scans
//! disk, and starts the download of the newly selected model when it is missing.

use std::fs;
use std::path::{Path, PathBuf};

use ember_core::settings::keys;
use ember_core::{SettingsStore, TranscriptionCatalog, prefs};

use crate::service::ModelLocations;

/// `true` once the 2.0 Whisper cleanup ran (never reset).
pub const WHISPER_REMOVED_KEY: &str = "ember.whisperRemoved";

/// What [`drop_whisper`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WhisperMigration {
    /// The stored `ember.whisperModel` before the migration (`None` = unset).
    pub previous_model: Option<String>,
    /// The selection was rewritten to the default model (a stored Whisper id, or an onboarded
    /// install on 1.7.1's implicit Whisper default).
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
    let was_whisper = match &report.previous_model {
        Some(id) => TranscriptionCatalog::spec(id).is_none(),
        // 1.7.1 resolved an unset key to `openai_whisper-large-v3_turbo`; onboarding cannot finish
        // without a ready model, so an onboarded install with no stored id was transcribing with it.
        None => p.bool(keys::ONBOARDED) == Some(true),
    };
    if was_whisper {
        p.set_string(SettingsStore::WHISPER_KEY, TranscriptionCatalog::default_id());
        report.reselected = true;
    }

    let models = locations.app_support().join("models");
    let (argmax, openai) = (models.join("argmaxinc"), models.join("openai"));
    let mut targets = Vec::new();
    if is_real_dir(&models) {
        if is_real_dir(&argmax) {
            targets.push(argmax.join("whisperkit-coreml"));
        }
        if is_real_dir(&openai)
            && let Ok(rd) = fs::read_dir(&openai)
        {
            let mut tokenizers: Vec<PathBuf> = rd
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("whisper-"))
                .map(|e| e.path())
                .collect();
            tokenizers.sort();
            targets.extend(tokenizers);
        }
    } else if fs::symlink_metadata(&models).is_ok() {
        log.notice(&format!("whisper cleanup: {} is not a real directory, skipped", models.display()));
    }
    for dir in targets {
        if !is_real_dir(&dir) {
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
    if is_real_dir(&models) {
        for parent in [argmax, openai] {
            remove_if_empty(&parent);
        }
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

/// `dir` exists and is a directory itself, not a symlink (to one).
fn is_real_dir(dir: &Path) -> bool {
    fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
}

/// Removes `dir` when it is a real directory and empty (ignoring a lone `.DS_Store`).
fn remove_if_empty(dir: &Path) {
    if !is_real_dir(dir) {
        return;
    }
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
        write(&r.join("ember.sqlite"), 4);
    }

    /// Runs the migration on an Apple Silicon Mac (the Intel path: [`run_on_intel`]).
    fn run(stored: Option<&str>, r: &Path) -> (Option<WhisperMigration>, Arc<MemoryPrefs>) {
        ember_platform::hw::with_apple_silicon(true, || run_on_this_machine(stored, r))
    }

    fn run_on_intel(stored: Option<&str>, r: &Path) -> (Option<WhisperMigration>, Arc<MemoryPrefs>) {
        ember_platform::hw::with_apple_silicon(false, || run_on_this_machine(stored, r))
    }

    fn run_on_this_machine(stored: Option<&str>, r: &Path) -> (Option<WhisperMigration>, Arc<MemoryPrefs>) {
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

    /// Intel Mac: TinyASR cannot run there, so Whisper users land on GigaAM; caches go the same way
    /// and kept selections stay as they are.
    #[test]
    fn intel_whisper_users_move_to_gigaam() {
        for id in ["openai_whisper-small", "openai_whisper-medium", "openai_whisper-large-v3_turbo"] {
            let r = root();
            legacy_tree(&r.0);
            let (report, p) = run_on_intel(Some(id), &r.0);
            let report = report.expect("first launch runs");
            assert!(report.reselected);
            assert_eq!(p.string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::GIGAAM_ID));
            assert_eq!(report.freed_bytes, 1000 + 200 + 10 + 50);
            assert!(!r.0.join("models/argmaxinc").exists());
            assert!(r.0.join("models/gigaam/gigaam-v3-rnnt/tokens.txt").exists());
        }
        // Onboarded with the key unset (1.7.1's implicit Whisper Large V3 Turbo) → GigaAM too.
        let r = root();
        let p = Arc::new(MemoryPrefs::new());
        p.set_bool(ember_core::settings::keys::ONBOARDED, true);
        let report = ember_platform::hw::with_apple_silicon(false, || {
            prefs::with_backend(p.clone(), |_| drop_whisper(&ModelLocations::rooted(&r.0)))
        });
        assert!(report.unwrap().reselected);
        assert_eq!(p.string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::GIGAAM_ID));
        // A never-onboarded install stays unset; a kept GigaAM selection stays.
        let r = root();
        let (report, p) = run_on_intel(None, &r.0);
        assert!(!report.unwrap().reselected);
        assert_eq!(p.string(SettingsStore::WHISPER_KEY), None);
        let (report, p) = run_on_intel(Some(TranscriptionCatalog::GIGAAM_ID), &r.0);
        assert!(report.is_none() || !report.unwrap().reselected);
        assert_eq!(p.string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::GIGAAM_ID));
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

    /// Sparse file of exactly `len` bytes (size-only checks, no disk use).
    fn sparse(path: &Path, len: u64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create(path).unwrap().set_len(len).unwrap();
    }

    /// Every regular file / symlink under `dir` with its size (symlinks not followed).
    fn snapshot(dir: &Path) -> Vec<(PathBuf, u64)> {
        fn walk(p: &Path, out: &mut Vec<(PathBuf, u64)>) {
            let Ok(rd) = fs::read_dir(p) else { return };
            for e in rd.flatten() {
                let m = fs::symlink_metadata(e.path()).unwrap();
                if m.is_dir() {
                    walk(&e.path(), out);
                } else {
                    out.push((e.path(), m.len()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, &mut out);
        out.sort();
        out
    }

    /// A 1.7.1 prod `~/Library/Application Support/Ember` (specs/08 §1) with the real relative
    /// paths: DB, secrets, templates, GigaAM, TinyASR at the exact installed byte sizes (sparse),
    /// a Large V3 Turbo WhisperKit model with a half-finished Hub download, the WhisperKit
    /// tokenizer, logs and update staging.
    fn prod_1_7_1_root(r: &Path) {
        write(&r.join("ember.sqlite"), 64);
        write(&r.join("Secrets/deepseek-api-key"), 63);
        write(&r.join("Templates/Standard.md"), 20);
        write(&r.join("Templates/My custom.md"), 20);
        write(&r.join("live.log"), 10);
        write(&r.join("PendingUpdate/Ember.app/Contents/Info.plist"), 10);
        write(&r.join("recordings/old.caf"), 10);
        for n in ember_core::GigaAMFiles::NAMES {
            write(&r.join("models/gigaam/gigaam-v3-rnnt").join(n), 7);
        }
        let tiny = r.join("models/tinyasr/tinyasr-en-ru-uk");
        for a in crate::tinyasr::assets() {
            let f = tiny.join(&a.name);
            sparse(&f, a.installed_bytes.unwrap());
            if a.executable {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let turbo = r.join("models/argmaxinc/whisperkit-coreml/openai_whisper-large-v3_turbo");
        sparse(&turbo.join("AudioEncoder.mlmodelc/weights/weight.bin"), 1_200_000_000);
        write(&turbo.join("TextDecoder.mlmodelc/model.mil"), 100);
        let hub = r.join("models/argmaxinc/whisperkit-coreml/.cache/huggingface/download");
        write(&hub.join("openai_whisper-large-v3_turbo/MelSpectrogram.mlmodelc/model.mil.metadata"), 10);
        sparse(&hub.join("openai_whisper-large-v3_turbo/AudioEncoder.mlmodelc/weights/abc.incomplete"), 5_000);
        write(&r.join("models/openai/whisper-large-v3/tokenizer.json"), 50);
        write(&r.join("models/openai/whisper-large-v3/tokenizer_config.json"), 5);
    }

    fn is_whisper(path: &Path) -> bool {
        let s = path.to_string_lossy();
        s.contains("/models/argmaxinc/") || s.contains("/models/openai/whisper-")
    }

    #[test]
    fn prod_1_7_1_tree_loses_only_whisper_and_keeps_installed_models() {
        let r = root();
        let support = r.0.join("Library/Application Support/Ember");
        prod_1_7_1_root(&support);
        // `~/Library/Caches/models/<repo>` (MLX, shared, not app-namespaced) next to the root.
        let mlx = r.0.join("Library/Caches/models/mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510");
        sparse(&mlx.join("model.safetensors"), 2_200_000_000);
        write(&mlx.join("config.json"), 10);
        let tiny_dir = support.join("models/tinyasr/tinyasr-en-ru-uk");
        assert!(crate::tinyasr::installed(&tiny_dir), "1.7.1 TinyASR files count as installed");

        let before = snapshot(&r.0);
        let p = Arc::new(MemoryPrefs::new());
        p.set_bool(keys::ONBOARDED, true);
        p.set_string(SettingsStore::WHISPER_KEY, "openai_whisper-large-v3_turbo");
        let report = prefs::with_backend(p.clone(), |_| drop_whisper(&ModelLocations::rooted(&support))).unwrap();
        assert!(report.reselected);
        assert_eq!(
            report.removed,
            vec![support.join("models/argmaxinc/whisperkit-coreml"), support.join("models/openai/whisper-large-v3")]
        );
        assert_eq!(report.freed_bytes, 1_200_000_000 + 100 + 10 + 5_000 + 50 + 5);
        let after = snapshot(&r.0);
        let expected: Vec<_> = before.into_iter().filter(|(path, _)| !is_whisper(path)).collect();
        assert_eq!(after, expected, "only Whisper files went away");
        assert!(!support.join("models/argmaxinc").exists() && !support.join("models/openai").exists());
        assert!(crate::tinyasr::installed(&tiny_dir));

        // The service started over this root sees both kept models as ready (no download).
        prefs::with_backend(p.clone(), |_| {
            let svc = crate::TranscriptionService::with_locations(ModelLocations::rooted(&support));
            for id in [TranscriptionCatalog::TINY_ASR_ID, TranscriptionCatalog::GIGAAM_ID] {
                assert!(svc.is_downloaded(id), "{id}");
                assert_eq!(svc.states().get(id), Some(&ember_core::ModelDownloadState::Ready), "{id}");
            }
        });
    }

    #[test]
    fn unset_key_on_onboarded_install_was_whisper_turbo() {
        let r = root();
        legacy_tree(&r.0);
        let p = Arc::new(MemoryPrefs::new());
        p.set_bool(keys::ONBOARDED, true);
        let report = prefs::with_backend(p.clone(), |_| drop_whisper(&ModelLocations::rooted(&r.0))).unwrap();
        assert_eq!(report.previous_model, None);
        assert!(report.reselected, "1.7.1 default was Whisper Large V3 Turbo → TinyASR download starts");
        assert_eq!(p.string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::TINY_ASR_ID));

        // Never onboarded (fresh install or abandoned onboarding): left for onboarding to pick.
        let p = Arc::new(MemoryPrefs::new());
        p.set_bool(keys::ONBOARDED, false);
        let report = prefs::with_backend(p.clone(), |_| drop_whisper(&ModelLocations::rooted(&r.0))).unwrap();
        assert!(!report.reselected);
        assert_eq!(p.string(SettingsStore::WHISPER_KEY), None);
    }

    #[test]
    fn symlinks_out_of_the_root_are_never_followed() {
        use std::os::unix::fs::symlink;
        let outside = root();
        let victim = outside.0.join("victim");
        write(&victim.join("whisperkit-coreml/openai_whisper-small/x.bin"), 9);
        write(&victim.join("whisper-large-v3/tokenizer.json"), 9);
        write(&victim.join("data.bin"), 9);
        let victim_files = snapshot(&victim);
        type Layout = fn(&Path, &Path);
        let layouts: [(&str, Layout); 4] = [
            ("whisperkit-coreml link", |r, v| {
                fs::create_dir_all(r.join("models/argmaxinc")).unwrap();
                symlink(v, r.join("models/argmaxinc/whisperkit-coreml")).unwrap();
            }),
            ("tokenizer link", |r, v| {
                fs::create_dir_all(r.join("models/openai")).unwrap();
                symlink(v, r.join("models/openai/whisper-linked")).unwrap();
            }),
            ("argmaxinc / openai links", |r, v| {
                fs::create_dir_all(r.join("models")).unwrap();
                symlink(v, r.join("models/argmaxinc")).unwrap();
                symlink(v, r.join("models/openai")).unwrap();
            }),
            ("models link", |r, v| {
                fs::create_dir_all(r).unwrap();
                write(&v.join("argmaxinc/whisperkit-coreml/openai_whisper-small/x.bin"), 9);
                write(&v.join("openai/whisper-large-v3/tokenizer.json"), 9);
                symlink(v, r.join("models")).unwrap();
            }),
        ];
        for (name, layout) in layouts {
            let r = root();
            layout(&r.0, &victim);
            let before = snapshot(&victim);
            let (report, _) = run(Some("openai_whisper-small"), &r.0);
            let report = report.unwrap();
            assert!(report.removed.is_empty(), "{name}: {:?}", report.removed);
            assert_eq!(snapshot(&victim), before, "{name}: nothing behind the link is touched");
            let links = snapshot(&r.0);
            assert!(links.iter().all(|(p, _)| fs::symlink_metadata(p).unwrap().file_type().is_symlink()), "{name}");
            assert!(!links.is_empty(), "{name}: the link itself stays");
            let _ = fs::remove_dir_all(victim.join("argmaxinc"));
            let _ = fs::remove_dir_all(victim.join("openai"));
        }
        assert_eq!(snapshot(&victim), victim_files);
    }

    #[test]
    fn odd_entries_are_left_alone() {
        let r = root();
        // Whisper names that are files, and a non-WhisperKit repo under argmaxinc.
        write(&r.0.join("models/argmaxinc/whisperkit-coreml"), 3);
        write(&r.0.join("models/argmaxinc/speakerkit-coreml/model.bin"), 3);
        write(&r.0.join("models/openai/whisper-notes.txt"), 3);
        let before = snapshot(&r.0);
        let (report, p) = run(Some("openai_whisper-medium"), &r.0);
        let report = report.unwrap();
        assert!(report.removed.is_empty());
        assert_eq!(report.freed_bytes, 0);
        assert_eq!(snapshot(&r.0), before);
        assert_eq!(p.bool(WHISPER_REMOVED_KEY), Some(true));
    }

    /// The standard root is the flavor's data root: `Ember` (Swift 1.7.1's folder) under
    /// `--features ember-platform/prod`, `Ember RS` otherwise. Not created here.
    #[test]
    fn standard_root_follows_the_flavor() {
        use ember_platform::flavor::{Flavor, identity};
        let root = ember_platform::paths::app_support_of(identity());
        let want = match identity().flavor {
            Flavor::Prod => "Ember",
            Flavor::Dev => "Ember RS",
        };
        assert_eq!(root.file_name().unwrap(), want);
        assert!(root.parent().unwrap().ends_with("Library/Application Support"), "{}", root.display());
    }
}

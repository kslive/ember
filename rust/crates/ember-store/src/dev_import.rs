//! Dev data import: clones the installed Ember's data into the "Ember RS" (dev flavor) locations
//! so the side-by-side build starts with realistic data (docs/rust-port/PLAN.md §5).
//!
//! The source (`~/Library/Application Support/Ember`, `~/Library/Caches/models`, defaults domain
//! `com.kslff.ember`) is strictly read-only: files are copied with APFS `clonefile` (no extra disk
//! space), the database through a lock-free clone snapshot + the SQLite backup API (no lock is
//! ever taken on the user's database), defaults through `persistentDomain(forName:)`. Every write
//! target is asserted to be a dev path / the dev defaults domain.

use std::ffi::{CString, c_char, c_int};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ember_platform::flavor::{Flavor, Identity, dev_identity, identity, prod_identity};
use ember_platform::paths;
use ember_platform::prefs::{self, Defaults};
use rusqlite::{Connection, OpenFlags};

use crate::secret_store;

unsafe extern "C" {
    fn clonefile(src: *const c_char, dst: *const c_char, flags: u32) -> c_int;
}
const CLONE_NOFOLLOW: u32 = 0x0001;

/// Defaults keys never copied: updater state, the user's export folder, window frames.
pub fn skip_default_key(key: &str) -> bool {
    key.starts_with("ember.update.") || key == "ember.exportFolder" || key.starts_with("NSWindow Frame")
}

/// Model sub-trees under `<app support>/models` that are cloned.
pub const MODEL_DIRS: &[&str] = &["gigaam", "tinyasr", "argmaxinc"];

#[derive(Debug, Default)]
pub struct Report {
    pub lines: Vec<String>,
    /// Row counts of the imported DB: (meeting, segment, summary).
    pub counts: (i64, i64, i64),
    pub secret_reencrypted: bool,
}

impl Report {
    fn log(&mut self, s: impl Into<String>) {
        self.lines.push(s.into());
    }
}

struct Roots {
    src_as: PathBuf,
    dst_as: PathBuf,
    src_mlx: PathBuf,
    dst_mlx: PathBuf,
    dst_caches: PathBuf,
}

fn roots(src: &Identity, dst: &Identity) -> Roots {
    Roots {
        src_as: paths::app_support_of(src),
        dst_as: paths::app_support_of(dst),
        src_mlx: paths::mlx_models_root_of(src),
        dst_mlx: paths::mlx_models_root_of(dst),
        dst_caches: paths::caches_of(dst),
    }
}

impl Roots {
    /// Panics unless `p` is inside a dev root (and the dev roots really are "Ember RS").
    fn assert_dev_target(&self, p: &Path) {
        let dev = dev_identity();
        assert_eq!(dev.dir_name, "Ember RS");
        assert!(
            self.dst_as.ends_with(dev.dir_name) && self.dst_caches.ends_with(dev.dir_name),
            "dev roots must be the Ember RS directories"
        );
        assert!(
            (p.starts_with(&self.dst_as) || p.starts_with(&self.dst_caches)) && !p.starts_with(&self.src_as),
            "refusing to write outside the Ember RS directories: {}",
            p.display()
        );
        assert!(!p.starts_with(&self.src_mlx) || p.starts_with(&self.dst_caches), "refusing to write the shared MLX cache");
    }

    fn mkdirs(&self, p: &Path) -> Result<(), String> {
        self.assert_dev_target(p);
        std::fs::create_dir_all(p).map_err(|e| format!("mkdir {}: {e}", p.display()))
    }
}

fn cstr(p: &Path) -> CString {
    CString::new(p.as_os_str().as_bytes()).expect("path without NUL")
}

/// APFS clone of a file or a whole directory tree (`clonefile(2)`), `dst` must not exist.
fn clone_tree(roots: &Roots, src: &Path, dst: &Path) -> Result<(), String> {
    roots.assert_dev_target(dst);
    // SAFETY: valid C strings.
    let rc = unsafe { clonefile(cstr(src).as_ptr(), cstr(dst).as_ptr(), CLONE_NOFOLLOW) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("clonefile {} → {}: {}", src.display(), dst.display(), std::io::Error::last_os_error()))
    }
}

fn remove_tree(roots: &Roots, p: &Path) -> Result<(), String> {
    roots.assert_dev_target(p);
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p).map_err(|e| e.to_string()),
        Ok(_) => std::fs::remove_file(p).map_err(|e| e.to_string()),
        Err(_) => Ok(()),
    }
}

fn file_stamp(p: &Path) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// Consistent copy of `ember.sqlite`: clone the file while no write is in progress (no
/// `-journal`, size/mtime unchanged across the clone), then copy the clone page by page with
/// the SQLite backup API into the dev database, check integrity and count rows.
fn import_db(roots: &Roots, report: &mut Report) -> Result<(), String> {
    let src = roots.src_as.join("ember.sqlite");
    if !src.exists() {
        report.log("ember.sqlite: source missing, skipped");
        return Ok(());
    }
    let journal = roots.src_as.join("ember.sqlite-journal");
    // Leftover snapshots of an interrupted run.
    if let Ok(rd) = std::fs::read_dir(&roots.dst_as) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(".import-") && n.ends_with(".sqlite") {
                remove_tree(roots, &e.path())?;
            }
        }
    }
    let snap = roots.dst_as.join(format!(".import-{}.sqlite", uuid::Uuid::new_v4()));
    let mut ok = false;
    for _ in 0..20 {
        let before = file_stamp(&src);
        if journal.exists() {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        let _ = remove_tree(roots, &snap);
        clone_tree(roots, &src, &snap)?;
        if !journal.exists() && file_stamp(&src) == before {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if !ok {
        let _ = remove_tree(roots, &snap);
        return Err("ember.sqlite kept changing; try again".into());
    }
    let dst = roots.dst_as.join("ember.sqlite");
    let tmp = roots.dst_as.join("ember.sqlite.import-tmp");
    roots.assert_dev_target(&tmp);
    let _ = remove_tree(roots, &tmp);
    let result = (|| -> Result<(i64, i64, i64), String> {
        let from = Connection::open_with_flags(&snap, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        let mut to = Connection::open(&tmp).map_err(|e| e.to_string())?;
        {
            let b = rusqlite::backup::Backup::new(&from, &mut to).map_err(|e| e.to_string())?;
            // One step copies every page (SQLite `-1` = all; rusqlite requires a positive count).
            b.run_to_completion(i32::MAX, Duration::ZERO, None).map_err(|e| e.to_string())?;
        }
        let check: String = to.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if check != "ok" {
            return Err(format!("integrity_check: {check}"));
        }
        let count = |t: &str| to.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get::<_, i64>(0));
        let counts = (count("meeting"), count("segment"), count("summary"));
        Ok((counts.0.map_err(|e| e.to_string())?, counts.1.map_err(|e| e.to_string())?, counts.2.map_err(|e| e.to_string())?))
    })();
    let _ = remove_tree(roots, &snap);
    let counts = match result {
        Ok(c) => c,
        Err(e) => {
            let _ = remove_tree(roots, &tmp);
            return Err(e);
        }
    };
    roots.assert_dev_target(&dst);
    let _ = remove_tree(roots, &roots.dst_as.join("ember.sqlite-journal"));
    std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
    report.counts = counts;
    report.log(format!("ember.sqlite: imported ({} meetings, {} segments, {} summaries)", counts.0, counts.1, counts.2));
    Ok(())
}

fn import_templates(roots: &Roots, report: &mut Report) -> Result<(), String> {
    let src = roots.src_as.join("Templates");
    let dst = roots.dst_as.join("Templates");
    if !src.is_dir() {
        report.log("Templates: source missing, skipped");
        return Ok(());
    }
    remove_tree(roots, &dst)?;
    clone_tree(roots, &src, &dst)?;
    let n = std::fs::read_dir(&dst).map(|r| r.count()).unwrap_or(0);
    report.log(format!("Templates: cloned ({n} files)"));
    Ok(())
}

fn import_models(roots: &Roots, report: &mut Report) -> Result<(), String> {
    let src_root = roots.src_as.join("models");
    let dst_root = roots.dst_as.join("models");
    for sub in MODEL_DIRS {
        let src = src_root.join(sub);
        let dst = dst_root.join(sub);
        if !src.is_dir() {
            continue;
        }
        if dst.exists() {
            report.log(format!("models/{sub}: already present, kept"));
            continue;
        }
        roots.mkdirs(&dst_root)?;
        clone_tree(roots, &src, &dst)?;
        report.log(format!("models/{sub}: cloned ({} bytes)", paths::dir_size(&dst)));
    }
    for spec in ember_core::SummaryCatalog::ALL {
        let src = roots.src_mlx.join(spec.repo_id);
        let dst = roots.dst_mlx.join(spec.repo_id);
        if !src.is_dir() {
            continue;
        }
        if dst.exists() {
            report.log(format!("MLX {}: already present, kept", spec.repo_id));
            continue;
        }
        if let Some(parent) = dst.parent() {
            roots.mkdirs(parent)?;
        }
        clone_tree(roots, &src, &dst)?;
        report.log(format!("MLX {}: cloned ({} bytes)", spec.repo_id, paths::dir_size(&dst)));
    }
    Ok(())
}

fn import_defaults(report: &mut Report) -> Result<(), String> {
    let src = prod_identity().bundle_id;
    let dst_name = dev_identity().bundle_id;
    assert_eq!(dst_name, "com.kslff.ember.rs");
    assert_ne!(src, dst_name);
    let dst = Defaults::suite(dst_name).ok_or("cannot open the dev defaults domain")?;
    assert_eq!(dst.domain(), "com.kslff.ember.rs");
    let all = prefs::persistent_domain_keys(src);
    let copied = prefs::copy_persistent_domain(src, &dst, &|k| !skip_default_key(k));
    dst.set_bool("ember.launchAtLoginDefaulted", true);
    dst.synchronize();
    let skipped: Vec<&String> = all.iter().filter(|k| skip_default_key(k)).collect();
    report.log(format!(
        "defaults {src} → {dst_name}: {} keys copied, skipped {:?}; ember.launchAtLoginDefaulted = true",
        copied.len(),
        skipped
    ));
    Ok(())
}

fn import_secrets(roots: &Roots, report: &mut Report) -> Result<(), String> {
    let src_dir = roots.src_as.join("Secrets");
    let Ok(entries) = std::fs::read_dir(&src_dir) else {
        report.log("Secrets: none");
        return Ok(());
    };
    let uuid = ember_platform::hw::platform_uuid();
    let src_key = secret_store::derive_key(&uuid, prod_identity().secret_salt);
    let dst_key = secret_store::derive_key(&uuid, dev_identity().secret_salt);
    let dst_dir = roots.dst_as.join("Secrets");
    roots.assert_dev_target(&dst_dir);
    if !dst_dir.exists() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dst_dir).map_err(|e| e.to_string())?;
    }
    for e in entries.flatten() {
        let name = e.file_name();
        let account = name.to_string_lossy();
        if account.starts_with('.') {
            continue;
        }
        let Ok(sealed) = std::fs::read(e.path()) else { continue };
        let Some(plain) = secret_store::open(&src_key, &sealed) else {
            report.log(format!("Secrets/{account}: cannot decrypt (other Mac?), skipped"));
            continue;
        };
        let out = dst_dir.join(&*account);
        roots.assert_dev_target(&out);
        let tmp = dst_dir.join(format!(".{account}.import"));
        std::fs::write(&tmp, secret_store::seal(&dst_key, &plain)).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
        if *account == *ember_core::CloudProvider::DeepSeek.account() {
            report.secret_reencrypted = true;
        }
        report.log(format!("Secrets/{account}: re-encrypted with the dev salt"));
    }
    Ok(())
}

/// Runs the whole import. Only allowed in the dev flavor.
pub fn run() -> Result<Report, String> {
    assert_eq!(identity().flavor, Flavor::Dev, "dev import runs only in the dev flavor");
    let roots = roots(prod_identity(), dev_identity());
    assert_ne!(roots.src_as, roots.dst_as);
    let mut report = Report::default();
    roots.mkdirs(&roots.dst_as)?;
    import_db(&roots, &mut report)?;
    import_templates(&roots, &mut report)?;
    import_models(&roots, &mut report)?;
    import_secrets(&roots, &mut report)?;
    import_defaults(&mut report)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_rules() {
        assert!(skip_default_key("ember.update.lastCheck"));
        assert!(skip_default_key("ember.update.pending.path"));
        assert!(skip_default_key("ember.exportFolder"));
        assert!(skip_default_key("NSWindow Frame main"));
        assert!(!skip_default_key("ember.language"));
        assert!(!skip_default_key("ember.launchAtLoginDefaulted"));
    }

    #[test]
    #[should_panic(expected = "refusing to write")]
    fn refuses_source_targets() {
        let r = roots(prod_identity(), dev_identity());
        r.assert_dev_target(&r.src_as.join("ember.sqlite"));
    }

    #[test]
    #[should_panic(expected = "refusing to write")]
    fn refuses_shared_mlx_cache() {
        let r = roots(prod_identity(), dev_identity());
        r.assert_dev_target(&r.src_mlx.join("mlx-community/x"));
    }

    #[test]
    fn accepts_dev_targets() {
        let r = roots(prod_identity(), dev_identity());
        r.assert_dev_target(&r.dst_as.join("ember.sqlite"));
        r.assert_dev_target(&r.dst_mlx.join("mlx-community/x"));
    }
}

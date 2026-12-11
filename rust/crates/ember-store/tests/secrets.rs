//! SecretStore parity tests (specs/08 §4, §12 "Secrets").

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use ember_platform::prefs::Defaults;
use ember_store::secret_store::{self, Keychain, SecretStore, SystemKeychain};

static TEST_DEFAULTS: LazyLock<Defaults> = LazyLock::new(|| Defaults::suite("com.kslff.ember.rs.store-tests").unwrap());

fn defaults() -> &'static Defaults {
    &TEST_DEFAULTS
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ember-secret-tests-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d.join("Secrets")
}

/// Keychain item, read count, delete count.
#[derive(Default)]
struct FakeState(Option<Vec<u8>>, usize, usize);

/// In-memory keychain recording calls.
#[derive(Clone, Default)]
struct FakeKeychain(Arc<Mutex<FakeState>>);

impl Keychain for FakeKeychain {
    fn read(&self, _s: &str, _a: &str) -> Option<Vec<u8>> {
        let mut g = self.0.lock().unwrap();
        g.1 += 1;
        g.0.clone()
    }
    fn delete(&self, _s: &str, _a: &str) {
        let mut g = self.0.lock().unwrap();
        g.2 += 1;
        g.0 = None;
    }
}

#[test]
fn cryptokit_combined_format_and_key() {
    let key = secret_store::derive_key("00000000-0000-0000-0000-000000000000", "com.kslff.ember.secret-store.v1");
    let sealed = secret_store::seal(&key, b"sk-test");
    assert_eq!(sealed.len(), 12 + 7 + 16, "nonce ‖ ciphertext ‖ tag");
    assert_eq!(secret_store::open(&key, &sealed).unwrap(), b"sk-test");
    let other = secret_store::derive_key("00000000-0000-0000-0000-000000000000", "com.kslff.ember.rs.secret-store.v1");
    assert!(secret_store::open(&other, &sealed).is_none());
    // SHA256("abc") known vector: key derivation is plain SHA-256 of the concatenation.
    assert_eq!(
        secret_store::derive_key("a", "bc")[..4],
        [0xba, 0x78, 0x16, 0xbf]
    );
}

#[test]
fn set_get_delete_tombstone_and_permissions() {
    let d = defaults();
    let dir = scratch("roundtrip");
    let kc = FakeKeychain::default();
    let store = SecretStore::new(dir.clone(), "salt.v1", "com.kslff.ember.rs.tests", d, Box::new(kc.clone()));
    let acct = "acct-roundtrip";
    d.set_bool(&SecretStore::tombstone_key(acct), true);
    assert!(store.set("sk-123", acct));
    assert!(!d.contains(&SecretStore::tombstone_key(acct)), "set removes tombstone");
    assert_eq!(kc.0.lock().unwrap().2, 1, "set deletes the legacy keychain item");
    let file = dir.join(acct);
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(&file).unwrap().len(), 12 + 6 + 16);
    assert_eq!(store.get(acct).as_deref(), Some("sk-123"));
    // A fresh store (new process) decrypts the file.
    let store2 = SecretStore::new(dir.clone(), "salt.v1", "com.kslff.ember.rs.tests", d, Box::new(FakeKeychain::default()));
    assert_eq!(store2.get(acct).as_deref(), Some("sk-123"));
    assert!(store.delete(acct));
    assert!(!file.exists());
    assert_eq!(d.bool(&SecretStore::tombstone_key(acct)), Some(true));
    assert_eq!(store.get(acct), None);
    assert!(!store.delete(acct), "no file → false");
    d.remove(&SecretStore::tombstone_key(acct));
}

#[test]
fn keychain_migration_once_per_launch_and_tombstone_blocks() {
    let d = defaults();
    let acct = "acct-migrate";
    d.remove(&SecretStore::tombstone_key(acct));
    let dir = scratch("migrate");
    let kc = FakeKeychain::default();
    kc.0.lock().unwrap().0 = Some(b"legacy-key".to_vec());
    let store = SecretStore::new(dir.clone(), "salt.v1", "svc", d, Box::new(kc.clone()));
    assert_eq!(store.get(acct).as_deref(), Some("legacy-key"));
    assert!(dir.join(acct).exists(), "moved to the encrypted file");
    assert_eq!(kc.0.lock().unwrap().0, None, "keychain item deleted");

    // Denied / empty read: only one attempt per process.
    let acct2 = "acct-once";
    d.remove(&SecretStore::tombstone_key(acct2));
    let kc2 = FakeKeychain::default();
    let store2 = SecretStore::new(scratch("once"), "salt.v1", "svc", d, Box::new(kc2.clone()));
    assert_eq!(store2.get(acct2), None);
    // get() caches nil; even after the cache is bypassed by a new account lookup the read count stays 1.
    assert_eq!(store2.get(acct2), None);
    assert_eq!(kc2.0.lock().unwrap().1, 1);

    // Tombstone blocks migration.
    let acct3 = "acct-tomb";
    d.set_bool(&SecretStore::tombstone_key(acct3), true);
    let kc3 = FakeKeychain::default();
    kc3.0.lock().unwrap().0 = Some(b"zombie".to_vec());
    let store3 = SecretStore::new(scratch("tomb"), "salt.v1", "svc", d, Box::new(kc3.clone()));
    assert_eq!(store3.get(acct3), None);
    assert_eq!(kc3.0.lock().unwrap().1, 0);
    d.remove(&SecretStore::tombstone_key(acct3));
}

/// Real Security.framework keychain on a throw-away service name (never `com.kslff.ember`).
#[test]
fn keychain_migration_with_system_keychain_test_service() {
    let d = defaults();
    let service = format!(
        "com.kslff.ember.rs.tests.{}.{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    );
    let acct = "deepseek-api-key";
    d.remove(&SecretStore::tombstone_key(acct));
    assert_eq!(ember_platform::keychain::add_generic_password(&service, acct, b"kc-value"), 0);
    let dir = scratch("syskc");
    let store = SecretStore::new(dir.clone(), "salt.v1", &service, d, Box::new(SystemKeychain));
    assert_eq!(store.get(acct).as_deref(), Some("kc-value"));
    assert!(dir.join(acct).exists());
    assert_eq!(ember_platform::keychain::generic_password(&service, acct), Ok(None), "item removed after migration");
}

/// Opt-in: `EMBER_REAL_SECRET_COPY=<copy of Secrets/deepseek-api-key>` — decrypts with the prod
/// salt and asserts a non-empty value (never printed).
#[test]
fn real_secret_copy_if_provided() {
    let Ok(p) = std::env::var("EMBER_REAL_SECRET_COPY") else { return };
    let data = std::fs::read(p).unwrap();
    let key = secret_store::derive_key(
        &ember_platform::hw::platform_uuid(),
        ember_platform::flavor::prod_identity().secret_salt,
    );
    let plain = secret_store::open(&key, &data).expect("decrypts");
    assert!(!String::from_utf8(plain).unwrap().is_empty());
    println!("REAL_SECRET_DECRYPTS non-empty=true len_file={}", data.len());
}

/// Opt-in: `EMBER_CHECK_DEV_SECRET=1` after `scripts/dev-import.sh` — the app-wide dev store
/// (dev salt, `~/Library/Application Support/Ember RS/Secrets`) decrypts the imported key.
#[test]
fn imported_dev_secret_if_requested() {
    if std::env::var("EMBER_CHECK_DEV_SECRET").is_err() {
        return;
    }
    assert!(secret_store::cloud_key(ember_core::CloudProvider::DeepSeek).is_some_and(|k| !k.is_empty()));
    println!("DEV_SECRET_DECRYPTS non-empty=true");
}

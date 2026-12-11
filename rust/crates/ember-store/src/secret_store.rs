//! Port of `Core/Settings/SecretStore.swift`: device-bound encrypted secret files instead of
//! the login keychain (see the Swift header comment for why — never "fix" this back to SecItem).
//!
//! File `<app support>/Secrets/<account>` (dir 0700 on creation, file 0600 after an atomic
//! write) = CryptoKit `AES.GCM.SealedBox.combined` = nonce(12) ‖ ciphertext ‖ tag(16),
//! AES-256-GCM, random nonce, no AAD; key = SHA-256(UTF-8(IOPlatformUUID + salt)).
//! Salt / legacy keychain service come from the flavor (`com.kslff.ember…` in prod).
//! Decrypted values (incl. "absent") are cached per process; a keychain migration is attempted
//! at most once per account per process and never after an explicit delete (tombstone
//! `ember.secret.deleted.<account>`).

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use ember_platform::prefs::Defaults;
use sha2::{Digest, Sha256};

use ember_core::{CloudProvider, SettingsStore};

/// `SHA256(UTF8(uuid + salt))` → AES-256 key.
pub fn derive_key(platform_uuid: &str, salt: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(platform_uuid.as_bytes());
    h.update(salt.as_bytes());
    h.finalize().into()
}

/// `AES.GCM.seal(plain, using: key).combined`.
pub fn seal(key: &[u8; 32], plain: &[u8]) -> Vec<u8> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher.encrypt(&nonce, plain).expect("AES-GCM encryption cannot fail for in-memory buffers");
    let mut out = Vec::with_capacity(12 + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// `AES.GCM.open(SealedBox(combined:), using: key)`; `None` on any failure.
pub fn open(key: &[u8; 32], combined: &[u8]) -> Option<Vec<u8>> {
    if combined.len() < 12 + 16 {
        return None;
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher.decrypt(Nonce::from_slice(&combined[..12]), &combined[12..]).ok()
}

/// Backend for the legacy keychain (real Security.framework in the app; swappable in tests).
pub trait Keychain: Send + Sync {
    /// `SecItemCopyMatching` (ReturnData, MatchLimitOne); `None` on any failure.
    fn read(&self, service: &str, account: &str) -> Option<Vec<u8>>;
    /// `SecItemDelete` (result ignored).
    fn delete(&self, service: &str, account: &str);
}

/// Security.framework login keychain.
pub struct SystemKeychain;

impl Keychain for SystemKeychain {
    fn read(&self, service: &str, account: &str) -> Option<Vec<u8>> {
        ember_platform::keychain::generic_password(service, account).ok().flatten()
    }
    fn delete(&self, service: &str, account: &str) {
        let _ = ember_platform::keychain::delete_generic_password(service, account);
    }
}

/// Decrypted values per account (`None` = known absent) and the derived device key.
#[derive(Default)]
struct Cache {
    values: HashMap<String, Option<String>>,
    device_key: Option<[u8; 32]>,
}

/// One SecretStore configuration (the app uses [`shared`]; tests build their own).
pub struct SecretStore {
    dir: PathBuf,
    salt: String,
    service: String,
    defaults: &'static Defaults,
    keychain: Box<dyn Keychain>,
    cache: Mutex<Cache>,
    migration_attempted: Mutex<HashSet<String>>,
}

impl SecretStore {
    pub fn new(
        dir: PathBuf,
        salt: &str,
        keychain_service: &str,
        defaults: &'static Defaults,
        keychain: Box<dyn Keychain>,
    ) -> SecretStore {
        SecretStore {
            dir,
            salt: salt.to_owned(),
            service: keychain_service.to_owned(),
            defaults,
            keychain,
            cache: Mutex::new(Cache::default()),
            migration_attempted: Mutex::new(HashSet::new()),
        }
    }

    /// `"ember.secret.deleted.<account>"`.
    pub fn tombstone_key(account: &str) -> String {
        format!("ember.secret.deleted.{account}")
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Cached `SHA256(IOPlatformUUID + salt)`.
    fn device_key(&self) -> [u8; 32] {
        let mut c = self.lock();
        if let Some(k) = c.device_key {
            return k;
        }
        let k = derive_key(&ember_platform::hw::platform_uuid(), &self.salt);
        c.device_key = Some(k);
        k
    }

    /// `fileURL(account)`: creates the Secrets dir (0700) when missing.
    pub fn file_path(&self, account: &str) -> PathBuf {
        if !self.dir.exists() {
            let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir);
        }
        self.dir.join(account)
    }

    /// Cache → decrypt file → keychain migration.
    pub fn get(&self, account: &str) -> Option<String> {
        if let Some(hit) = self.lock().values.get(account) {
            return hit.clone();
        }
        let key = self.device_key();
        let value = match std::fs::read(self.file_path(account)).ok().and_then(|d| open(&key, &d)) {
            // `String(data:encoding:.utf8)` → nil for invalid UTF-8.
            Some(plain) => String::from_utf8(plain).ok(),
            None => self.migrate_from_keychain(account),
        };
        self.lock().values.insert(account.to_owned(), value.clone());
        value
    }

    /// Encrypt + atomic write + chmod 0600; remove tombstone; delete legacy keychain item;
    /// update cache. False when encryption or the write fails.
    pub fn set(&self, value: &str, account: &str) -> bool {
        let sealed = seal(&self.device_key(), value.as_bytes());
        let path = self.file_path(account);
        if write_atomic(&path, &sealed).is_err()
            || std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_err()
        {
            return false;
        }
        self.defaults.remove(&Self::tombstone_key(account));
        self.keychain.delete(&self.service, account);
        self.lock().values.insert(account.to_owned(), Some(value.to_owned()));
        true
    }

    /// Tombstone, delete keychain item, cache nil, remove the file (false if it didn't exist).
    pub fn delete(&self, account: &str) -> bool {
        self.defaults.set_bool(&Self::tombstone_key(account), true);
        self.keychain.delete(&self.service, account);
        self.lock().values.insert(account.to_owned(), None);
        let path = self.file_path(account);
        if !path.exists() {
            return false;
        }
        std::fs::remove_file(path).is_ok()
    }

    fn migrate_from_keychain(&self, account: &str) -> Option<String> {
        if self.defaults.bool(&Self::tombstone_key(account)).unwrap_or(false) {
            return None;
        }
        {
            let mut seen = self.migration_attempted.lock().unwrap_or_else(|e| e.into_inner());
            if !seen.insert(account.to_owned()) {
                return None;
            }
        }
        let data = self.keychain.read(&self.service, account)?;
        let value = String::from_utf8(data).ok().filter(|v| !v.is_empty())?;
        self.set(&value, account);
        Some(value)
    }
}

/// `Data.write(to:options:.atomic)`: temp file in the same directory, then rename.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}", uuid::Uuid::new_v4()));
    let res = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

static SHARED: LazyLock<SecretStore> = LazyLock::new(|| {
    let id = ember_platform::flavor::identity();
    SecretStore::new(
        ember_platform::paths::secrets_dir(),
        id.secret_salt,
        id.keychain_service,
        ember_platform::prefs::standard(),
        Box::new(SystemKeychain),
    )
});

/// The app-wide store (flavor salt/service, `<app support>/Secrets`, standard defaults).
pub fn shared() -> &'static SecretStore {
    &SHARED
}

/// `SecretStore.get(account)`.
pub fn get(account: &str) -> Option<String> {
    shared().get(account)
}

/// `SecretStore.set(value, account:)`.
pub fn set(value: &str, account: &str) -> bool {
    shared().set(value, account)
}

/// `SecretStore.delete(account)`.
pub fn delete(account: &str) -> bool {
    shared().delete(account)
}

/// `SettingsStore.deepseekKey()` generalised to every cloud provider (account
/// [`CloudProvider::account`]): `""` counts as absent.
pub fn cloud_key(provider: CloudProvider) -> Option<String> {
    get(provider.account()).filter(|k| !k.is_empty())
}

/// `SettingsStore.setDeepseekKey(_:)` for any provider.
pub fn set_cloud_key(provider: CloudProvider, key: &str) -> bool {
    set(key, provider.account())
}

/// `SettingsStore.deleteDeepseekKey()` for any provider: deletes the secret and removes the
/// provider's model choice (`ember.deepseekModel` / `ember.glmModel`) and, for GLM, its region.
pub fn delete_cloud_key(provider: CloudProvider) {
    delete(provider.account());
    let prefs = ember_platform::prefs::standard();
    prefs.remove(provider.model_key());
    if provider == CloudProvider::Glm {
        prefs.remove(SettingsStore::GLM_REGION_KEY);
    }
}

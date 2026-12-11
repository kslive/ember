//! Build flavor. Every bundle identifier and path root of the app derives from [`identity`].
//!
//! `prod` (cargo feature) reproduces Ember 1.7.1 byte for byte. Without it the crate builds the
//! side-by-side dev flavor "Ember RS", which never touches the installed Ember's data
//! (docs/rust-port/specs/08-persistence-settings-ota.md §9).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Prod,
    Dev,
}

#[derive(Debug)]
pub struct Identity {
    pub flavor: Flavor,
    /// `CFBundleIdentifier`; also the UserDefaults domain, TCC and notification identity.
    pub bundle_id: &'static str,
    /// `CFBundleName` / `CFBundleDisplayName`.
    pub app_name: &'static str,
    /// `CFBundleExecutable` (process name in Activity Monitor).
    pub executable: &'static str,
    /// Directory name under `~/Library/Application Support` and `~/Library/Caches`.
    pub dir_name: &'static str,
    /// Salt of the DeepSeek key file encryption (`SecretStore.swift:27`).
    pub secret_salt: &'static str,
    /// Legacy keychain service read once for migration (`SecretStore.swift:26`).
    pub keychain_service: &'static str,
    /// os_log subsystem (`Logger(subsystem:)` in the Swift sources).
    pub log_subsystem: &'static str,
    /// OTA updater active. Off in dev: a dev build older than the feed would download
    /// Swift Ember and replace itself.
    pub updater_enabled: bool,
    /// One-time "launch at login" default registration (`ember.launchAtLoginDefaulted`).
    pub register_login_item_on_first_launch: bool,
    /// Call detection ignores processes whose bundle id equals [`Self::bundle_id`] (prod) or
    /// starts with this prefix (dev ignores every `com.kslff.ember*` app, incl. the installed Ember).
    pub call_detect_ignore_bundle_prefix: Option<&'static str>,
}

const PROD: Identity = Identity {
    flavor: Flavor::Prod,
    bundle_id: "com.kslff.ember",
    app_name: "Ember",
    executable: "Ember",
    dir_name: "Ember",
    secret_salt: "com.kslff.ember.secret-store.v1",
    keychain_service: "com.kslff.ember",
    log_subsystem: "com.kslff.ember",
    updater_enabled: true,
    register_login_item_on_first_launch: true,
    call_detect_ignore_bundle_prefix: None,
};

const DEV: Identity = Identity {
    flavor: Flavor::Dev,
    bundle_id: "com.kslff.ember.rs",
    app_name: "Ember RS",
    executable: "Ember RS",
    dir_name: "Ember RS",
    secret_salt: "com.kslff.ember.rs.secret-store.v1",
    keychain_service: "com.kslff.ember.rs",
    log_subsystem: "com.kslff.ember.rs",
    updater_enabled: false,
    register_login_item_on_first_launch: false,
    call_detect_ignore_bundle_prefix: Some("com.kslff.ember"),
};

pub fn flavor() -> Flavor {
    identity().flavor
}

pub fn identity() -> &'static Identity {
    if cfg!(feature = "prod") { &PROD } else { &DEV }
}

/// The Ember 1.7.1 identity regardless of the build flavor (read-only uses such as the dev
/// data import, which reads the installed Ember's data).
pub fn prod_identity() -> &'static Identity {
    &PROD
}

/// The "Ember RS" identity regardless of the build flavor.
pub fn dev_identity() -> &'static Identity {
    &DEV
}

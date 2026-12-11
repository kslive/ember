//! `ember-mcp`: a read-only MCP stdio server over the user's Ember meetings, shipped inside the
//! app bundle as `Contents/MacOS/ember-mcp`. API and tool reference: `crates/ember-mcp/API.md`.

pub mod db;
pub mod server;
pub mod time;
pub mod tools;

use std::path::PathBuf;

use ember_platform::flavor::{self, Identity};

/// The identity of the Ember the binary belongs to: the enclosing app bundle's id
/// (`Ember.app` → prod, `Ember RS.app` → dev), else the compile-time flavor.
pub fn identity() -> &'static Identity {
    let running = objc2_foundation::NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string());
    match running.as_deref() {
        Some(id) if id == flavor::prod_identity().bundle_id => flavor::prod_identity(),
        Some(id) if id == flavor::dev_identity().bundle_id => flavor::dev_identity(),
        _ => flavor::identity(),
    }
}

/// `<Application Support>/<Ember|Ember RS>/ember.sqlite` (never created).
pub fn default_db_path(id: &Identity) -> PathBuf {
    ember_platform::paths::app_support_of(id).join("ember.sqlite")
}

/// Defaults domain holding the agent-access switch: `EMBER_DEFAULTS_SUITE` (tests) or the bundle id.
pub fn prefs_domain(id: &Identity) -> String {
    match std::env::var("EMBER_DEFAULTS_SUITE") {
        Ok(s) if !s.is_empty() => s,
        _ => id.bundle_id.to_string(),
    }
}

/// Reads `ember.agentAccess` (default off). Read-only: never writes the domain.
pub fn access_enabled(domain: &str) -> bool {
    ember_platform::prefs::domain(domain).bool(ember_core::settings::keys::AGENT_ACCESS).unwrap_or(false)
}

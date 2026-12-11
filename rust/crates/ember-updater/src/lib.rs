//! OTA updater compatible with every Swift Ember 1.3.0–1.7.1 release feed.
//! Contract: docs/rust-port/specs/08-persistence-settings-ota.md §5–§8. API: `API.md`.

pub mod engine;
pub mod host;
pub mod logic;
pub mod release_notes;
pub mod service;

pub use engine::UpdateEngine;
pub use host::{SystemHost, UpdaterHost, resolving_symlinks_in_path};
pub use logic::{UpdateChannel, UpdateError, UpdateLogic, UpdateProgress, UpdateRelease, UpdaterPhase, WhatsNewPlan};
pub use release_notes::ReleaseNotes;
pub use service::{EventSink, UpdaterEvent, UpdaterService, UpdaterTimings, WhatsNew, error_key, keys};

/// Env var that points a dev build at a test feed (GitHub-shaped `/releases` list URL).
pub const FEED_ENV: &str = "EMBER_UPDATE_FEED";

/// Prod: always on, GitHub feed (env ignored — 1:1 with 1.7.1). Dev ("Ember RS"): only when
/// `EMBER_UPDATE_FEED` is set and non-empty.
pub fn system_engine() -> Option<UpdateEngine> {
    if ember_platform::flavor::identity().updater_enabled {
        return Some(UpdateEngine::github());
    }
    let feed = std::env::var(FEED_ENV).ok().filter(|s| !s.trim().is_empty())?;
    Some(UpdateEngine::with_feed(feed, ember_platform::paths::pending_update_dir()))
}

/// Whether the app should create the service and call `apply_pending_on_quit` / What's New.
pub fn is_enabled() -> bool {
    system_engine().is_some()
}

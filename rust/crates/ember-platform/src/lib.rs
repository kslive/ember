//! macOS platform services shared by every Ember crate.
//!
//! Contract: docs/rust-port/ARCHITECTURE.md §4.2 and `crates/ember-platform/API.md`. `flavor`
//! and `paths` are the single source of every identifier and path root.

#[cfg(all(feature = "prod", feature = "dev"))]
compile_error!("ember-platform: enable exactly one of the `prod` / `dev` features");

pub mod calendar;
pub mod flavor;
pub mod format;
pub mod fswatch;
pub mod http;
pub mod hw;
pub mod keychain;
pub mod log;
pub mod login_item;
pub mod main_thread;
pub mod notify;
pub mod pasteboard;
pub mod paths;
pub mod prefs;
pub mod sage;
pub mod workspace;

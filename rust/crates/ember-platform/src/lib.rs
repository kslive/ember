//! macOS platform services shared by every Ember crate.
//!
//! Contract: docs/rust-port/ARCHITECTURE.md §4.2. `flavor` and `paths` are the single source of
//! every identifier and path root.

pub mod flavor;
pub mod paths;

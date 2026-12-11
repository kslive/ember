//! Ember app (Rust port of Ember 1.7.1): app model, service wiring and lifecycle.
//! Screens/windows/menu bar live in the binary's UI layer and bind to `model` (see
//! `src/model/API.md`).

pub mod lifecycle;
pub mod model;
pub mod services;
/// QA-only main-window parking for the binary's `offscreen:on|off` (dev QA runs).
pub mod qa_park;
pub mod ui;

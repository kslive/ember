//! Screens, windows and menu bar (SwiftUI views of `native/App` + feature modules).
//! Module root owned by the App agent; each screen agent adds exactly its own `pub mod` lines.

pub mod menubar;
pub mod overlay;
pub mod root;
pub mod home;
pub mod recording;
mod transcript;
pub mod shell;
pub mod sidebar;
pub mod meeting;
pub mod onboarding;
pub mod settings;
pub mod whats_new;
pub mod whats_new_showcase;

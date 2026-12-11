//! Persistence: GRDB-compatible `ember.sqlite` (`MeetingStore`), device-bound secrets
//! (`secret_store`), the Templates folder store (`TemplateStore`) and the dev data import.
//! API: `crates/ember-store/API.md`.

pub mod dev_import;
pub mod meeting_store;
pub mod secret_store;
mod swift_json;
pub mod template_store;

pub use meeting_store::MeetingStore;
pub use template_store::TemplateStore;

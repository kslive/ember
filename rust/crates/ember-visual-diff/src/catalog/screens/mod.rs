//! App screens, one file per screen owner, each exposing `pub fn cases() -> Vec<Case>`.
//! Add a file: `pub mod <area>;` here and extend `cases()`.

pub mod meeting;
pub mod overlay;
pub mod settings;
pub mod shell;

use super::Case;

pub fn cases() -> Vec<Case> {
    let mut v = shell::cases();
    v.extend(meeting::cases());
    v.extend(settings::cases());
    v.extend(overlay::cases());
    v
}

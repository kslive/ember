//! Port of `Core/Integrations/SageIntegration.swift`: open exported notes in Sage
//! (`com.sage.app`) via `sage://open?path=<file>[&root=<vault>]`.

use std::path::{Path, PathBuf};

use crate::workspace;

pub const BUNDLE_ID: &str = "com.sage.app";

/// Canonical `/Applications/Sage.app` first; the LaunchServices lookup is only a fallback and
/// is rejected when the path is missing or inside Trash / Xcode build folders.
pub fn app_url() -> Option<PathBuf> {
    let canonical = PathBuf::from("/Applications/Sage.app");
    if canonical.exists() {
        return Some(canonical);
    }
    let url = workspace::url_for_application(BUNDLE_ID)?;
    let s = url.to_string_lossy();
    if !url.exists() || s.contains("/.Trash/") || s.contains("/Build/Products/") || s.contains("/DerivedData/") {
        return None;
    }
    Some(url)
}

pub fn is_installed() -> bool {
    app_url().is_some()
}

/// Deep link for a note path (`SageIntegration.openURL(forPath:root:)`); `root` is added only
/// when non-empty.
pub fn open_url(path: &str, root: Option<&str>) -> Option<String> {
    let mut items = vec![("path", path)];
    if let Some(r) = root.filter(|r| !r.is_empty()) {
        items.push(("root", r));
    }
    workspace::url_with_query("sage", "open", &items)
}

/// Opens `file` in Sage: the deep link when some app handles it, else just launches Sage.
/// No-op when Sage is not installed.
pub fn open(file: &Path, root: Option<&str>) {
    let Some(sage) = app_url() else { return };
    match open_url(&file.to_string_lossy(), root) {
        Some(link) if workspace::url_for_application_to_open(&link).is_some() => {
            workspace::open_url(&link);
        }
        _ => workspace::open_application(&sage),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_shape() {
        assert_eq!(open_url("/tmp/a.md", None).as_deref(), Some("sage://open?path=/tmp/a.md"));
        assert_eq!(open_url("/tmp/a.md", Some("")).as_deref(), Some("sage://open?path=/tmp/a.md"));
        assert_eq!(open_url("/tmp/a.md", Some("/v")).as_deref(), Some("sage://open?path=/tmp/a.md&root=/v"));
    }
}

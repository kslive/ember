//! `NSOpenPanel.runModal()` as SettingsView uses it (export/data folder pickers, template import).

use std::path::PathBuf;

use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{NSArray, NSString, NSURL};

use super::app::mtm;

#[derive(Clone, Debug, Default)]
pub struct OpenPanelOptions {
    pub can_choose_files: bool,
    pub can_choose_directories: bool,
    pub allows_multiple_selection: bool,
    pub can_create_directories: bool,
    /// Allowed filename extensions (`UTType(filenameExtension:)` in Swift).
    pub allowed_extensions: Vec<String>,
    pub prompt: Option<String>,
    pub message: Option<String>,
    pub directory: Option<PathBuf>,
}

impl OpenPanelOptions {
    /// SettingsView.swift:685 — choose one folder, prompt = `common.choose`.
    pub fn folder(prompt: &str) -> OpenPanelOptions {
        OpenPanelOptions {
            can_choose_directories: true,
            can_choose_files: false,
            allows_multiple_selection: false,
            can_create_directories: true,
            prompt: Some(prompt.into()),
            ..Default::default()
        }
    }

    /// SettingsView.swift:1060 — one `.md` file.
    pub fn markdown_file() -> OpenPanelOptions {
        OpenPanelOptions { can_choose_files: true, allowed_extensions: vec!["md".into()], ..Default::default() }
    }
}

/// Runs the panel modally; `None` when cancelled.
pub fn open_panel(opts: &OpenPanelOptions) -> Option<Vec<PathBuf>> {
    let panel = configured_panel(opts);
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    let urls = panel.URLs();
    Some(urls.iter().filter_map(|u| u.path().map(|p| PathBuf::from(p.to_string()))).collect())
}

/// Builds the configured panel without running it (used by `open_panel` and tests).
pub fn configured_panel(opts: &OpenPanelOptions) -> objc2::rc::Retained<NSOpenPanel> {
    let panel = NSOpenPanel::openPanel(mtm());
    panel.setCanChooseFiles(opts.can_choose_files);
    panel.setCanChooseDirectories(opts.can_choose_directories);
    panel.setAllowsMultipleSelection(opts.allows_multiple_selection);
    panel.setCanCreateDirectories(opts.can_create_directories);
    if !opts.allowed_extensions.is_empty() {
        // Same effect as `allowedContentTypes = [UTType(filenameExtension:)]` without the
        // UniformTypeIdentifiers dependency.
        let exts: Vec<_> = opts.allowed_extensions.iter().map(|e| NSString::from_str(e)).collect();
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&exts)));
    }
    if let Some(p) = &opts.prompt {
        panel.setPrompt(Some(&NSString::from_str(p)));
    }
    if let Some(m) = &opts.message {
        panel.setMessage(Some(&NSString::from_str(m)));
    }
    if let Some(d) = &opts.directory {
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&d.to_string_lossy()))));
    }
    panel
}

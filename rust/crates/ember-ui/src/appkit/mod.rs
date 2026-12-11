//! Thin, safe AppKit wrappers the engine mounts (ticket T10, owner UINative).
//!
//! Windows, the overlay panel, the status item, popovers and the open panel take/return plain
//! AppKit objects; in-tree controls (`TextField`, `SecureField`, `Picker::menu`, `Menu`,
//! `WebViewHost`, `ProgressView`) are `NativeSpec`s returned as `View`s. Menus reuse
//! `crate::native::{MenuItem, build_menu}`; key monitors/cursors live in `crate::events`.
//! Everything must run on the main thread. See API.md §7a.

pub mod app;
mod dynamic_menu;
pub mod open_panel;
pub mod overlay;
pub mod picker;
pub mod popover;
pub mod progress;
pub mod status_item;
pub mod text_field;
pub mod webview;
pub mod window;

pub use app::{ActivationPolicy, AppCallbacks, TerminateReply};
pub use open_panel::{open_panel, OpenPanelOptions};
pub use overlay::OverlayPanel;
pub use picker::{Menu, MenuLabel, MenuStyle, Picker};
pub use popover::{present_popover, PopoverHandle};
pub use progress::ProgressView;
pub use status_item::StatusItem;
pub use text_field::{SecureField, TextField};
pub use webview::{WebViewConfig, WebViewController, WebViewHost};
pub use window::{MainWindow, WindowConfig};

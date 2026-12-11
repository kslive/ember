//! `NSStatusItem` for SwiftUI's `MenuBarExtra` (menu style): SF Symbol label and a menu
//! rebuilt from a closure every time it opens (`menuNeedsUpdate:`), so titles and
//! Pause/Resume/Stop always reflect current state.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSImage, NSMenu, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::NSString;

use super::app::mtm;
use super::dynamic_menu::{refill, MenuSource};
use crate::native::MenuItem;

pub struct StatusItem {
    item: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    source: Retained<MenuSource>,
    removed: Cell<bool>,
}

impl StatusItem {
    /// `NSStatusBar.system.statusItem(withLength: .variable)`.
    pub fn new() -> StatusItem {
        let mtm = mtm();
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let source = MenuSource::new(false);
        menu.setDelegate(Some(ProtocolObject::from_ref(&*source)));
        item.setMenu(Some(&menu));
        StatusItem { item, menu, source, removed: Cell::new(false) }
    }

    /// SF Symbol label (`waveform` idle, `waveform.circle.fill` while recording); template image
    /// so the menu bar tints it.
    pub fn set_symbol(&self, name: &str, accessibility: &str) {
        let Some(button) = self.item.button(mtm()) else { return };
        let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(name),
            Some(&NSString::from_str(accessibility)),
        );
        if let Some(img) = &img {
            img.setTemplate(true);
        }
        button.setImage(img.as_deref());
    }

    /// Menu content, rebuilt on every open.
    pub fn set_menu(&self, build: impl Fn() -> Vec<MenuItem> + 'static) {
        refill(&self.menu, &build(), false);
        self.source.set_build(build);
    }

    /// Takes the item out of the menu bar; its menu keeps working programmatically
    /// (`rebuild_now`). Unlike `isVisible = false`, this persists nothing: AppKit writes
    /// `NSStatusItem VisibleCC <autosave name>` into the app's defaults domain for a hidden item,
    /// which would hide the icon in every later launch sharing the bundle id.
    pub fn remove_from_menu_bar(&self) {
        // Idempotent: `Drop` removes too, and the item must leave the bar exactly once.
        if !self.removed.replace(true) {
            NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
        }
    }

    pub fn ns_status_item(&self) -> &NSStatusItem {
        &self.item
    }

    /// Current menu (for tests: triggers the same rebuild `menuNeedsUpdate:` does).
    pub fn rebuild_now(&self) -> Retained<NSMenu> {
        self.source.rebuild(&self.menu);
        self.menu.clone()
    }
}

impl Default for StatusItem {
    fn default() -> Self {
        StatusItem::new()
    }
}

impl Drop for StatusItem {
    fn drop(&mut self) {
        self.menu.setDelegate(None);
        self.remove_from_menu_bar();
    }
}

//! An `NSMenuDelegate` that rebuilds its menu from a closure in `menuNeedsUpdate:`
//! (status-item menu, SwiftUI `Menu` content), so items always reflect current state.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::{NSMenu, NSMenuDelegate, NSMenuItem};
use objc2_foundation::NSObjectProtocol;

use super::app::mtm;
use crate::guard::contain;
use crate::native::{build_menu, MenuItem};

type BuildFn = Rc<dyn Fn() -> Vec<MenuItem>>;

pub struct MenuSourceIvars {
    build: RefCell<Option<BuildFn>>,
    /// Pull-down popup buttons use item 0 as their (invisible) title item.
    title_item: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIMenuSource"]
    #[ivars = MenuSourceIvars]
    pub(crate) struct MenuSource;

    unsafe impl NSObjectProtocol for MenuSource {}

    unsafe impl NSMenuDelegate for MenuSource {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            contain("MenuSource.menuNeedsUpdate", || self.rebuild(menu));
        }
    }
);

impl MenuSource {
    pub(crate) fn new(title_item: bool) -> Retained<MenuSource> {
        let this = MenuSource::alloc(mtm())
            .set_ivars(MenuSourceIvars { build: RefCell::new(None), title_item: Cell::new(title_item) });
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }

    pub(crate) fn set_build(&self, f: impl Fn() -> Vec<MenuItem> + 'static) {
        // Re-entrant (set during a rebuild's user callback): skip, the next render sets it again.
        if let Ok(mut b) = self.ivars().build.try_borrow_mut() {
            *b = Some(Rc::new(f));
        }
    }

    pub(crate) fn rebuild(&self, menu: &NSMenu) {
        // Clone the builder out so no borrow is held across user code or AppKit.
        let build = self.ivars().build.try_borrow().ok().and_then(|b| b.clone());
        let Some(build) = build else { return };
        let items = build();
        refill(menu, &items, self.ivars().title_item.get());
    }
}

/// Replaces `menu`'s items with freshly built ones (plus an empty title item for pull-downs).
pub(crate) fn refill(menu: &NSMenu, items: &[MenuItem], title_item: bool) {
    menu.removeAllItems();
    if title_item {
        menu.addItem(&NSMenuItem::new(mtm()));
    }
    let built = build_menu(items);
    // Move the items over (an item can belong to only one menu).
    for item in built.itemArray().iter() {
        built.removeItem(&item);
        menu.addItem(&item);
    }
}

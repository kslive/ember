//! SwiftUI `Picker` with `.pickerStyle(.menu)` and `Menu` with `.menuStyle(.borderlessButton)`.
//!
//! Ground truth (SwiftUI probe on macOS 26):
//! - `.menu` Picker → `NSPopUpButton` pullsDown = false, bordered, bezel style 1 (push), regular
//!   control size, 13 pt system font, one menu item per option with the selected one checked;
//!   the host is the button's intrinsic size (`.fixedSize()`), e.g. 94.5×24 for "Auto/Russian".
//! - borderless `Menu` → `NSPopUpButton` pullsDown = true, bordered = false; the label is reduced
//!   to an attributed title (label font + colour) and an optional SF Symbol image — custom label
//!   padding/overlays are NOT rendered by SwiftUI; arrow indicator unless `.menuIndicator(.hidden)`;
//!   the button sits at x −5, width +5 inside a host of its intrinsic size.

use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, MainThreadOnly};
use objc2_app_kit::{
    NSBezelStyle, NSControlSize, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage, NSMenu,
    NSAttributedStringNSStringDrawing, NSMenuItem, NSPopUpArrowPosition, NSPopUpButton, NSPopUpButtonCell, NSView,
};
use objc2_foundation::{ns_string, NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::app::{mtm, retain_with};
use super::dynamic_menu::{refill, MenuSource};
use crate::color::Color;
use crate::env::Env;
use crate::font::Font;
use crate::geometry::{Proposal, Size};
use crate::guard::contain;
use crate::native::{ActionTarget, MenuItem, NativeCx, NativeSpec, NativeView};
use crate::state::Binding;
use crate::view::{IntoView, View};

/// Horizontal overhang of a borderless pull-down inside its host.
pub const MENU_BUTTON_INSET_X: f64 = 5.0;

define_class!(
    /// Flipped host laying its single subview out at x −5, width +5.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIMenuButtonHost"]
    pub struct MenuButtonHost;

    impl MenuButtonHost {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews(&self, _old: NSSize) {
            contain("MenuButtonHost.resizeSubviewsWithOldSize", || {
                let b = self.bounds();
                for v in self.subviews().iter() {
                    v.setFrame(menu_button_frame(b.size));
                }
            });
        }
    }
);

pub fn menu_button_frame(size: NSSize) -> NSRect {
    NSRect::new(NSPoint::new(-MENU_BUTTON_INSET_X, 0.0), NSSize::new(size.width + MENU_BUTTON_INSET_X, size.height))
}

fn popup(pulls_down: bool) -> Retained<NSPopUpButton> {
    let mtm = mtm();
    NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, pulls_down)
}

static TARGET_KEY: u8 = 0;
static SOURCE_KEY: u8 = 0;

// ---------------------------------------------------------------- Picker(.menu)

struct PickerSpec<T> {
    selection: Binding<T>,
    options: Vec<(T, String)>,
}

impl<T: Clone + PartialEq + 'static> PickerSpec<T> {
    fn sync(&self, b: &NSPopUpButton, cx: &NativeCx) {
        let titles: Vec<String> = b.itemTitles().iter().map(|s| s.to_string()).collect();
        let want: Vec<&str> = self.options.iter().map(|(_, t)| t.as_str()).collect();
        if titles != want {
            b.removeAllItems();
            for t in &want {
                b.addItemWithTitle(&NSString::from_str(t));
            }
        }
        let sel = self.selection.get();
        let idx = self.options.iter().position(|(v, _)| *v == sel).map(|i| i as isize).unwrap_or(-1);
        if b.indexOfSelectedItem() != idx {
            b.selectItemAtIndex(idx);
        }
        b.setEnabled(cx.enabled);
        // Selection writes back through the latest binding.
        let binding = self.selection.clone();
        let values: Vec<T> = self.options.iter().map(|(v, _)| v.clone()).collect();
        let weak_button = objc2::rc::Weak::from(b);
        let t = ActionTarget::new(
            mtm(),
            Rc::new(move || {
                let Some(b) = weak_button.load() else { return };
                let i = b.indexOfSelectedItem();
                if let Some(v) = usize::try_from(i).ok().and_then(|i| values.get(i)) {
                    binding.set(v.clone());
                }
            }),
        );
        // SAFETY: target retained by association below (NSControl.target is weak).
        unsafe {
            b.setTarget(Some(&t));
            b.setAction(Some(ActionTarget::action()));
        }
        retain_with(b, &TARGET_KEY, &t);
    }
}

fn picker_button() -> Retained<NSPopUpButton> {
    let b = popup(false);
    b.setBezelStyle(NSBezelStyle::Push);
    b.setControlSize(NSControlSize::Regular);
    b.setFont(Some(&NSFont::systemFontOfSize(NSFont::systemFontSize())));
    b
}

impl<T: Clone + PartialEq + 'static> NativeSpec for PickerSpec<T> {
    fn kind(&self) -> &'static str {
        "ember.picker.menu"
    }
    fn make(&self, cx: &NativeCx) -> Retained<NSView> {
        let b = picker_button();
        self.sync(&b, cx);
        Retained::into_super(Retained::into_super(Retained::into_super(b)))
    }
    fn update(&self, view: &NSView, cx: &NativeCx) {
        if let Some(b) = view.downcast_ref::<NSPopUpButton>() {
            self.sync(b, cx);
        }
    }
    fn size_that_fits(&self, _p: Proposal, _env: &Env) -> Size {
        let font = NSFont::systemFontOfSize(NSFont::systemFontSize());
        let widest = self.options.iter().map(|(_, t)| title_width(t, &font)).fold(0.0, f64::max);
        // The popup's height is fixed (system font); measuring builds a throwaway NSPopUpButton.
        thread_local! {
            static HEIGHT: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
        }
        let h = HEIGHT.with(|c| match c.get() {
            Some(h) => h,
            None => {
                let b = picker_button();
                b.addItemWithTitle(ns_string!("Ag"));
                let h = b.intrinsicContentSize().height;
                c.set(Some(h));
                h
            }
        });
        Size::new(swiftui_popup_width(widest), h)
    }
}

/// Unrounded typographic width of `s` in `font`.
fn title_width(s: &str, font: &NSFont) -> f64 {
    // SAFETY: AppKit attribute-name constant.
    let key = unsafe { NSFontAttributeName };
    let attrs = NSDictionary::from_slices(&[key], &[font.as_ref() as &AnyObject]);
    // SAFETY: valid string and attributes.
    let a = unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(s), Some(&attrs)) };
    a.size().width
}

/// Width SwiftUI gives a `.menu` picker: widest title + 47.5 pt of bezel/arrow chrome, rounded
/// UP to the half point (AppKit's own `NSPopUpButton` rounds the title up to a whole point +
/// 48, i.e. 0.5–1 pt wider). Fitted on 6 option sets in a SwiftUI probe, all exact.
pub fn swiftui_popup_width(widest_title: f64) -> f64 {
    ((widest_title + 47.5) * 2.0).ceil() / 2.0
}

/// SwiftUI `Picker`.
pub struct Picker;

impl Picker {
    /// `Picker(selection:) { … }.pickerStyle(.menu).labelsHidden()`.
    pub fn menu<T: Clone + PartialEq + 'static>(selection: Binding<T>, options: Vec<(T, String)>) -> View {
        NativeView::new(Rc::new(PickerSpec { selection, options }))
    }
}

// ---------------------------------------------------------------- Menu(.borderlessButton)

/// What survives of a SwiftUI `Menu` label on macOS: text, optional SF Symbol, font, colour.
#[derive(Clone, Debug, Default)]
pub struct MenuLabel {
    pub title: String,
    pub symbol: Option<String>,
    /// Label `.font`; `None` = inherited environment font.
    pub font: Option<Font>,
    /// Label `.foregroundStyle`; `None` = `controlTextColor`.
    pub color: Option<Color>,
}

impl MenuLabel {
    pub fn text(title: &str) -> MenuLabel {
        MenuLabel { title: title.into(), ..Default::default() }
    }
    pub fn symbol(mut self, name: &str) -> MenuLabel {
        self.symbol = Some(name.into());
        self
    }
    pub fn font(mut self, f: Font) -> MenuLabel {
        self.font = Some(f);
        self
    }
    pub fn color(mut self, c: Color) -> MenuLabel {
        self.color = Some(c);
        self
    }
}

struct MenuSpec {
    label: MenuLabel,
    items: Rc<dyn Fn() -> Vec<MenuItem>>,
    indicator: bool,
}

impl MenuSpec {
    fn configure(&self, b: &NSPopUpButton, font: &Font, cx: Option<&NativeCx>) {
        b.setBordered(false);
        if let Some(cell) = b.cell().and_then(|c| c.downcast::<NSPopUpButtonCell>().ok()) {
            cell.setArrowPosition(if self.indicator { NSPopUpArrowPosition::ArrowAtCenter } else { NSPopUpArrowPosition::NoArrow });
        }
        let ns_font = font.ns_font();
        let scheme = cx.map(|c| c.scheme()).unwrap_or_default();
        let color = match &self.label.color {
            Some(c) => c.ns(scheme),
            None => objc2_app_kit::NSColor::controlTextColor(),
        };
        // SAFETY: AppKit attribute-name constants.
        let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
        let vals: [&AnyObject; 2] = [ns_font.as_ref(), color.as_ref()];
        let attrs = NSDictionary::from_slices(&keys, &vals);
        // SAFETY: valid string and attributes.
        let title = unsafe {
            NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(&self.label.title), Some(&attrs))
        };
        let image = self.label.symbol.as_deref().and_then(|s| NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(s), None));
        // The button face shows the cell's own item (not menu item 0, the pull-down's hidden title item).
        let face = NSMenuItem::new(mtm());
        face.setTitle(&NSString::from_str(&self.label.title));
        face.setAttributedTitle(Some(&title));
        face.setImage(image.as_deref());
        if let Some(cell) = b.cell().and_then(|c| c.downcast::<NSPopUpButtonCell>().ok()) {
            cell.setUsesItemFromMenu(false);
            cell.setMenuItem(Some(&face));
        }
        if let Some(cx) = cx {
            b.setEnabled(cx.enabled);
        }
    }

    fn label_font(&self, env_font: Option<Font>) -> Font {
        self.label.font.clone().or(env_font).unwrap_or_else(Font::body)
    }
}

impl NativeSpec for MenuSpec {
    fn kind(&self) -> &'static str {
        "ember.menu.borderless"
    }
    fn make(&self, cx: &NativeCx) -> Retained<NSView> {
        let host: Retained<MenuButtonHost> = unsafe { msg_send![MenuButtonHost::alloc(mtm()), initWithFrame: NSRect::ZERO] };
        let b = popup(true);
        let menu = NSMenu::new(mtm());
        menu.setAutoenablesItems(false);
        let source = MenuSource::new(true);
        let items = self.items.clone();
        source.set_build(move || items());
        menu.setDelegate(Some(ProtocolObject::from_ref(&*source)));
        retain_with(&menu, &SOURCE_KEY, &source);
        refill(&menu, &(self.items)(), true);
        b.setMenu(Some(&menu));
        self.configure(&b, &self.label_font(Some(cx.font())), Some(cx));
        b.setFrame(menu_button_frame(NSSize::ZERO));
        host.addSubview(&b);
        Retained::into_super(host)
    }
    fn update(&self, view: &NSView, cx: &NativeCx) {
        let Some(b) = view.subviews().firstObject().and_then(|v| v.downcast::<NSPopUpButton>().ok()) else { return };
        if let Some(menu) = b.menu()
            && let Some(d) = menu.delegate()
        {
            // SAFETY: we only install `MenuSource` delegates on our menus.
            let obj: Retained<AnyObject> = unsafe { Retained::cast_unchecked(d) };
            if let Ok(src) = obj.downcast::<MenuSource>() {
                let items = self.items.clone();
                src.set_build(move || items());
            }
        }
        self.configure(&b, &self.label_font(Some(cx.font())), Some(cx));
    }
    fn size_that_fits(&self, _p: Proposal, env: &Env) -> Size {
        // Measuring builds a throwaway NSPopUpButton (~0.1 ms, notification registrations
        // included) and layout asks on every render: memoized by what the face shows
        // (title, symbol, font and whether the indicator arrow takes space).
        type Measured = (String, Option<String>, Font, bool, Size);
        thread_local! {
            static SIZES: std::cell::RefCell<Vec<Measured>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let font = self.label_font(env.font.clone());
        let hit = SIZES.with(|c| {
            c.borrow()
                .iter()
                .find(|(t, s, f, i, _)| *t == self.label.title && *s == self.label.symbol && *f == font && *i == self.indicator)
                .map(|e| e.4)
        });
        if let Some(s) = hit {
            return s;
        }
        let b = popup(true);
        b.setMenu(Some(&NSMenu::new(mtm())));
        self.configure(&b, &font, None);
        let s = b.intrinsicContentSize();
        let size = Size::new(s.width, s.height);
        SIZES.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() >= 64 {
                c.clear();
            }
            c.push((self.label.title.clone(), self.label.symbol.clone(), font, self.indicator, size));
        });
        size
    }
}

/// SwiftUI menu styles. Ember 1.7.1 only uses `.borderlessButton` (every `Menu` in the app sets
/// it), so that is the only style ported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MenuStyle {
    /// `.menuStyle(.borderlessButton)`.
    #[default]
    BorderlessButton,
}

/// SwiftUI `Menu { … } label: { … }`; items are rebuilt every time the menu opens.
pub struct Menu {
    label: MenuLabel,
    items: Rc<dyn Fn() -> Vec<MenuItem>>,
    style: MenuStyle,
    indicator: bool,
}

impl Menu {
    pub fn new(label: MenuLabel, items: impl Fn() -> Vec<MenuItem> + 'static) -> Menu {
        Menu { label, items: Rc::new(items), style: MenuStyle::BorderlessButton, indicator: true }
    }
    pub fn menu_style(mut self, s: MenuStyle) -> Menu {
        self.style = s;
        self
    }
    /// `.menuIndicator(.hidden)` = `false`.
    pub fn menu_indicator(mut self, visible: bool) -> Menu {
        self.indicator = visible;
        self
    }
}

impl IntoView for Menu {
    fn into_view(self) -> View {
        let MenuStyle::BorderlessButton = self.style;
        NativeView::new(Rc::new(MenuSpec { label: self.label, items: self.items, indicator: self.indicator }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_width_matches_swiftui_probe() {
        // (widest title width in system 13 pt, SwiftUI picker width)
        for (w, want) in [(46.998046875, 94.5), (28.03125, 76.0), (52.380859375, 100.0), (140.892578125, 188.5), (7.0966796875, 55.0), (55.9228515625, 103.5)] {
            assert_eq!(swiftui_popup_width(w), want);
        }
    }

    #[test]
    fn borderless_button_overhang() {
        let f = menu_button_frame(NSSize::new(120.0, 15.0));
        assert_eq!((f.origin.x, f.size.width), (-5.0, 125.0));
    }
}

//! SwiftUI `TextField` / `SecureField` with `.textFieldStyle(.plain)`.
//!
//! Ground truth (SwiftUI probe on macOS 26, NSHostingView hierarchy dump): an `NSTextField` /
//! `NSSecureTextField` with `bezeled = bordered = drawsBackground = false`, `focusRingType = .none`,
//! scrollable single-line cell (no wrapping, clipping), system placeholder rendering in the field
//! font. Its platform host is exactly one line tall (14 pt → 17, 13 pt mono → 16) and as wide as
//! the proposal; the text field inside sits at x −2 with width +4 (cell text inset). Vertical
//! centering in `.frame(height:)` is therefore plain layout: `size_that_fits` reports the one-line
//! height and the parent frame centers it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSControlTextEditingDelegate, NSFocusRingType, NSLineBreakMode, NSSecureTextField, NSTextField,
    NSTextFieldDelegate, NSTextView, NSView,
};
use objc2_foundation::{NSNotification, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use super::app::{mtm, retain_with};
use crate::env::Env;
use crate::events::{Key, KeyPressResult};
use crate::font::Font;
use crate::geometry::{Proposal, Size};
use crate::guard::contain;
use crate::native::{NativeCx, NativeSpec, NativeView};
use crate::state::Binding;
use crate::view::View;

/// Horizontal overhang of the NSTextField inside its host (cell text inset).
pub const FIELD_INSET_X: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFieldStyle {
    Plain,
    Secure,
}

// ---------------------------------------------------------------- host container

define_class!(
    /// Flipped host whose single subview (the field) is laid out at x −2, width +4.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIFieldHost"]
    pub struct FieldHost;

    impl FieldHost {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews(&self, _old: NSSize) {
            contain("FieldHost.resizeSubviewsWithOldSize", || {
                let b = self.bounds();
                for v in self.subviews().iter() {
                    v.setFrame(field_frame(b.size));
                }
            });
        }
    }
);

/// Frame of the text field inside a host of `size`.
pub fn field_frame(size: NSSize) -> NSRect {
    NSRect::new(NSPoint::new(-FIELD_INSET_X, 0.0), NSSize::new(size.width + 2.0 * FIELD_INSET_X, size.height))
}

// ---------------------------------------------------------------- delegate

pub struct FieldIvars {
    text: RefCell<Option<Binding<String>>>,
    cx: RefCell<NativeCx>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIFieldDelegate"]
    #[ivars = FieldIvars]
    struct FieldDelegate;

    unsafe impl NSObjectProtocol for FieldDelegate {}

    unsafe impl NSControlTextEditingDelegate for FieldDelegate {
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _control: &AnyObject, _tv: &NSTextView, command: Sel) -> bool {
            contain("FieldDelegate.control:textView:doCommandBySelector:", || self.command(command)).unwrap_or(false)
        }
    }

    unsafe impl NSTextFieldDelegate for FieldDelegate {}

    impl FieldDelegate {
        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, n: &NSNotification) {
            contain("FieldDelegate.controlTextDidChange", || {
                let Some(field) = n.object() else { return };
                let Ok(field) = field.downcast::<NSTextField>() else { return };
                let value = field.stringValue().to_string();
                let binding = self.ivars().text.try_borrow().ok().and_then(|b| b.clone());
                if let Some(b) = binding {
                    b.set(value);
                }
            });
        }

        #[unsafe(method(controlTextDidBeginEditing:))]
        fn did_begin(&self, _n: &NSNotification) {
            contain("FieldDelegate.controlTextDidBeginEditing", || {
                let focused = self.ivars().cx.try_borrow().ok().and_then(|c| c.focused.clone());
                if let Some(f) = focused
                    && !f.get()
                {
                    f.set(true);
                }
            });
        }

        #[unsafe(method(controlTextDidEndEditing:))]
        fn did_end(&self, _n: &NSNotification) {
            contain("FieldDelegate.controlTextDidEndEditing", || {
                let focused = self.ivars().cx.try_borrow().ok().and_then(|c| c.focused.clone());
                if let Some(f) = focused
                    && f.get()
                {
                    f.set(false);
                }
            });
        }
    }
);

/// Field-editor command → SwiftUI key for `.onKeyPress`.
pub fn command_key(command: Sel) -> Option<Key> {
    Some(if command == sel!(cancelOperation:) {
        Key::Escape
    } else if command == sel!(insertNewline:) {
        Key::Return
    } else if command == sel!(moveUp:) {
        Key::UpArrow
    } else if command == sel!(moveDown:) {
        Key::DownArrow
    } else if command == sel!(insertTab:) {
        Key::Tab
    } else {
        return None;
    })
}

impl FieldDelegate {
    fn new() -> Retained<FieldDelegate> {
        let this = FieldDelegate::alloc(mtm()).set_ivars(FieldIvars { text: RefCell::new(None), cx: RefCell::new(NativeCx::default()) });
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }

    /// `true` = handled (AppKit must not run the default command).
    fn command(&self, command: Sel) -> bool {
        let Some(key) = command_key(command) else { return false };
        let Ok(cx) = self.ivars().cx.try_borrow().map(|c| c.clone()) else { return false };
        if cx.key_press(key) == KeyPressResult::Handled {
            return true;
        }
        if key == Key::Return
            && let Some(submit) = &cx.on_submit
        {
            submit();
        }
        false
    }
}

// ---------------------------------------------------------------- spec

thread_local! {
    static LINE_HEIGHTS: RefCell<HashMap<Font, f64>> = RefCell::new(HashMap::new());
}

/// One-line height of a plain text field in `font` (the field's own intrinsic height).
pub fn field_line_height(font: &Font) -> f64 {
    if let Some(h) = LINE_HEIGHTS.with(|m| m.borrow().get(font).copied()) {
        return h;
    }
    let field = make_field(TextFieldStyle::Plain);
    field.setFont(Some(&font.ns_font()));
    let h = field.intrinsicContentSize().height;
    LINE_HEIGHTS.with(|m| m.borrow_mut().insert(font.clone(), h));
    h
}

fn make_field(style: TextFieldStyle) -> Retained<NSTextField> {
    let mtm = mtm();
    let field: Retained<NSTextField> = match style {
        TextFieldStyle::Plain => NSTextField::new(mtm),
        TextFieldStyle::Secure => Retained::into_super(NSSecureTextField::new(mtm)),
    };
    field.setBezeled(false);
    field.setBordered(false);
    field.setDrawsBackground(false);
    field.setFocusRingType(NSFocusRingType::None);
    field.setEditable(true);
    field.setSelectable(true);
    field.setLineBreakMode(NSLineBreakMode::ByClipping);
    if let Some(cell) = field.cell() {
        cell.setScrollable(true);
        cell.setWraps(false);
    }
    field
}

struct FieldSpec {
    style: TextFieldStyle,
    placeholder: String,
    text: Binding<String>,
}

fn field_of(view: &NSView) -> Option<Retained<NSTextField>> {
    view.subviews().firstObject()?.downcast::<NSTextField>().ok()
}

fn delegate_of(field: &NSTextField) -> Option<Retained<FieldDelegate>> {
    let d = field.delegate()?;
    // SAFETY: we only ever install `FieldDelegate`s on our fields.
    let obj: Retained<AnyObject> = unsafe { Retained::cast_unchecked(d) };
    obj.downcast::<FieldDelegate>().ok()
}

static DELEGATE_KEY: u8 = 0;

impl NativeSpec for FieldSpec {
    fn kind(&self) -> &'static str {
        match self.style {
            TextFieldStyle::Plain => "ember.textfield.plain",
            TextFieldStyle::Secure => "ember.securefield.plain",
        }
    }

    fn make(&self, cx: &NativeCx) -> Retained<NSView> {
        let host: Retained<FieldHost> = unsafe { msg_send![FieldHost::alloc(mtm()), initWithFrame: NSRect::ZERO] };
        let field = make_field(self.style);
        let delegate = FieldDelegate::new();
        // SAFETY: the delegate is retained by association with the field.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        retain_with(&field, &DELEGATE_KEY, &delegate);
        field.setFrame(field_frame(NSSize::ZERO));
        host.addSubview(&field);
        let host: Retained<NSView> = Retained::into_super(host);
        self.update(&host, cx);
        host
    }

    fn update(&self, view: &NSView, cx: &NativeCx) {
        let Some(field) = field_of(view) else { return };
        if let Some(d) = delegate_of(&field) {
            *d.ivars().text.borrow_mut() = Some(self.text.clone());
            *d.ivars().cx.borrow_mut() = cx.clone();
        }
        let font = cx.font().ns_font();
        if field.font().is_none_or(|f| !f.isEqual(Some(&font))) {
            field.setFont(Some(&font));
        }
        field.setTextColor(Some(&cx.foreground().ns(cx.scheme())));
        let ph = NSString::from_str(&self.placeholder);
        if field.placeholderString().is_none_or(|p| !p.isEqualToString(&ph)) {
            field.setPlaceholderString(Some(&ph));
        }
        let want = self.text.get();
        if field.stringValue().to_string() != want {
            field.setStringValue(&NSString::from_str(&want));
        }
        field.setEnabled(cx.enabled);
        // `.focused = true` is applied only in the key window: making a field first responder in
        // a non-key (background/hidden) window spawns the field editor and the input-source
        // indicator, which takes key and activates the app. Otherwise it stays pending;
        // `windowDidBecomeKey:` re-renders (window.rs / host) and this update applies it then.
        // Resigning (`.focused = false`, e.g. Esc in the search field) is safe in any window.
        if let (Some(focused), Some(window)) = (&cx.focused, view.window()) {
            let editing = field.currentEditor().is_some();
            if focused.get() && !editing && window.isKeyWindow() {
                window.makeFirstResponder(Some(&field));
            } else if !focused.get() && editing {
                window.makeFirstResponder(None);
            }
        }
    }

    fn size_that_fits(&self, p: Proposal, env: &Env) -> Size {
        let font = env.font.clone().unwrap_or_else(Font::body);
        let h = field_line_height(&font);
        let w = match p.width {
            Some(w) if w.is_finite() => w,
            // Ideal width: the placeholder (SwiftUI sizes an unconstrained plain field to its prompt).
            _ => placeholder_width(&self.placeholder, &font),
        };
        Size::new(w, h)
    }

    fn unmount(&self, view: &NSView) {
        if let Some(field) = field_of(view)
            && let Some(d) = delegate_of(&field)
        {
            *d.ivars().text.borrow_mut() = None;
            *d.ivars().cx.borrow_mut() = NativeCx::default();
        }
    }
}

/// Width of `s` as a label in `font`, memoized: layout asks on every render and measuring builds a
/// throwaway `NSTextField`.
fn placeholder_width(s: &str, font: &Font) -> f64 {
    thread_local! {
        static WIDTHS: RefCell<HashMap<(String, Font), f64>> = RefCell::new(HashMap::new());
    }
    let key = (s.to_string(), font.clone());
    if let Some(w) = WIDTHS.with(|m| m.borrow().get(&key).copied()) {
        return w;
    }
    let label = NSTextField::labelWithString(&NSString::from_str(s), mtm());
    label.setFont(Some(&font.ns_font()));
    let w = label.intrinsicContentSize().width.ceil();
    WIDTHS.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= 256 {
            m.clear();
        }
        m.insert(key, w);
    });
    w
}

/// SwiftUI `TextField(placeholder, text:)` + `.textFieldStyle(.plain)`.
pub struct TextField;

impl TextField {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(placeholder: &str, text: Binding<String>) -> View {
        NativeView::new(Rc::new(FieldSpec { style: TextFieldStyle::Plain, placeholder: placeholder.into(), text }))
    }
}

/// SwiftUI `SecureField(placeholder, text:)` + `.textFieldStyle(.plain)`.
pub struct SecureField;

impl SecureField {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(placeholder: &str, text: Binding<String>) -> View {
        NativeView::new(Rc::new(FieldSpec { style: TextFieldStyle::Secure, placeholder: placeholder.into(), text }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_overhangs_host_by_two_points() {
        let f = field_frame(NSSize::new(292.0, 17.0));
        assert_eq!((f.origin.x, f.size.width, f.size.height), (-2.0, 296.0, 17.0));
    }

    #[test]
    fn commands_map_to_keys() {
        assert_eq!(command_key(sel!(cancelOperation:)), Some(Key::Escape));
        assert_eq!(command_key(sel!(moveDown:)), Some(Key::DownArrow));
        assert_eq!(command_key(sel!(insertNewline:)), Some(Key::Return));
        assert_eq!(command_key(sel!(deleteBackward:)), None);
    }
}

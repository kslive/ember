//! Gestures, keyboard types, local key monitors and cursors.

use std::cell::RefCell;
use std::ops::BitOr;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSCursor, NSEvent, NSEventMask, NSEventModifierFlags, NSText};

use crate::geometry::{Point, Size};
use crate::view::{CoordinateSpace, Cursor};

/// SwiftUI `DragGesture.Value`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragValue {
    pub location: Point,
    pub start_location: Point,
    pub translation: Size,
}

/// SwiftUI `DragGesture(minimumDistance:coordinateSpace:)` with `onChanged` / `onEnded`.
pub struct DragGesture {
    pub(crate) min_distance: f64,
    pub(crate) space: CoordinateSpace,
    pub(crate) on_changed: Option<Box<dyn Fn(DragValue)>>,
    pub(crate) on_ended: Option<Box<dyn Fn(DragValue)>>,
}

impl Default for DragGesture {
    fn default() -> Self {
        DragGesture::new()
    }
}

impl DragGesture {
    /// SwiftUI default minimum distance is 10 pt.
    pub fn new() -> DragGesture {
        DragGesture { min_distance: 10.0, space: CoordinateSpace::Local, on_changed: None, on_ended: None }
    }
    pub fn minimum_distance(mut self, d: f64) -> Self {
        self.min_distance = d;
        self
    }
    pub fn coordinate_space(mut self, s: CoordinateSpace) -> Self {
        self.space = s;
        self
    }
    pub fn on_changed(mut self, f: impl Fn(DragValue) + 'static) -> Self {
        self.on_changed = Some(Box::new(f));
        self
    }
    pub fn on_ended(mut self, f: impl Fn(DragValue) + 'static) -> Self {
        self.on_ended = Some(Box::new(f));
        self
    }
}

/// Modifier key set (`EventModifiers`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Modifiers(pub u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const COMMAND: Modifiers = Modifiers(1);
    pub const SHIFT: Modifiers = Modifiers(2);
    pub const OPTION: Modifiers = Modifiers(4);
    pub const CONTROL: Modifiers = Modifiers(8);
    pub fn contains(self, o: Modifiers) -> bool {
        self.0 & o.0 == o.0
    }
    pub(crate) fn from_ns(f: NSEventModifierFlags) -> Modifiers {
        let mut m = 0;
        if f.contains(NSEventModifierFlags::Command) {
            m |= 1;
        }
        if f.contains(NSEventModifierFlags::Shift) {
            m |= 2;
        }
        if f.contains(NSEventModifierFlags::Option) {
            m |= 4;
        }
        if f.contains(NSEventModifierFlags::Control) {
            m |= 8;
        }
        Modifiers(m)
    }
    pub(crate) fn to_ns(self) -> NSEventModifierFlags {
        let mut f = NSEventModifierFlags::empty();
        if self.contains(Modifiers::COMMAND) {
            f |= NSEventModifierFlags::Command;
        }
        if self.contains(Modifiers::SHIFT) {
            f |= NSEventModifierFlags::Shift;
        }
        if self.contains(Modifiers::OPTION) {
            f |= NSEventModifierFlags::Option;
        }
        if self.contains(Modifiers::CONTROL) {
            f |= NSEventModifierFlags::Control;
        }
        f
    }
}

impl BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, o: Modifiers) -> Modifiers {
        Modifiers(self.0 | o.0)
    }
}

/// Named keys (`KeyEquivalent` / `KeyPress`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Escape,
    Return,
    Delete,
    ForwardDelete,
    Tab,
    Space,
    UpArrow,
    DownArrow,
    LeftArrow,
    RightArrow,
    Home,
    End,
    PageUp,
    PageDown,
}

impl Key {
    /// macOS virtual key codes.
    pub fn from_key_code(code: u16) -> Option<Key> {
        Some(match code {
            53 => Key::Escape,
            36 | 76 => Key::Return,
            51 => Key::Delete,
            117 => Key::ForwardDelete,
            48 => Key::Tab,
            49 => Key::Space,
            126 => Key::UpArrow,
            125 => Key::DownArrow,
            123 => Key::LeftArrow,
            124 => Key::RightArrow,
            115 => Key::Home,
            119 => Key::End,
            116 => Key::PageUp,
            121 => Key::PageDown,
            _ => return None,
        })
    }
}

/// SwiftUI `KeyEquivalent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyEquivalent {
    Char(char),
    Key(Key),
}

impl KeyEquivalent {
    /// AppKit `keyEquivalent` string.
    pub fn ns_string(&self) -> String {
        match self {
            KeyEquivalent::Char(c) => c.to_string(),
            KeyEquivalent::Key(k) => match k {
                Key::Escape => "\u{1b}".into(),
                Key::Return => "\r".into(),
                Key::Delete => "\u{8}".into(),
                Key::ForwardDelete => "\u{7f}".into(),
                Key::Tab => "\t".into(),
                Key::Space => " ".into(),
                Key::UpArrow => "\u{F700}".into(),
                Key::DownArrow => "\u{F701}".into(),
                Key::LeftArrow => "\u{F702}".into(),
                Key::RightArrow => "\u{F703}".into(),
                Key::Home => "\u{F729}".into(),
                Key::End => "\u{F72B}".into(),
                Key::PageUp => "\u{F72C}".into(),
                Key::PageDown => "\u{F72D}".into(),
            },
        }
    }
    /// Whether `ev` triggers this equivalent with `required` modifiers, like an `NSMenuItem` key
    /// equivalent: modifiers must match exactly, except that Shift may be implied by the character
    /// (`"?"` on a US layout is ⇧/; an uppercase letter implies Shift). On a non-Latin layout
    /// (Russian, Greek…) the character comes from the key's US-QWERTY position, as AppKit does
    /// for ⌘ shortcuts, so ⌘R still fires on the key labelled "К".
    pub(crate) fn matches(&self, ev: &KeyEvent, required: Modifiers) -> bool {
        const SHIFT: u8 = Modifiers::SHIFT.0;
        match self {
            KeyEquivalent::Key(k) => ev.key == Some(*k) && ev.modifiers == required,
            KeyEquivalent::Char(c) => {
                let shifted = ev.modifiers.0 & SHIFT != 0;
                if (ev.modifiers.0 & !SHIFT) != (required.0 & !SHIFT) {
                    return false;
                }
                // The character the key types with Shift state but no other modifiers.
                let typed: Option<char> = {
                    let mut it = ev.chars_ignoring_modifiers.chars();
                    match (it.next(), it.next()) {
                        (Some(ch), None) if ch.is_ascii() => Some(ch),
                        // Non-Latin layout: the US-QWERTY character of the physical key.
                        _ => us_qwerty_char(ev.key_code, shifted),
                    }
                };
                let Some(typed) = typed else { return false };
                if required.contains(Modifiers::SHIFT) || c.is_ascii_uppercase() {
                    // Explicit or letter-implied Shift: compare case-insensitively.
                    shifted && typed.eq_ignore_ascii_case(c)
                } else if shifted {
                    // Shift only when the equivalent itself is a shifted symbol ("?", "+", …).
                    typed == *c && !c.is_ascii_alphanumeric()
                } else {
                    typed.eq_ignore_ascii_case(c)
                }
            }
        }
    }
}

/// Character of an ANSI key code on the US-QWERTY layout (letters, digits, punctuation).
fn us_qwerty_char(code: u16, shift: bool) -> Option<char> {
    const PLAIN: [(u16, char, char); 47] = [
        (0, 'a', 'A'), (11, 'b', 'B'), (8, 'c', 'C'), (2, 'd', 'D'), (14, 'e', 'E'), (3, 'f', 'F'), (5, 'g', 'G'), (4, 'h', 'H'),
        (34, 'i', 'I'), (38, 'j', 'J'), (40, 'k', 'K'), (37, 'l', 'L'), (46, 'm', 'M'), (45, 'n', 'N'), (31, 'o', 'O'), (35, 'p', 'P'),
        (12, 'q', 'Q'), (15, 'r', 'R'), (1, 's', 'S'), (17, 't', 'T'), (32, 'u', 'U'), (9, 'v', 'V'), (13, 'w', 'W'), (7, 'x', 'X'),
        (16, 'y', 'Y'), (6, 'z', 'Z'), (29, '0', ')'), (18, '1', '!'), (19, '2', '@'), (20, '3', '#'), (21, '4', '$'), (23, '5', '%'),
        (22, '6', '^'), (26, '7', '&'), (28, '8', '*'), (25, '9', '('), (27, '-', '_'), (24, '=', '+'), (33, '[', '{'), (30, ']', '}'),
        (42, '\\', '|'), (41, ';', ':'), (39, '\'', '"'), (43, ',', '<'), (47, '.', '>'), (44, '/', '?'), (50, '`', '~'),
    ];
    PLAIN.iter().find(|(k, _, _)| *k == code).map(|&(_, p, s)| if shift { s } else { p })
}

#[cfg(test)]
mod key_equivalent_tests {
    use super::*;
    const CMD: Modifiers = Modifiers::COMMAND;
    const CMD_SHIFT: Modifiers = Modifiers(Modifiers::COMMAND.0 | Modifiers::SHIFT.0);

    fn ev(code: u16, chars: &str, modifiers: Modifiers) -> KeyEvent {
        KeyEvent { key_code: code, characters: chars.into(), chars_ignoring_modifiers: chars.into(), modifiers, key: Key::from_key_code(code), is_repeat: false }
    }

    #[test]
    fn latin_and_cyrillic_layouts() {
        let r = KeyEquivalent::Char('r');
        assert!(r.matches(&ev(15, "r", CMD), CMD));
        // Russian layout: the R key types "к".
        assert!(r.matches(&ev(15, "к", CMD), CMD));
        let comma = KeyEquivalent::Char(',');
        assert!(comma.matches(&ev(43, "б", CMD), CMD));
        assert!(!r.matches(&ev(15, "к", Modifiers::NONE), CMD));
    }

    #[test]
    fn shift_is_exact_unless_implied() {
        let r = KeyEquivalent::Char('r');
        assert!(!r.matches(&ev(15, "R", CMD_SHIFT), CMD));
        assert!(r.matches(&ev(15, "R", CMD_SHIFT), CMD_SHIFT));
        assert!(!r.matches(&ev(15, "r", CMD), CMD_SHIFT));
        let q = KeyEquivalent::Char('?');
        assert!(q.matches(&ev(44, "?", CMD_SHIFT), CMD));
        let comma = KeyEquivalent::Char(',');
        assert!(!comma.matches(&ev(43, "<", CMD_SHIFT), CMD));
        let esc = KeyEquivalent::Key(Key::Escape);
        assert!(esc.matches(&ev(53, "\u{1b}", Modifiers::NONE), Modifiers::NONE));
        assert!(!esc.matches(&ev(53, "\u{1b}", Modifiers::SHIFT), Modifiers::NONE));
    }
}

/// SwiftUI `KeyPress.Result`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyPressResult {
    Handled,
    Ignored,
}

/// A keyDown event in Rust form.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyEvent {
    pub key_code: u16,
    pub characters: String,
    pub chars_ignoring_modifiers: String,
    pub modifiers: Modifiers,
    pub key: Option<Key>,
    pub is_repeat: bool,
}

impl KeyEvent {
    pub(crate) fn from_ns(ev: &NSEvent) -> KeyEvent {
        let code = ev.keyCode();
        KeyEvent {
            key_code: code,
            characters: ev.characters().map(|s| s.to_string()).unwrap_or_default(),
            chars_ignoring_modifiers: ev.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default(),
            modifiers: Modifiers::from_ns(ev.modifierFlags()),
            key: Key::from_key_code(code),
            is_repeat: ev.isARepeat(),
        }
    }
}

/// `NSEvent.addLocalMonitorForEvents(matching: .keyDown)`; removed when dropped.
pub struct KeyMonitor {
    token: Option<Retained<AnyObject>>,
}

impl KeyMonitor {
    /// `f` returns `true` to swallow the event (the Swift handler returns `nil`).
    pub fn local_key_down(f: impl Fn(&KeyEvent) -> bool + 'static) -> KeyMonitor {
        let block = RcBlock::new(move |ev: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit passes a valid event.
            let e = unsafe { ev.as_ref() };
            // A panicking handler passes the event through.
            let swallow = crate::guard::contain("KeyMonitor.keyDown", || f(&KeyEvent::from_ns(e))).unwrap_or(false);
            if swallow { std::ptr::null_mut() } else { ev.as_ptr() }
        });
        // SAFETY: block signature matches the handler type.
        let token = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) };
        KeyMonitor { token }
    }
    pub fn remove(&mut self) {
        if let Some(t) = self.token.take() {
            // SAFETY: token came from addLocalMonitor.
            unsafe { NSEvent::removeMonitor(&t) };
        }
    }
}

impl Drop for KeyMonitor {
    fn drop(&mut self) {
        self.remove();
    }
}

/// `NSApp.keyWindow?.firstResponder is NSText` (AppShell.swift:97-115 guard).
pub fn first_responder_is_text() -> bool {
    use objc2::runtime::NSObjectProtocol;
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let app = NSApplication::sharedApplication(mtm);
    let Some(w) = app.keyWindow() else { return false };
    let Some(r) = w.firstResponder() else { return false };
    r.isKindOfClass(<NSText as objc2::ClassType>::class())
}

impl Cursor {
    pub(crate) fn ns(self) -> Retained<NSCursor> {
        match self {
            Cursor::Arrow => NSCursor::arrowCursor(),
            Cursor::PointingHand => NSCursor::pointingHandCursor(),
            Cursor::IBeam => NSCursor::IBeamCursor(),
            // Deprecated in macOS 15; the replacements need 15+ and Ember supports 14.4 (Ember 1.7.1
            // pushes these same cursors).
            #[allow(deprecated)]
            Cursor::ResizeLeftRight => NSCursor::resizeLeftRightCursor(),
            #[allow(deprecated)]
            Cursor::ResizeUpDown => NSCursor::resizeUpDownCursor(),
            Cursor::OpenHand => NSCursor::openHandCursor(),
            Cursor::ClosedHand => NSCursor::closedHandCursor(),
        }
    }
    /// `NSCursor.push()`.
    pub fn push(self) {
        CURSOR_DEPTH.with(|d| *d.borrow_mut() += 1);
        self.ns().push();
    }
    /// `NSCursor.pop()` (class method, like Swift's `NSCursor.pop()`).
    pub fn pop() {
        CURSOR_DEPTH.with(|d| {
            let mut d = d.borrow_mut();
            *d = d.saturating_sub(1);
        });
        NSCursor::pop_class();
    }
    /// `NSCursor.set()`.
    pub fn set(self) {
        self.ns().set();
    }
}

thread_local! {
    static CURSOR_DEPTH: RefCell<usize> = const { RefCell::new(0) };
}

/// Shared handler type for simple callbacks.
pub type Callback = Rc<dyn Fn()>;

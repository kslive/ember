//! QA-only parking of the main window (`offscreen:on|off` in the binary's `src/qa.rs`, dev QA
//! runs only). NSPopover only presents from a visible window, so QA orders the main window in,
//! and the user must never see or click it. Seen live (snap2 S4): ordering a titled window in at
//! (-30000, -30000) let AppKit constrain it back onto a display at full alpha; one real click
//! there activated the hidden app.
//!
//! While a window is parked, [`install`]'s `NSWindow` overrides (a pointer compare for every other
//! window) keep it unseen: the frame is parked BEFORE every ordering, `constrainFrameRect:toScreen:`
//! and `setFrame:display:` (which `setFrameOrigin:` and resizes go through) keep it off every
//! display, the window-server alpha stays 0 whatever alpha the app sets, mouse events pass through,
//! and it never becomes key or main.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{ClassType, sel};
use objc2_app_kit::NSWindow;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSPoint, NSRect, NSString};

/// Where a parked window sits: off every display.
pub const PARK_ORIGIN: NSPoint = NSPoint::new(-30000.0, -30000.0);

type OrderImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, isize, isize);
type VoidImp = unsafe extern "C-unwind" fn(&AnyObject, Sel);
type SetAlphaImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, f64);
type SetBoolImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, Bool);
type BoolImp = unsafe extern "C-unwind" fn(&AnyObject, Sel) -> Bool;
type ConstrainImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, NSRect, *mut AnyObject) -> NSRect;
type SetFrameImp = unsafe extern "C-unwind" fn(&AnyObject, Sel, NSRect, Bool);

/// The inherited `NSWindow` implementations the overrides forward to.
#[derive(Clone, Copy)]
struct Imps {
    order: OrderImp,
    order_regardless: VoidImp,
    set_alpha: SetAlphaImp,
    set_ignores: SetBoolImp,
    can_become_key: BoolImp,
    can_become_main: BoolImp,
    make_key: VoidImp,
    constrain: ConstrainImp,
    set_frame: SetFrameImp,
}

/// The parked window and what [`unpark`] restores.
#[derive(Clone, Copy)]
struct Parked {
    window: usize,
    frame: NSRect,
    alpha: f64,
    ignores: bool,
}

thread_local! {
    static IMPS: Cell<Option<Imps>> = const { Cell::new(None) };
    static PARKED: Cell<Option<Parked>> = const { Cell::new(None) };
}

fn imps() -> Imps {
    IMPS.get().expect("qa_park::install before use")
}

fn parked(this: &AnyObject) -> Option<Parked> {
    PARKED.get().filter(|p| p.window == this as *const AnyObject as usize)
}

/// Click-through, window-server alpha 0 and the parked origin, through the inherited setters.
fn prep(this: &AnyObject) {
    let i = imps();
    // SAFETY: inherited NSWindow implementations on a live window; main thread.
    unsafe {
        (i.set_ignores)(this, sel!(setIgnoresMouseEvents:), Bool::YES);
        (i.set_alpha)(this, sel!(setAlphaValue:), 0.0);
        let w = &*(this as *const AnyObject as *const NSWindow);
        (i.set_frame)(this, sel!(setFrame:display:), NSRect::new(PARK_ORIGIN, w.frame().size), Bool::NO);
    }
}

unsafe extern "C-unwind" fn order(this: &AnyObject, cmd: Sel, place: isize, other: isize) {
    if place != 0 && parked(this).is_some() {
        prep(this);
    }
    // SAFETY: the inherited implementation with its own arguments.
    unsafe { (imps().order)(this, cmd, place, other) }
}

unsafe extern "C-unwind" fn order_regardless(this: &AnyObject, cmd: Sel) {
    if parked(this).is_some() {
        prep(this);
    }
    // SAFETY: as above.
    unsafe { (imps().order_regardless)(this, cmd) }
}

unsafe extern "C-unwind" fn set_alpha(this: &AnyObject, cmd: Sel, alpha: f64) {
    let alpha = match parked(this) {
        Some(p) => {
            PARKED.set(Some(Parked { alpha, ..p }));
            0.0
        }
        None => alpha,
    };
    // SAFETY: as above.
    unsafe { (imps().set_alpha)(this, cmd, alpha) }
}

unsafe extern "C-unwind" fn set_ignores(this: &AnyObject, cmd: Sel, on: Bool) {
    let on = match parked(this) {
        Some(p) => {
            PARKED.set(Some(Parked { ignores: on.as_bool(), ..p }));
            Bool::YES
        }
        None => on,
    };
    // SAFETY: as above.
    unsafe { (imps().set_ignores)(this, cmd, on) }
}

unsafe extern "C-unwind" fn can_become_key(this: &AnyObject, cmd: Sel) -> Bool {
    if parked(this).is_some() {
        return Bool::NO;
    }
    // SAFETY: as above.
    unsafe { (imps().can_become_key)(this, cmd) }
}

unsafe extern "C-unwind" fn can_become_main(this: &AnyObject, cmd: Sel) -> Bool {
    if parked(this).is_some() {
        return Bool::NO;
    }
    // SAFETY: as above.
    unsafe { (imps().can_become_main)(this, cmd) }
}

unsafe extern "C-unwind" fn make_key(this: &AnyObject, cmd: Sel) {
    if parked(this).is_some() {
        return;
    }
    // SAFETY: as above.
    unsafe { (imps().make_key)(this, cmd) }
}

/// A parked window is never constrained back onto a screen (AppKit does that for titled windows
/// as they order in).
unsafe extern "C-unwind" fn constrain(this: &AnyObject, cmd: Sel, rect: NSRect, screen: *mut AnyObject) -> NSRect {
    if parked(this).is_some() {
        return NSRect::new(PARK_ORIGIN, rect.size);
    }
    // SAFETY: as above.
    unsafe { (imps().constrain)(this, cmd, rect, screen) }
}

/// A parked window keeps the requested size but stays at [`PARK_ORIGIN`].
unsafe extern "C-unwind" fn set_frame(this: &AnyObject, cmd: Sel, rect: NSRect, display: Bool) {
    let rect = if parked(this).is_some() { NSRect::new(PARK_ORIGIN, rect.size) } else { rect };
    // SAFETY: as above.
    unsafe { (imps().set_frame)(this, cmd, rect, display) }
}

/// Installs the `NSWindow` overrides once (idempotent). They only act on the parked window.
pub fn install() {
    if IMPS.get().is_some() {
        return;
    }
    let cls: &AnyClass = NSWindow::class();
    let get = |s: Sel| cls.instance_method(s).expect("NSWindow method").implementation();
    // SAFETY: the IMPs have exactly these signatures (`orderWindow:relativeTo:`,
    // `orderFrontRegardless`, `setAlphaValue:`, `setIgnoresMouseEvents:`, `canBecomeKeyWindow`,
    // `canBecomeMainWindow`, `makeKeyWindow`, `constrainFrameRect:toScreen:`, `setFrame:display:`).
    let i = unsafe {
        Imps {
            order: std::mem::transmute::<Imp, OrderImp>(get(sel!(orderWindow:relativeTo:))),
            order_regardless: std::mem::transmute::<Imp, VoidImp>(get(sel!(orderFrontRegardless))),
            set_alpha: std::mem::transmute::<Imp, SetAlphaImp>(get(sel!(setAlphaValue:))),
            set_ignores: std::mem::transmute::<Imp, SetBoolImp>(get(sel!(setIgnoresMouseEvents:))),
            can_become_key: std::mem::transmute::<Imp, BoolImp>(get(sel!(canBecomeKeyWindow))),
            can_become_main: std::mem::transmute::<Imp, BoolImp>(get(sel!(canBecomeMainWindow))),
            make_key: std::mem::transmute::<Imp, VoidImp>(get(sel!(makeKeyWindow))),
            constrain: std::mem::transmute::<Imp, ConstrainImp>(get(sel!(constrainFrameRect:toScreen:))),
            set_frame: std::mem::transmute::<Imp, SetFrameImp>(get(sel!(setFrame:display:))),
        }
    };
    IMPS.set(Some(i));
    let c = cls as *const AnyClass as *mut AnyClass;
    const RECT: &str = "{CGRect={CGPoint=dd}{CGSize=dd}}";
    let constrain_types = std::ffi::CString::new(format!("{RECT}@:{RECT}@")).expect("no NUL");
    let set_frame_types = std::ffi::CString::new(format!("v@:{RECT}B")).expect("no NUL");
    // SAFETY: same-signature replacements of existing NSWindow methods (the type strings are only
    // used for methods the class lacks) that forward to the saved implementations.
    unsafe {
        use objc2::ffi::class_replaceMethod as replace;
        replace(c, sel!(orderWindow:relativeTo:), std::mem::transmute::<OrderImp, Imp>(order), c"v@:qq".as_ptr());
        replace(c, sel!(orderFrontRegardless), std::mem::transmute::<VoidImp, Imp>(order_regardless), c"v@:".as_ptr());
        replace(c, sel!(setAlphaValue:), std::mem::transmute::<SetAlphaImp, Imp>(set_alpha), c"v@:d".as_ptr());
        replace(c, sel!(setIgnoresMouseEvents:), std::mem::transmute::<SetBoolImp, Imp>(set_ignores), c"v@:B".as_ptr());
        replace(c, sel!(canBecomeKeyWindow), std::mem::transmute::<BoolImp, Imp>(can_become_key), c"B@:".as_ptr());
        replace(c, sel!(canBecomeMainWindow), std::mem::transmute::<BoolImp, Imp>(can_become_main), c"B@:".as_ptr());
        replace(c, sel!(makeKeyWindow), std::mem::transmute::<VoidImp, Imp>(make_key), c"v@:".as_ptr());
        replace(c, sel!(constrainFrameRect:toScreen:), std::mem::transmute::<ConstrainImp, Imp>(constrain), constrain_types.as_ptr());
        replace(c, sel!(setFrame:display:), std::mem::transmute::<SetFrameImp, Imp>(set_frame), set_frame_types.as_ptr());
    }
}

/// Parks `w` (not ordered here): click-through, alpha 0 and off every display before anything
/// can order it in. One window at a time.
pub fn park(w: &NSWindow) -> Result<(), String> {
    install();
    if PARKED.get().is_some() {
        return Err("a window is already parked".into());
    }
    let this: &AnyObject = w.as_ref();
    PARKED.set(Some(Parked {
        window: this as *const AnyObject as usize,
        frame: w.frame(),
        alpha: w.alphaValue(),
        ignores: w.ignoresMouseEvents(),
    }));
    prep(this);
    Ok(())
}

/// Orders the parked window out, then restores its frame, alpha and mouse handling (the last
/// values the app asked for while it was parked).
pub fn unpark(w: &NSWindow) -> Result<(), String> {
    let this: &AnyObject = w.as_ref();
    let p = parked(this).ok_or("the window is not parked")?;
    w.orderOut(None);
    PARKED.set(None);
    w.setFrame_display(p.frame, false);
    w.setIgnoresMouseEvents(p.ignores);
    w.setAlphaValue(p.alpha);
    Ok(())
}

/// One window as the window server shows it.
#[derive(Clone, Copy, Debug)]
pub struct WsWindow {
    pub onscreen: bool,
    pub alpha: f64,
    /// Global display coordinates (top-left origin), as `CGDisplayBounds`.
    pub bounds: NSRect,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *mut NSArray<NSDictionary<NSString, AnyObject>>;
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> NSRect;
    fn CGRectMakeWithDictionaryRepresentation(dict: *const AnyObject, rect: *mut NSRect) -> bool;
}

/// Bounds of every online display (an asleep display shows the window once it wakes).
pub fn displays() -> Vec<NSRect> {
    let mut ids = [0u32; 32];
    let mut n = 0u32;
    // SAFETY: the buffer holds `ids.len()` display ids; `n` receives the count written.
    unsafe { CGGetOnlineDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) };
    // SAFETY: valid display ids from the list above.
    ids[..n as usize].iter().map(|&d| unsafe { CGDisplayBounds(d) }).collect()
}

fn intersects(a: NSRect, b: NSRect) -> bool {
    a.origin.x < b.origin.x + b.size.width
        && b.origin.x < a.origin.x + a.size.width
        && a.origin.y < b.origin.y + b.size.height
        && b.origin.y < a.origin.y + a.size.height
}

impl WsWindow {
    /// On screen with its frame on some display, whatever its alpha.
    pub fn on_a_display(&self) -> bool {
        self.onscreen && displays().into_iter().any(|d| intersects(d, self.bounds))
    }
}

/// The window server's view of window `num` (`None`: unknown to it).
pub fn ws_window(num: isize) -> Option<WsWindow> {
    const INCLUDING_WINDOW: u32 = 1 << 3;
    // SAFETY: Create-rule CFArray of CFDictionary, toll-free bridged; ownership taken once.
    let list = unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(INCLUDING_WINDOW, num as u32)) }?;
    let d = list.firstObject()?;
    let get = |k: &str| d.objectForKey(&NSString::from_str(k));
    let num_of = |k: &str| get(k).and_then(|v| v.downcast::<NSNumber>().ok());
    let mut bounds = NSRect::ZERO;
    let b = get("kCGWindowBounds")?;
    // SAFETY: `kCGWindowBounds` is a CGRect dictionary representation.
    if !unsafe { CGRectMakeWithDictionaryRepresentation(&*b, &mut bounds) } {
        return None;
    }
    Some(WsWindow {
        onscreen: num_of("kCGWindowIsOnscreen").is_some_and(|n| n.boolValue()),
        alpha: num_of("kCGWindowAlpha").map_or(1.0, |n| n.doubleValue()),
        bounds,
    })
}

#[cfg(test)]
mod tests {
    use objc2_foundation::NSSize;

    use super::*;

    #[test]
    fn park_origin_is_off_any_plausible_display() {
        let parked = NSRect::new(PARK_ORIGIN, NSSize::new(920.0, 700.0));
        // A grid of 8K displays around the origin in every direction.
        for dx in -3..=3 {
            for dy in -3..=3 {
                let d = NSRect::new(NSPoint::new(dx as f64 * 7680.0, dy as f64 * 4320.0), NSSize::new(7680.0, 4320.0));
                assert!(!intersects(parked, d), "parked frame meets display at {dx},{dy}");
            }
        }
        let seen_live = NSRect::new(NSPoint::new(1274.0, 366.0), NSSize::new(904.0, 652.0));
        assert!(intersects(seen_live, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1728.0, 1117.0))));
    }
}

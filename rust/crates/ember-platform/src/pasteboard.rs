//! General pasteboard (`NSPasteboard.general`), plain strings only (MeetingDetailsView copy).

use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

/// `clearContents()` + `setString(s, forType: .string)`.
pub fn set_string(s: &str) -> bool {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: NSPasteboardTypeString is a valid extern static.
    pb.setString_forType(&NSString::from_str(s), unsafe { NSPasteboardTypeString })
}

/// `string(forType: .string)`.
pub fn string() -> Option<String> {
    let pb = NSPasteboard::generalPasteboard();
    // SAFETY: NSPasteboardTypeString is a valid extern static.
    pb.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string())
}

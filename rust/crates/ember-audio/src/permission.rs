//! Mic TCC authorization (RecordingEngine.swift:58-71) via `AVCaptureDevice`.

use std::sync::mpsc;

use block2::RcBlock;
use objc2::runtime::{AnyClass, Bool};
use objc2::msg_send;
use objc2_foundation::NSString;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: &'static NSString;
}

/// `AVAuthorizationStatus` raw values.
const NOT_DETERMINED: isize = 0;
const AUTHORIZED: isize = 3;

fn status() -> isize {
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return NOT_DETERMINED };
    unsafe { msg_send![cls, authorizationStatusForMediaType: AVMediaTypeAudio] }
}

/// `AVCaptureDevice.authorizationStatus(for: .audio) == .authorized` (no prompt).
pub fn mic_authorized() -> bool {
    status() == AUTHORIZED
}

/// authorized → true; notDetermined → system prompt result; denied/restricted → false.
/// Blocks until the user answers — never call on the main thread.
pub fn request_mic_permission() -> bool {
    match status() {
        AUTHORIZED => true,
        NOT_DETERMINED => {
            let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return false };
            let (tx, rx) = mpsc::channel::<bool>();
            let block = RcBlock::new(move |granted: Bool| {
                let _ = tx.send(granted.as_bool());
            });
            unsafe {
                let _: () = msg_send![cls, requestAccessForMediaType: AVMediaTypeAudio, completionHandler: &*block];
            }
            rx.recv().unwrap_or(false)
        }
        _ => false,
    }
}

//! Diagnostics (os_log, category `transcription`, public metadata only — never transcript text).
//! Not in Swift 1.7.1; added for the Rust bring-up (see PORTING_NOTES).

use ember_platform::log::Logger;

pub(crate) fn log() -> Logger {
    Logger::new("transcription")
}

/// max |x| (same as `AudioLevel.peak`).
pub(crate) fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, &x| m.max(x.abs()))
}

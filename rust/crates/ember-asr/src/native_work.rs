//! In-flight native decode counter (`TranscriptionService.swift:392-416`).
//!
//! Counts jobs currently inside sherpa-onnx / CoreML / the TinyASR helper (decode loops and the
//! ONNX session build). Quit MUST wait for zero: `exit()` runs C++ static destructors (the ONNX
//! OpSchema registry) while a background `Ort::Session::Run` may still execute → SIGABRT.

use std::sync::Mutex;

static IN_FLIGHT_JOBS: Mutex<i64> = Mutex::new(0);

/// True while any native transcription job runs (`hasInFlightWork`).
pub fn has_in_flight_work() -> bool {
    *IN_FLIGHT_JOBS.lock().unwrap_or_else(|e| e.into_inner()) > 0
}

/// `beginNativeWork` / `endNativeWork` as an RAII guard (Swift's `defer { endNativeWork() }`).
pub(crate) struct NativeWork(());

impl NativeWork {
    pub(crate) fn begin() -> Self {
        *IN_FLIGHT_JOBS.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        NativeWork(())
    }
}

impl Drop for NativeWork {
    fn drop(&mut self) {
        *IN_FLIGHT_JOBS.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    }
}

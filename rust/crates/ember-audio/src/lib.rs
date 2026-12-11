//! Audio capture (mic AUHAL, system process tap), CAF files, 16 kHz stream, levels, mixer, call detection.
//! Port of Ember 1.7.1 `Services/Audio`, `Core/Audio`, `Services/CallDetect`. API: `API.md`.

pub mod av;
pub mod devices;
pub mod level;
pub mod mixer;

pub use devices::{AudioDeviceID, AudioDeviceInfo, AudioDeviceMonitor, AudioDevices};
pub use level::{AudioLevel, LEVEL_BARS};
pub use mixer::AudioMixer;
pub mod mic;
pub mod tap;
pub mod engine;
pub mod permission;
pub mod timeline;

pub use engine::{EngineError, EngineEvent, OnEngineEvent, RecordingEngine};
pub use mic::{MicCapture, MicError};
pub use tap::{SystemAudioTap, TapError};
pub mod calldetect;

pub use calldetect::{CallDetectEvent, CallDetectService, CallDetectState, CallEvent};

/// os_log logger (`Logger(subsystem:, category:)`), categories as Swift: audio, mic, calldetect.
pub(crate) fn logger(category: &str) -> ember_platform::log::Logger {
    ember_platform::log::Logger::new(category)
}

/// Diagnostic level logging cadence: the first 3 cycles, then every 1000th (~10 s).
pub(crate) fn should_log_cycle(cycle: u64) -> bool {
    cycle < 3 || cycle.is_multiple_of(1000)
}

/// `n=… rms=… peak=…` of a sample block (levels only — never sample content).
pub(crate) fn level_summary(samples: &[f32]) -> String {
    format!("n={} rms={:.4} peak={:.3}", samples.len(), AudioLevel::rms(samples), AudioLevel::peak(samples))
}

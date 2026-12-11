//! Speech recognition: TinyASR subprocess and GigaAM (sherpa-onnx), model downloads, live and final passes.
//! Ember 2.0 dropped Whisper (PLAN.md §10); [`migration`] cleans up after it once.
//!
//! Ports `native/Modules/Services/Transcription/*` plus the transcription parts of
//! `App/Sources/AppModel.swift` (live loops, final pass). Public API: `API.md`.

mod audio_file;
mod cancel;
mod diag;
mod filters;
mod giga;
mod native_work;
mod segment;
mod service;

pub mod final_pass;
pub mod live;
pub mod migration;
pub mod tinyasr;
pub mod tinyasr_live;

pub use audio_file::load_samples_16k;
pub use cancel::{Cancel, CancelHandler};
pub use giga::{GigaChunk, GigaUtterance};
pub use native_work::has_in_flight_work;
pub use service::{ModelLocations, TranscriptionEvent, TranscriptionService, TranscriptionStatus};
pub use tinyasr::TinyASRError;
pub use tinyasr_live::{TinyASRLiveStream, TinyASRLiveUpdate};

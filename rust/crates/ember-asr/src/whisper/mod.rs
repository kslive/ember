//! Whisper over CoreML: a port of the WhisperKit 0.14.1 parts Ember 1.7.1 uses (model download through the
//! swift-transformers Hub client, lazy CoreML load, mel → encoder → KV-cached decoder, timestamp rules,
//! temperature fallback, segment seeking, VAD chunking). Same `.mlmodelc` files, same directories, same
//! tokens on the deterministic (T=0) path. API mirrors `WhisperKit` as `TranscriptionService.swift`
//! drives it; see `src/whisper/API.md` (linked from `crates/ember-asr/API.md`) and `src/whisper/PORTING_NOTES.md`.

mod accel;
mod audio;
mod coreml;
mod download;
mod error;
mod hub;
mod netmon;
mod options;
mod pipeline;
mod tokenizer;
mod vad;

#[cfg(test)]
mod parity_tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ember_platform::http::CancelToken;

pub use download::{
    DEFAULT_MODEL_REPO, DEFAULT_REMOTE_ENDPOINT, HubOrWhisper, PROGRESS_POLL_INTERVAL, download,
    download_progress,
};
pub use error::{HubError, WhisperError};
pub use options::{ChunkingStrategy, DecodingOptions};
pub use pipeline::{ModelComputeOptions, TranscriptionCallback};
pub use tokenizer::ModelVariant;

use pipeline::{LoadedModels, TranscribeTask};

/// `WhisperKit.sampleRate`.
pub const SAMPLE_RATE: usize = 16_000;
/// `Constants.defaultWindowSamples` (Models.swift:1561): 30 s.
pub const WINDOW_SAMPLES: usize = 480_000;
/// `Constants.maxTokenContext` = 448 / 2 (Models.swift:1438).
pub const MAX_TOKEN_CONTEXT: usize = 224;
/// `WhisperKit.secondsPerTimeToken`.
pub const SECONDS_PER_TIME_TOKEN: f32 = 0.02;

/// `TranscriptionSegment` (Core/Models.swift). `words` (word timestamps) is never produced for Ember.
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptionSegment {
    pub id: usize,
    pub seek: usize,
    pub start: f32,
    pub end: f32,
    pub text: String,
    pub tokens: Vec<u32>,
    /// Logprob of each token (Swift keeps `[[token: logprob]]`; same values, flattened).
    pub token_log_probs: Vec<f32>,
    pub temperature: f32,
    pub avg_logprob: f32,
    pub compression_ratio: f32,
    pub no_speech_prob: f32,
}

/// `TranscriptionResult`.
#[derive(Clone, Debug)]
pub struct TranscriptionResult {
    pub text: String,
    pub segments: Vec<TranscriptionSegment>,
    pub language: String,
    pub timings: TranscriptionTimings,
    /// Set for VAD chunks: chunk start in seconds.
    pub seek_time: Option<f32>,
}

/// `TranscriptionProgress` passed to the per-token callback.
#[derive(Clone, Debug)]
pub struct TranscriptionProgress {
    pub text: String,
    pub tokens: Vec<u32>,
    pub temperature: Option<f32>,
    pub avg_logprob: Option<f32>,
    pub compression_ratio: Option<f32>,
    /// Swift `windowId` (`Int`, may be negative after fallbacks).
    pub window_id: i64,
}

/// Subset of `TranscriptionTimings` (seconds), used for RTF measurements.
#[derive(Clone, Debug, Default)]
pub struct TranscriptionTimings {
    pub model_loading: f64,
    pub prefill: f64,
    pub log_mels: f64,
    pub encoding: f64,
    pub decoding_predictions: f64,
    pub decoding_non_prediction: f64,
    /// Duration of the first decoder prediction.
    pub first_token_time: f64,
    pub full_pipeline: f64,
    pub input_audio_seconds: f64,
    pub total_log_mel_runs: usize,
    pub total_encoding_runs: usize,
    pub total_decoding_loops: usize,
    pub total_decoding_windows: usize,
    pub total_decoding_fallbacks: usize,
}

impl TranscriptionTimings {
    /// Real-time factor = pipeline time / audio duration.
    pub fn real_time_factor(&self) -> f64 {
        if self.input_audio_seconds > 0.0 {
            self.full_pipeline / self.input_audio_seconds
        } else {
            0.0
        }
    }
}

/// `WhisperKit` as Ember creates it: `WhisperKit(WhisperKitConfig(model: id, downloadBase: appSupport))`.
///
/// `Send + Sync`; concurrent `transcribe_*` calls share the CoreML models (as WhisperKit does) and each
/// gets its own decoder state. CoreML models load lazily on the first transcription (`load = nil` →
/// false, WhisperKit.swift:89, 991-993). Dropping the handle unloads everything.
pub struct WhisperKit {
    model_folder: PathBuf,
    tokenizer_folder: PathBuf,
    compute_options: ModelComputeOptions,
    models: Mutex<Option<Arc<LoadedModels>>>,
}

impl WhisperKit {
    /// `WhisperKit.init(WhisperKitConfig(model:downloadBase:))` → `setupModels(download: true)`: always runs
    /// [`download`] (HF file listing + snapshot verification/download = network on every init); any failure
    /// becomes `modelsUnavailable("Model not found. …")`. Blocking; never call on the main thread.
    pub fn new(model: &str, download_base: &Path) -> Result<WhisperKit, WhisperError> {
        Self::new_cancellable(model, download_base, &CancelToken::new())
    }

    /// [`WhisperKit::new`] with Swift task cancellation: when `cancel` fires, the HF listing, HEAD requests
    /// and the running transfer abort (`URLSession` cancellation in Swift) and this returns
    /// `Err(WhisperError::Cancelled)`.
    pub fn new_cancellable(
        model: &str,
        download_base: &Path,
        cancel: &CancelToken,
    ) -> Result<WhisperKit, WhisperError> {
        let folder = match download(model, download_base, &|_| {}, Some(cancel)) {
            Ok(folder) => folder,
            Err(_) if cancel.is_cancelled() => return Err(WhisperError::Cancelled),
            Err(e) => return Err(e.into_setup_error()),
        };
        if cancel.is_cancelled() {
            return Err(WhisperError::Cancelled);
        }
        Ok(Self::with_model_folder(
            folder,
            download_base.to_path_buf(),
            ModelComputeOptions::default(),
        ))
    }

    /// `WhisperKitConfig(modelFolder:tokenizerFolder:computeOptions:)` without download — for tests and
    /// tools that point at an existing model folder. Ember itself always goes through [`WhisperKit::new`].
    pub fn with_model_folder(
        model_folder: PathBuf,
        tokenizer_folder: PathBuf,
        compute_options: ModelComputeOptions,
    ) -> WhisperKit {
        WhisperKit {
            model_folder,
            tokenizer_folder,
            compute_options,
            models: Mutex::new(None),
        }
    }

    pub fn model_folder(&self) -> &Path {
        &self.model_folder
    }

    /// `modelState == .loaded`.
    pub fn is_loaded(&self) -> bool {
        self.models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }

    /// The detected `ModelVariant`, once loaded.
    pub fn model_variant(&self) -> Option<ModelVariant> {
        self.models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|m| m.variant)
    }

    /// `loadModels()`; a no-op when already loaded. Concurrent callers wait for one load.
    pub fn load_models(&self) -> Result<(), WhisperError> {
        self.loaded().map(|_| ())
    }

    /// `unloadModels()`: drops the CoreML models and tokenizer (in-flight transcriptions keep theirs alive).
    pub fn unload_models(&self) {
        self.models.lock().unwrap_or_else(|p| p.into_inner()).take();
    }

    fn loaded(&self) -> Result<Arc<LoadedModels>, WhisperError> {
        let mut guard = self.models.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = guard.as_ref() {
            return Ok(m.clone());
        }
        let m = Arc::new(LoadedModels::load(
            &self.model_folder,
            &self.tokenizer_folder,
            &self.compute_options,
        )?);
        *guard = Some(m.clone());
        Ok(m)
    }

    /// `transcribe(audioArray:decodeOptions:callback:)` (WhisperKit.swift:893-957): 16 kHz mono samples.
    /// With `chunking_strategy = Vad` and more than one window of audio, VAD chunks are transcribed
    /// concurrently (batches of `concurrent_worker_count`) and returned in order, one result per chunk;
    /// failed chunks are dropped. Otherwise one result.
    pub fn transcribe_audio_array(
        &self,
        audio: &[f32],
        options: &DecodingOptions,
        callback: TranscriptionCallback<'_>,
    ) -> Result<Vec<TranscriptionResult>, WhisperError> {
        let window_samples = self.models_window_samples();
        if audio.len() > window_samples && options.chunking_strategy == Some(ChunkingStrategy::Vad)
        {
            let chunks = vad::chunk_all(audio, window_samples);
            let batch = if options.concurrent_worker_count == 0 {
                chunks.len().max(1)
            } else {
                options.concurrent_worker_count
            };
            let mut results: Vec<Result<Vec<TranscriptionResult>, WhisperError>> =
                Vec::with_capacity(chunks.len());
            for (batch_index, group) in chunks.chunks(batch).enumerate() {
                let group_len = group.len();
                let group_results: Vec<_> = std::thread::scope(|s| {
                    let handles: Vec<_> = group
                        .iter()
                        .enumerate()
                        .map(|(audio_index, (_, range))| {
                            let samples = &audio[range.clone()];
                            s.spawn(move || {
                                // `batchedProgress.windowId = audioIndex + batchIndex * audioArrayBatch.count`
                                // (WhisperKit.swift:752-756).
                                let window_id = (audio_index + batch_index * group_len) as i64;
                                let batched = |p: &TranscriptionProgress| {
                                    let mut p = p.clone();
                                    p.window_id = window_id;
                                    callback.and_then(|cb| cb(&p))
                                };
                                let batched_ref: &(
                                     dyn Fn(&TranscriptionProgress) -> Option<bool> + Sync
                                 ) = &batched;
                                self.run_transcribe_task(
                                    samples,
                                    options,
                                    callback.map(|_| batched_ref),
                                )
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| {
                            h.join().unwrap_or_else(|_| {
                                Err(WhisperError::TranscriptionFailed(
                                    "Transcription failed".into(),
                                ))
                            })
                        })
                        .collect()
                });
                results.extend(group_results);
            }
            // `updateSeekOffsetsForResults` (AudioChunker.swift:14-38).
            let mut out = Vec::new();
            for ((seek_offset, _), r) in chunks.iter().zip(results) {
                let Ok(rs) = r else { continue };
                let seek_time = *seek_offset as f32 / SAMPLE_RATE as f32;
                for mut result in rs {
                    for s in &mut result.segments {
                        // TranscriptionUtilities.updateSegmentTimings (TranscriptionUtilities.swift:55-69)
                        s.seek += (seek_time * SAMPLE_RATE as f32) as usize;
                        s.start += seek_time;
                        s.end += seek_time;
                    }
                    result.seek_time = Some(seek_time);
                    out.push(result);
                }
            }
            Ok(out)
        } else {
            self.run_transcribe_task(audio, options, callback)
        }
    }

    /// `transcribe(audioPath:decodeOptions:callback:)`: loads the file with WhisperKit's AVFAudio loader
    /// (sum channels, resample to 16 kHz), then [`Self::transcribe_audio_array`].
    pub fn transcribe_audio_path(
        &self,
        path: &Path,
        options: &DecodingOptions,
        callback: TranscriptionCallback<'_>,
    ) -> Result<Vec<TranscriptionResult>, WhisperError> {
        let audio = audio::load_audio_as_float_array(path)?;
        self.transcribe_audio_array(&audio, options, callback)
    }

    /// `featureExtractor.windowSamples ?? Constants.defaultWindowSamples` (nil before load).
    fn models_window_samples(&self) -> usize {
        self.models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|m| m.window_samples)
            .unwrap_or(WINDOW_SAMPLES)
    }

    /// `runTranscribeTask` (WhisperKit.swift:985-1050): lazy load, then one `TranscribeTask`.
    fn run_transcribe_task(
        &self,
        audio: &[f32],
        options: &DecodingOptions,
        callback: TranscriptionCallback<'_>,
    ) -> Result<Vec<TranscriptionResult>, WhisperError> {
        let models = self.loaded()?;
        let mut result = TranscribeTask::new(&models).run(audio, options, callback)?;
        result.timings.model_loading = models.load_seconds;
        Ok(vec![result])
    }
}

/// Resolve the paths Ember uses: `<appSupport>` download base for the current flavor.
pub fn ember_download_base() -> PathBuf {
    ember_platform::paths::whisper_download_base()
}

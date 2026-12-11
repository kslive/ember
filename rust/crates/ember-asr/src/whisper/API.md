## whisper (`ember_asr::whisper`, owner: Whisper / T13)

Port of the WhisperKit 0.14.1 surface `TranscriptionService.swift` uses. Blocking APIs: call from worker
threads, never the main thread. Notes/quirks: `src/whisper/PORTING_NOTES.md`.

```rust
pub const SAMPLE_RATE: usize = 16_000;
pub const WINDOW_SAMPLES: usize = 480_000;      // 30 s
pub const MAX_TOKEN_CONTEXT: usize = 224;
pub const SECONDS_PER_TIME_TOKEN: f32 = 0.02;

/// == `WhisperKit(WhisperKitConfig(model:, downloadBase:))`. Send + Sync; wrap in Arc.
pub struct WhisperKit;
impl WhisperKit {
    /// Always hits HF (file listing + per-file HEAD/verify, downloads anything missing) like WhisperKit;
    /// errors → `WhisperError::ModelsUnavailable("Model not found. Please check the model or repo name and try again.\nError: …")`.
    /// CoreML models are NOT loaded here (lazy, on first transcribe).
    pub fn new(model: &str, download_base: &Path) -> Result<WhisperKit, WhisperError>;
    /// Same, cancellable (Swift `loading.task.cancel()`): aborts listing/HEAD/transfer → Err(WhisperError::Cancelled).
    pub fn new_cancellable(model: &str, download_base: &Path, cancel: &CancelToken) -> Result<WhisperKit, WhisperError>;
    /// No download/network; tests & tools only.
    pub fn with_model_folder(model_folder: PathBuf, tokenizer_folder: PathBuf, compute: ModelComputeOptions) -> WhisperKit;
    pub fn model_folder(&self) -> &Path;
    pub fn is_loaded(&self) -> bool;
    pub fn model_variant(&self) -> Option<ModelVariant>;
    pub fn load_models(&self) -> Result<(), WhisperError>;   // explicit loadModels(); transcribe does it lazily
    pub fn unload_models(&self);                              // drop == unload too
    /// == transcribe(audioArray:decodeOptions:callback:) — 16 kHz mono f32.
    pub fn transcribe_audio_array(&self, audio: &[f32], options: &DecodingOptions, callback: TranscriptionCallback<'_>)
        -> Result<Vec<TranscriptionResult>, WhisperError>;
    /// == transcribe(audioPath:decodeOptions:callback:) — WhisperKit's AVFAudio loader (sum channels, 16 kHz).
    pub fn transcribe_audio_path(&self, path: &Path, options: &DecodingOptions, callback: TranscriptionCallback<'_>)
        -> Result<Vec<TranscriptionResult>, WhisperError>;
}

/// Per-token callback; return Some(false) to stop the CURRENT window early (next windows still run).
pub type TranscriptionCallback<'a> = Option<&'a (dyn Fn(&TranscriptionProgress) -> Option<bool> + Sync)>;
pub struct TranscriptionProgress { pub text: String, pub tokens: Vec<u32>, pub temperature: Option<f32>,
    pub avg_logprob: Option<f32>, pub compression_ratio: Option<f32>, pub window_id: i64 }

/// Defaults == WhisperKit `DecodingOptions()`; Ember sets skip_special_tokens = true + language
/// (+ strict: chunking_strategy = Some(Vad), temperature_fallback_count = 2, thresholds re-set to defaults).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DecodingOptions {
    pub verbose: bool, pub language: Option<String>, pub temperature: f32, pub temperature_increment_on_fallback: f32,
    pub temperature_fallback_count: usize /*5*/, pub sample_length: usize /*224*/, pub top_k: usize /*5*/,
    pub use_prefill_prompt: bool, pub use_prefill_cache: bool, pub detect_language: bool /*false*/,
    pub skip_special_tokens: bool /*false*/, pub without_timestamps: bool, pub window_clip_time: f32 /*1.0*/,
    pub suppress_blank: bool, pub suppress_tokens: Vec<u32>,
    pub compression_ratio_threshold: Option<f32> /*2.4*/, pub log_prob_threshold: Option<f32> /*-1.0*/,
    pub first_token_log_prob_threshold: Option<f32> /*-1.5*/, pub no_speech_threshold: Option<f32> /*0.6*/,
    pub concurrent_worker_count: usize /*16*/, pub chunking_strategy: Option<ChunkingStrategy> /*None*/,
}
pub enum ChunkingStrategy { Vad }

pub struct TranscriptionResult { pub text: String, pub segments: Vec<TranscriptionSegment>, pub language: String,
    pub timings: TranscriptionTimings, pub seek_time: Option<f32> }
pub struct TranscriptionSegment { pub id: usize, pub seek: usize, pub start: f32, pub end: f32, pub text: String,
    pub tokens: Vec<u32>, pub token_log_probs: Vec<f32>, pub temperature: f32, pub avg_logprob: f32,
    pub compression_ratio: f32, pub no_speech_prob: f32 }
pub struct TranscriptionTimings { model_loading, prefill, log_mels, encoding, decoding_predictions,
    decoding_non_prediction, first_token_time, full_pipeline, input_audio_seconds: f64; total_*: usize }
impl TranscriptionTimings { pub fn real_time_factor(&self) -> f64; }

/// == `WhisperKit.download(variant:downloadBase:)` (repo argmaxinc/whisperkit-coreml, endpoint huggingface.co).
/// Writes `<base>/models/argmaxinc/whisperkit-coreml/<variant>/…` + `.cache/huggingface/download/*.metadata`;
/// partial files stay as `*.incomplete` under `.cache` (resumable). Returns the variant folder.
/// Cancel: in-flight file errors with HubError::Cancelled (→ HubOrWhisper::Hub(Cancelled)).
pub fn download(variant: &str, download_base: &Path, progress: &(dyn Fn(f64) + Sync),
    cancel: Option<&ember_platform::http::CancelToken>) -> Result<PathBuf, HubOrWhisper>;
pub enum HubOrWhisper { Hub(HubError), Whisper(WhisperError) }   // Display == localizedDescription
/// Ember's progress value: min(0.99, dirSize(variant_dir) / (size_mb * 1e6)); poll every PROGRESS_POLL_INTERVAL (500 ms).
pub fn download_progress(variant_dir: &Path, size_mb: i64) -> f64;
pub const PROGRESS_POLL_INTERVAL: Duration;
pub const DEFAULT_MODEL_REPO: &str; pub const DEFAULT_REMOTE_ENDPOINT: &str;
pub fn ember_download_base() -> PathBuf;   // ember_platform::paths::whisper_download_base()

pub enum WhisperError { TokenizerUnavailable(String), ModelsUnavailable(String), PrefillFailed(String),
    AudioProcessingFailed(String), DecodingLogitsFailed(String), SegmentingFailed(String), LoadAudioFailed(String),
    PrepareDecoderInputsFailed(String), TranscriptionFailed(String), DecodingFailed(String),
    InitializationError(String), Hub(HubError), Native(String), Cancelled }   // Display == localizedDescription
pub enum HubError { … }   // swift-transformers HubClientError/EnvironmentError; Display == errorDescription
pub struct ModelComputeOptions { mel: CPUAndGPU, encoder: CPUAndNeuralEngine, decoder: CPUAndNeuralEngine, prefill: CPUOnly } // Default
pub enum ModelVariant { Tiny, TinyEn, Base, BaseEn, Small, SmallEn, Medium, MediumEn, LargeV2, LargeV3 }
```

Usage as in Ember (`TranscriptionService.swift:274-291, 435-473, 723-758`):
```rust
let kit = Arc::new(WhisperKit::new(model_id, &ember_platform::paths::whisper_download_base())?);   // load
let results = kit.transcribe_audio_array(&samples, &opts, callback)?;   // results.iter().flat_map(|r| &r.segments)
drop(kit);                                                              // unload
```
Verified: 15 recorded WhisperKit cases (small + large-v3_turbo, live/strict, VAD, seek windows, ≤1 s clip) are
token-identical (`src/whisper/parity_tests.rs`; fixtures in `ember-rs-lab/Whisper`, tests skip when absent).

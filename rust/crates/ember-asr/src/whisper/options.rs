//! `DecodingOptions` (WhisperKit Core/Configurations.swift:158-221) — the subset Ember can reach.

/// `ChunkingStrategy` (Core/Configurations.swift). Ember only ever uses `.vad` (strict mode) or nil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkingStrategy {
    Vad,
}

/// Mirrors `DecodingOptions()` defaults exactly. Fields Ember never changes and WhisperKit features
/// unreachable from Ember (translate task, prompt/prefix tokens, word timestamps, clip timestamps,
/// maxInitialTimestamp) are not ported; see PORTING_NOTES.md.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodingOptions {
    pub verbose: bool,
    /// `nil` → WhisperKit forces `<|en|>` (no detection unless `detect_language`).
    pub language: Option<String>,
    pub temperature: f32,
    pub temperature_increment_on_fallback: f32,
    pub temperature_fallback_count: usize,
    pub sample_length: usize,
    pub top_k: usize,
    pub use_prefill_prompt: bool,
    pub use_prefill_cache: bool,
    /// Default `!usePrefillPrompt` = false.
    pub detect_language: bool,
    pub skip_special_tokens: bool,
    pub without_timestamps: bool,
    pub window_clip_time: f32,
    pub suppress_blank: bool,
    /// `supressTokens` (sic in WhisperKit); default `[]`.
    pub suppress_tokens: Vec<u32>,
    pub compression_ratio_threshold: Option<f32>,
    pub log_prob_threshold: Option<f32>,
    pub first_token_log_prob_threshold: Option<f32>,
    pub no_speech_threshold: Option<f32>,
    /// 16 on macOS (Configurations.swift:214-220); 0 = all chunks in one batch.
    pub concurrent_worker_count: usize,
    pub chunking_strategy: Option<ChunkingStrategy>,
}

impl Default for DecodingOptions {
    fn default() -> Self {
        DecodingOptions {
            verbose: false,
            language: None,
            temperature: 0.0,
            temperature_increment_on_fallback: 0.2,
            temperature_fallback_count: 5,
            sample_length: super::MAX_TOKEN_CONTEXT,
            top_k: 5,
            use_prefill_prompt: true,
            use_prefill_cache: true,
            detect_language: false,
            skip_special_tokens: false,
            without_timestamps: false,
            window_clip_time: 1.0,
            suppress_blank: false,
            suppress_tokens: Vec::new(),
            compression_ratio_threshold: Some(2.4),
            log_prob_threshold: Some(-1.0),
            first_token_log_prob_threshold: Some(-1.5),
            no_speech_threshold: Some(0.6),
            concurrent_worker_count: 16,
            chunking_strategy: None,
        }
    }
}

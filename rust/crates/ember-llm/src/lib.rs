//! Local LLM on MLX (Qwen3, Qwen3.5, DeepSeek-V3/GigaChat), KV caches, sampling, generation,
//! tokenizer + chat template, HF downloads.
//!
//! Port of the mlx-swift-lm 3.31.4 subset Ember 1.7.1 uses plus `Services/Summary/ModelIO.swift`.
//! See `API.md` (contract for ember-summary) and `PORTING_NOTES.md`.

pub mod config;
mod container;
pub mod deepseek_v3;
pub mod evaluate;
mod gated_delta;
pub mod hub;
pub mod kv_cache;
pub mod memory;
pub mod model;
pub mod qwen35;
pub mod sample;
pub mod script_guard;
pub mod text;
pub mod think_stripper;
pub mod tokenizer;

pub use container::{ModelContainer, ModelContext};
pub use evaluate::{GenerateOutput, StopReason};
pub use kv_cache::{PromptCache, trim_prompt_cache};
pub use text::NaiveStreamingDetokenizer;

/// Extra chat-template variables (Swift `additionalContext`), e.g. `{"enable_thinking": false}`.
pub type AdditionalContext = serde_json::Map<String, serde_json::Value>;

/// `MLXLMCommon.GenerateParameters` (same defaults). Presence/frequency penalties and
/// `kvScheme` are omitted: Ember never sets them.
#[derive(Clone, Debug, PartialEq)]
pub struct GenerateParameters {
    pub max_tokens: Option<usize>,
    /// Rotating cache size. Ember never sets it; must stay `None` (not ported).
    pub max_kv_size: Option<usize>,
    pub kv_bits: Option<i32>,
    pub kv_group_size: i32,
    pub quantized_kv_start: usize,
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    pub min_p: f32,
    pub repetition_penalty: Option<f32>,
    pub repetition_context_size: usize,
    pub prefill_step_size: usize,
    pub seed: Option<u64>,
    /// Rust-port addition: mask every vocabulary entry that would emit CJK text
    /// ([`script_guard`]); ember-summary sets it for every summary call and live pass.
    pub suppress_cjk: bool,
}

impl Default for GenerateParameters {
    fn default() -> Self {
        GenerateParameters {
            max_tokens: None,
            max_kv_size: None,
            kv_bits: None,
            kv_group_size: 64,
            quantized_kv_start: 0,
            temperature: 0.6,
            top_p: 1.0,
            top_k: 0,
            min_p: 0.0,
            repetition_penalty: None,
            repetition_context_size: 20,
            prefill_step_size: 512,
            seed: None,
            suppress_cjk: false,
        }
    }
}

/// One chat message (`["role": ..., "content": ...]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        ChatMessage { role: role.into(), content: content.into() }
    }
    pub fn system(content: impl Into<String>) -> Self {
        Self::new("system", content)
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self::new("user", content)
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::new("assistant", content)
    }
}

/// Errors of loading / generation / download.
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("{0}")]
    Mlx(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Config(String),
    #[error("{0}")]
    Tokenizer(String),
    #[error("{0}")]
    Template(String),
    /// `TokenizerError.missingChatTemplate`.
    #[error("This tokenizer does not have a chat template.")]
    MissingChatTemplate,
    /// `URLError(.badServerResponse)` (`localizedDescription` of a bare URLError).
    #[error("The operation couldn’t be completed. (NSURLErrorDomain error -1011.)")]
    BadServerResponse,
    #[error("{0}")]
    Http(String),
    #[error("cancelled")]
    Cancelled,
    #[error("unsupported: {0}")]
    Unsupported(String),
}

impl From<ember_mlx::Error> for LlmError {
    fn from(e: ember_mlx::Error) -> Self {
        LlmError::Mlx(e.0)
    }
}

# ember-llm — API (T14, owner LLM)

Port of the mlx-swift-lm 3.31.4 subset Ember 1.7.1 uses (Qwen3, KV caches, sampling, generation loop,
streaming detokenizer) + `Services/Summary/ModelIO.swift` (HubFetch, EmberTokenizerLoader) on top of
`ember-mlx` (static MLX 0.31.1 JIT + mlx-c). Build prerequisite: `rust/scripts/build-mlx.sh` once.

```rust
use ember_llm::*;

// ---- generation parameters (== MLXLMCommon.GenerateParameters, same defaults) ----
#[derive(Clone, Debug)]
pub struct GenerateParameters {
    pub max_tokens: Option<usize>,        // None = unlimited
    pub max_kv_size: Option<usize>,       // Ember never sets it (unsupported: rotating cache) -> must be None
    pub kv_bits: Option<i32>,             // Some(8) on the summary path; None on live
    pub kv_group_size: i32,               // 64
    pub quantized_kv_start: usize,        // 0 (Ember summary: 256)
    pub temperature: f32,                 // 0.6
    pub top_p: f32,                       // 1.0
    pub top_k: i32,                       // 0
    pub min_p: f32,                       // 0.0
    pub repetition_penalty: Option<f32>,  // None
    pub repetition_context_size: usize,   // 20
    pub prefill_step_size: usize,         // 512
    pub seed: Option<u64>,                // None = unseeded (MLX global RNG)
    pub suppress_cjk: bool,               // false; Rust-port: -inf logit mask on CJK-emitting ids (script_guard)
}
impl Default for GenerateParameters { /* the mlx-swift-lm defaults above */ }

pub struct ChatMessage { pub role: String, pub content: String }
impl ChatMessage { pub fn system(s) -> Self; pub fn user(s) -> Self; pub fn assistant(s) -> Self; }

/// Extra template variables (Swift `additionalContext`), e.g. `{"enable_thinking": false}` on live.
pub type AdditionalContext = serde_json::Map<String, serde_json::Value>;

// ---- container (== ModelContainer; access is serialized, like `container.perform`) ----
#[derive(Clone)] // Send + Sync; cheap clone (Arc)
pub struct ModelContainer;
impl ModelContainer {
    /// LLMModelFactory.loadContainer(from: dir, using: EmberTokenizerLoader()). Reads config.json,
    /// all *.safetensors, tokenizer.json (+ tokenizer_config.json, chat_template.jinja,
    /// generation_config.json). Blocking; call off the main thread.
    pub fn load(dir: &Path) -> Result<ModelContainer, LlmError>;
    pub fn directory(&self) -> &Path;
    /// Runs `f` with exclusive access (blocks while another perform runs). Call from a worker
    /// thread (Swift: Task.detached(priority: .utility)); never from the main thread.
    pub fn perform<R>(&self, f: impl FnOnce(&mut ModelContext) -> R) -> R;
}

pub struct ModelContext { /* model + tokenizer + stop set */ }
impl ModelContext {
    /// TokenizerBridge.applyChatTemplate(messages, tools: nil, additionalContext) -> token ids.
    /// add_generation_prompt is always true. `None` = Swift `additionalContext: nil`.
    pub fn apply_chat_template(&self, messages: &[ChatMessage], additional_context: Option<&AdditionalContext>)
        -> Result<Vec<u32>, LlmError>;
    pub fn encode(&self, text: &str) -> Result<Vec<u32>, LlmError>;
    pub fn decode(&self, ids: &[u32]) -> String;
    /// [vocab] f32 additive mask (-inf at `tokenizer.cjk_token_ids()`), built once per loaded model;
    /// `generate` applies it after the repetition processor when `params.suppress_cjk`.
    pub fn cjk_mask(&mut self) -> Result<&ember_mlx::Array, LlmError>;
    /// model.newCache(parameters:) -> one KVCacheSimple per layer.
    pub fn new_cache(&self, params: &GenerateParameters) -> PromptCache;
    /// MLXLMCommon.generate(input:cache:parameters:context:) + Ember's chunk loop.
    /// `cache: None` = fresh cache. Calls `on_chunk(text_delta)` for every detokenized chunk
    /// (= Swift `.chunk`); returns the concatenated text. Stops on EOS set / unknown token /
    /// max_tokens, or when `abort` is set (checked between tokens, like `abortRequested`).
    pub fn generate(&mut self, input_tokens: &[u32], cache: Option<&mut PromptCache>,
        params: &GenerateParameters, abort: &AtomicBool, on_chunk: &mut dyn FnMut(&str))
        -> Result<GenerateOutput, LlmError>;
    /// Convenience: apply_chat_template + generate with a fresh cache.
    pub fn generate_chat(&mut self, messages: &[ChatMessage], additional_context: Option<&AdditionalContext>,
        params: &GenerateParameters, abort: &AtomicBool, on_chunk: &mut dyn FnMut(&str))
        -> Result<GenerateOutput, LlmError>;
}
pub struct GenerateOutput { pub text: String, pub tokens: Vec<u32>, pub prompt_tokens: usize,
    pub prompt_time: Duration, pub generate_time: Duration, pub stop_reason: StopReason }
pub enum StopReason { Stop, Length, Cancelled }

/// Per-layer KV caches retained across calls (LiveLLM prefix cache). Send.
pub struct PromptCache;
impl PromptCache {
    pub fn offset(&self) -> usize;            // cache[0].offset
    pub fn is_trimmable(&self) -> bool;
}
/// MLXLMCommon.trimPromptCache(cache, numTokens:) -> number actually trimmed.
pub fn trim_prompt_cache(cache: &mut PromptCache, num_tokens: usize) -> usize;

// ---- text helpers ----
pub mod think_stripper { pub fn strip(text: &str) -> String; }   // SummaryService.swift:358-367
pub struct NaiveStreamingDetokenizer; // internal to generate, exported for tests

// ---- memory policy (MLX.Memory) ----
pub mod memory {
    pub const EMBER_CACHE_LIMIT: usize = 128 * 1024 * 1024;
    pub fn set_cache_limit(bytes: usize) -> usize;   // returns previous
    pub fn clear_cache();
    pub fn active_memory() -> usize; pub fn peak_memory() -> usize; pub fn reset_peak_memory();
    pub fn physical_memory_gb() -> f64;              // hw.memsize / 2^30
    pub fn has_enough_ram(min_gb: i64, physical_gb: f64) -> bool; // physical >= min - 0.5
    pub fn with_utility_qos<R>(f: impl FnOnce() -> R) -> R; // runs f at QOS_CLASS_UTILITY, restores the previous class (Swift .utility)
}

// ---- downloads (ModelIO.swift HubFetch) + presence ----
pub mod hub {
    /// GET https://huggingface.co/api/models/<repo>[/revision/<sha>]?blobs=true, skip ".*"/"readme*",
    /// skip equal-size, sequential downloads of resolve/<sha|main>/<file>, atomic replace. Checks
    /// `cancel` between files. Rust-port: a pinned `revision` must match the listing's `sha`; every
    /// transferred file is verified (listed size; LFS SHA-256) before it enters `dir`.
    pub fn download(repo_id: &str, revision: Option<&str>, dir: &Path, cancel: &CancelToken,
        in_flight: &(dyn Fn(u64) + Sync)) -> Result<(), LlmError>;
    pub fn download_from(endpoint: &str, /* same args */) -> Result<(), LlmError>; // mock servers
    /// config.json + any *.safetensors at top level (SummaryService.swift:43-47).
    pub fn is_downloaded(dir: &Path) -> bool;
}

// ---- script guard (Rust-port addition) ----
pub mod script_guard {
    pub fn is_cjk(cp: u32) -> bool;                    // Han, kana, Hangul, CJK punct., fullwidth forms
    pub fn bytes_contain_cjk(bytes: &[u8]) -> bool;    // also an incomplete trailing CJK-only UTF-8 prefix
    pub fn cjk_token_ids(t: &tokenizers::Tokenizer) -> Vec<u32>; // cached by EmberTokenizer::cjk_token_ids
}

#[derive(Debug, thiserror::Error)]
pub enum LlmError { Mlx(String), Io(..), Config(String), Tokenizer(String), Template(String),
    MissingChatTemplate, BadServerResponse /* URLError(.badServerResponse) text */,
    Http(String) /* NSError localizedDescription only, no code */, Cancelled, Unsupported(String) }
```

Unloading = drop every `ModelContainer` clone, then `memory::clear_cache()` (Swift `container = nil; clearCache()`).
Typical summary pass (SummaryService.generateOnce):
```rust
let p = GenerateParameters { max_tokens: Some(1536), kv_bits: Some(8), quantized_kv_start: 256,
    temperature: 0.5, top_p: 0.95, repetition_penalty: Some(1.1), repetition_context_size: 128,
    prefill_step_size: 1024, ..Default::default() };
let out = container.perform(|ctx| ctx.generate_chat(&[ChatMessage::system(sys), ChatMessage::user(format!("{user}\n\n/no_think"))], None, &p, &abort, &mut |_| {}))?;
```

## Threading
`ModelContainer::{load, perform}` take the process-wide `ember_mlx::exclusive()` lock first (MLX is not
thread-safe; every ember-mlx op errors without it). They block while another generation runs, so call
them from a worker thread, never the main thread: `memory::with_utility_qos(|| container.perform(...))`.
Nested `perform`/`load` from inside a `perform` closure panics with a clear message (it would deadlock).
`abort` is checked before generation, between prefill chunks (→ `Err(LlmError::Cancelled)`; the cache
passed in is then partially filled — discard it) and between tokens (→ `StopReason::Cancelled`).
A `PromptCache` whose layer count differs from the model's is an error.

## Verified (2026-12-11, lab model copies)
Greedy ids bit-identical to the T05 spike on 6 cases (4B/1.7B × short/5k-token/400-token); fp, 8-bit KV
and seeded sampling (top-p, top-k, repetition 1.1/128) bit-identical to python mlx-lm built from the same
patched MLX source, driven like mlx-swift-lm. Dev tool: `cargo run --release -p ember-llm --example llm_bench`.

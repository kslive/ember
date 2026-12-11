//! `ModelContainer` / `ModelContext` (mlx-swift-lm `ModelContainer.perform`) and the directory
//! load of `LLMModelFactory._load` (`MLXLLM/LLMModelFactory.swift:546-600`).
use crate::config::{BaseConfiguration, GenerationConfigFile};
use crate::evaluate::{self, GenerateOutput, StopTokens};
use crate::kv_cache::PromptCache;
use crate::model::Qwen3Model;
use crate::tokenizer::EmberTokenizer;
use crate::{AdditionalContext, ChatMessage, GenerateParameters, LlmError};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Model + tokenizer + stop configuration; only reachable through [`ModelContainer::perform`].
pub struct ModelContext {
    pub model: Qwen3Model,
    pub tokenizer: EmberTokenizer,
    stops: StopTokens,
    directory: PathBuf,
}

/// Loaded model; cheap to clone; access is serialized (one graph builder at a time).
#[derive(Clone)]
pub struct ModelContainer {
    inner: Arc<Mutex<ModelContext>>,
    directory: PathBuf,
}

impl ModelContainer {
    /// `LLMModelFactory.shared.loadContainer(from: dir, using: EmberTokenizerLoader())`.
    pub fn load(dir: &Path) -> Result<ModelContainer, LlmError> {
        let config_path = dir.join("config.json");
        let data = std::fs::read(&config_path)?;
        let config_json: serde_json::Value =
            serde_json::from_slice(&data).map_err(|e| LlmError::Config(format!("config.json: {e}")))?;
        let base = BaseConfiguration::parse(&config_json)?;
        let model = {
            let _mlx = ember_mlx::exclusive();
            Qwen3Model::load(dir, &base, &config_json)?
        };

        // EOS: config.json, *replaced* by generation_config.json when present.
        let mut eos: HashSet<i64> = base.eos_token_ids.clone().unwrap_or_default().into_iter().collect();
        let generation_config = GenerationConfigFile::load(dir);
        if let Some(ids) = generation_config.as_ref().and_then(|g| g.eos_token_ids.clone()) {
            eos = ids.into_iter().collect();
        }
        let tokenizer = EmberTokenizer::load(dir)?;
        // buildStopTokenIds: + tokenizer.eosTokenId (extraEOSTokens empty for directory loads).
        let mut eos_token_ids: HashSet<u32> = eos.into_iter().filter(|&i| i >= 0).map(|i| i as u32).collect();
        if let Some(id) = tokenizer.eos_token_id() {
            eos_token_ids.insert(id);
        }
        let stops = StopTokens {
            eos_token_ids,
            unknown_token_id: tokenizer.unknown_token_id(),
            stop_strings: generation_config.map(|g| g.stop_strings.into_iter().collect()).unwrap_or_default(),
        };
        let ctx = ModelContext { model, tokenizer, stops, directory: dir.to_path_buf() };
        Ok(ModelContainer { inner: Arc::new(Mutex::new(ctx)), directory: dir.to_path_buf() })
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Exclusive access (Swift `container.perform`). Also holds the process-wide MLX lock
    /// ([`ember_mlx::exclusive`], taken first): two containers never build graphs at once.
    /// Blocks while another generation runs — call from a worker thread, never the main thread
    /// (wrap in [`crate::memory::with_utility_qos`] for Swift's `.utility` priority). Panics on
    /// nested `perform`/`load` from inside the closure (that would deadlock).
    pub fn perform<R>(&self, f: impl FnOnce(&mut ModelContext) -> R) -> R {
        let _mlx = ember_mlx::exclusive();
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut guard)
    }
}

impl ModelContext {
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Stop-token ids (EOS set incl. the tokenizer EOS).
    pub fn eos_token_ids(&self) -> &HashSet<u32> {
        &self.stops.eos_token_ids
    }

    /// `UserInputProcessor.prepare`: chat template → token ids; a missing template falls back
    /// to the message contents joined by `"\n\n"` (`LLMModelFactory.swift:485-498`).
    pub fn apply_chat_template(
        &self,
        messages: &[ChatMessage],
        additional_context: Option<&AdditionalContext>,
    ) -> Result<Vec<u32>, LlmError> {
        match self.tokenizer.apply_chat_template(messages, additional_context) {
            Err(LlmError::MissingChatTemplate) => {
                let prompt = messages.iter().map(|m| m.content.as_str()).collect::<Vec<_>>().join("\n\n");
                self.tokenizer.encode(&prompt, true)
            }
            r => r,
        }
    }

    pub fn encode(&self, text: &str) -> Result<Vec<u32>, LlmError> {
        self.tokenizer.encode(text, true)
    }

    pub fn decode(&self, ids: &[u32]) -> String {
        self.tokenizer.decode(ids)
    }

    /// `model.newCache(parameters:)` (no `maxKVSize` → `KVCacheSimple` per layer).
    pub fn new_cache(&self, params: &GenerateParameters) -> PromptCache {
        debug_assert!(params.max_kv_size.is_none(), "RotatingKVCache is not ported (Ember never sets maxKVSize)");
        PromptCache::new(self.model.num_layers())
    }

    /// `generate(input:cache:parameters:context:)` + Ember's chunk loop.
    pub fn generate(
        &mut self,
        input_tokens: &[u32],
        cache: Option<&mut PromptCache>,
        params: &GenerateParameters,
        abort: &AtomicBool,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, LlmError> {
        if params.max_kv_size.is_some() {
            return Err(LlmError::Unsupported("maxKVSize (RotatingKVCache)".into()));
        }
        let mut fresh;
        let cache = match cache {
            Some(c) => c,
            None => {
                fresh = self.new_cache(params);
                &mut fresh
            }
        };
        evaluate::generate(&self.model, &self.tokenizer, &self.stops, input_tokens, cache, params, abort, on_chunk)
    }

    /// `UserInput(chat:)` → prepare → generate with a fresh cache.
    pub fn generate_chat(
        &mut self,
        messages: &[ChatMessage],
        additional_context: Option<&AdditionalContext>,
        params: &GenerateParameters,
        abort: &AtomicBool,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, LlmError> {
        let tokens = self.apply_chat_template(messages, additional_context)?;
        self.generate(&tokens, None, params, abort, on_chunk)
    }
}

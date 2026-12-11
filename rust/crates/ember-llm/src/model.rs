//! Model architectures and their shared building blocks.
//!
//! * Qwen3 — port of mlx-swift-lm 3.31.4 `MLXLLM/Models/Qwen3.swift` (tied + untied heads).
//! * [`crate::qwen35`] — Qwen3.5 (`qwen3_5`, hybrid Gated DeltaNet + gated attention).
//! * [`crate::deepseek_v3`] — DeepSeek-V3 layout (`deepseek_v3`: MLA + sigmoid-routed MoE),
//!   used by Sber's GigaChat 3.x Lightning.
//!
//! Weight loading follows `MLXLMCommon/Load.swift`: every `*.safetensors` in the directory,
//! quantized layers detected by the presence of `<path>.scales`.
use crate::LlmError;
use crate::config::{BaseConfiguration, Qwen3Configuration};
use crate::deepseek_v3::DeepseekV3Model;
use crate::kv_cache::PromptCache;
use crate::qwen35::Qwen35Model;
use ember_mlx::{Array, Result as MlxResult, fast, ops};
use std::collections::HashMap;
use std::path::Path;

/// A loaded causal LM (dispatch on `config.json` `model_type`).
pub enum LanguageModel {
    Qwen3(Qwen3Model),
    Qwen35(Qwen35Model),
    DeepseekV3(DeepseekV3Model),
}

impl LanguageModel {
    /// `model_type` values this build can run.
    pub const SUPPORTED_TYPES: &'static [&'static str] = &["qwen3", "qwen3_5", "qwen3_5_text", "deepseek_v3"];

    pub fn load(dir: &Path, base: &BaseConfiguration, config_json: &serde_json::Value) -> Result<LanguageModel, LlmError> {
        let model = match base.model_type.as_str() {
            "qwen3" => LanguageModel::Qwen3(Qwen3Model::load(dir, base, config_json)?),
            "qwen3_5" | "qwen3_5_text" => LanguageModel::Qwen35(Qwen35Model::load(dir, base, config_json)?),
            "deepseek_v3" => LanguageModel::DeepseekV3(DeepseekV3Model::load(dir, base, config_json)?),
            other => return Err(LlmError::Config(format!("Unsupported model type: {other}"))),
        };
        Ok(model)
    }

    /// `config.json` `model_type` family (`"qwen3"`, `"qwen3_5"`, `"deepseek_v3"`).
    pub fn model_type(&self) -> &'static str {
        match self {
            LanguageModel::Qwen3(_) => "qwen3",
            LanguageModel::Qwen35(_) => "qwen3_5",
            LanguageModel::DeepseekV3(_) => "deepseek_v3",
        }
    }

    pub fn num_layers(&self) -> usize {
        match self {
            LanguageModel::Qwen3(m) => m.num_layers(),
            LanguageModel::Qwen35(m) => m.num_layers(),
            LanguageModel::DeepseekV3(m) => m.num_layers(),
        }
    }

    /// Width of the output logits (`config.json` `vocab_size`).
    pub fn vocab_size(&self) -> i32 {
        match self {
            LanguageModel::Qwen3(m) => m.configuration.vocabulary_size,
            LanguageModel::Qwen35(m) => m.configuration.vocab_size,
            LanguageModel::DeepseekV3(m) => m.configuration.vocab_size,
        }
    }

    /// `model.newCache(parameters:)` without `maxKVSize`.
    pub fn new_cache(&self) -> PromptCache {
        match self {
            LanguageModel::Qwen3(m) => PromptCache::new(m.num_layers()),
            LanguageModel::Qwen35(m) => m.new_cache(),
            LanguageModel::DeepseekV3(m) => m.new_cache(),
        }
    }

    /// `callAsFunction(inputs [B, L], cache:)` → logits [B, L, vocab].
    pub fn forward(&self, inputs: &Array, cache: &mut PromptCache) -> MlxResult<Array> {
        if cache.layers.len() != self.num_layers() {
            return Err(ember_mlx::Error(format!(
                "PromptCache has {} layers, model has {}",
                cache.layers.len(),
                self.num_layers()
            )));
        }
        match self {
            LanguageModel::Qwen3(m) => m.forward(inputs, cache),
            LanguageModel::Qwen35(m) => m.forward(inputs, cache),
            LanguageModel::DeepseekV3(m) => m.forward(inputs, cache),
        }
    }
}

/// Every `*.safetensors` of `dir` (sorted, merged) — lazily mapped; nothing is read until a
/// tensor is evaluated, so dropped entries (vision towers, MTP heads) cost no memory.
pub(crate) fn load_weight_files(dir: &Path) -> Result<HashMap<String, Array>, LlmError> {
    let mut files: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "safetensors"))
        .collect();
    files.sort();
    let mut map = HashMap::new();
    for f in &files {
        for (k, v) in ember_mlx::io::load_safetensors(f)? {
            map.insert(k, v);
        }
    }
    Ok(map)
}

/// `Linear` / `QuantizedLinear` (no bias in Qwen3; bias kept for completeness).
pub(crate) enum Linear {
    Dense { weight: Array, bias: Option<Array> },
    Quantized { weight: Array, scales: Array, biases: Option<Array>, bias: Option<Array>, group_size: i32, bits: i32, mode: String },
}

impl Linear {
    pub(crate) fn forward(&self, x: &Array) -> MlxResult<Array> {
        match self {
            Linear::Dense { weight, bias } => {
                let y = matmul_t(x, weight)?;
                match bias {
                    Some(b) => ops::add(&y, b),
                    None => Ok(y),
                }
            }
            Linear::Quantized { weight, scales, biases, bias, group_size, bits, mode } => {
                let y = ops::quantized_matmul(x, weight, scales, biases.as_ref(), true, *group_size, *bits, mode)?;
                match bias {
                    Some(b) => ops::add(&y, b),
                    None => Ok(y),
                }
            }
        }
    }

    /// MLX-LM `MultiLinear` / `QuantizedMultiLinear` (weight `[heads, out, in]`):
    /// `x @ W.swapaxes(-1, -2)` when `transpose`, else `x @ W`.
    pub(crate) fn multi(&self, x: &Array, transpose: bool) -> MlxResult<Array> {
        match self {
            Linear::Dense { weight, .. } => {
                if transpose {
                    ops::matmul(x, &ops::swapaxes(weight, -1, -2)?)
                } else {
                    ops::matmul(x, weight)
                }
            }
            Linear::Quantized { weight, scales, biases, group_size, bits, mode, .. } => {
                ops::quantized_matmul(x, weight, scales, biases.as_ref(), transpose, *group_size, *bits, mode)
            }
        }
    }

    pub(crate) fn arrays(&self) -> Vec<&Array> {
        match self {
            Linear::Dense { weight, bias } => std::iter::once(weight).chain(bias.iter()).collect(),
            Linear::Quantized { weight, scales, biases, bias, .. } => {
                [weight, scales].into_iter().chain(biases.iter()).chain(bias.iter()).collect()
            }
        }
    }
}

/// `matmul(x, weight.T)` (MLXNN `Linear` without bias).
pub(crate) fn matmul_t(x: &Array, w: &Array) -> MlxResult<Array> {
    let wt = ops::transpose(w, &[1, 0])?;
    ops::matmul(x, &wt)
}

/// `Embedding` / `QuantizedEmbedding`.
pub(crate) enum Embedding {
    Dense { weight: Array },
    Quantized { weight: Array, scales: Array, biases: Option<Array>, group_size: i32, bits: i32, mode: String },
}

impl Embedding {
    /// `callAsFunction(x)`: flatten ids, gather rows (dequantize), reshape to `shape + [-1]`.
    pub(crate) fn forward(&self, ids: &Array) -> MlxResult<Array> {
        let mut s = ids.shape();
        let flat = ops::flatten(ids)?;
        let out = match self {
            Embedding::Dense { weight } => ops::take_axis(weight, &flat, 0)?,
            Embedding::Quantized { weight, scales, biases, group_size, bits, mode } => {
                let w = ops::take_axis(weight, &flat, 0)?;
                let sc = ops::take_axis(scales, &flat, 0)?;
                let b = biases.as_ref().map(|b| ops::take_axis(b, &flat, 0)).transpose()?;
                ops::dequantize(&w, &sc, b.as_ref(), *group_size, *bits, mode)?
            }
        };
        s.push(-1);
        ops::reshape(&out, &s)
    }

    /// `asLinear(x)` (tied head).
    pub(crate) fn as_linear(&self, x: &Array) -> MlxResult<Array> {
        match self {
            Embedding::Dense { weight } => matmul_t(x, weight),
            Embedding::Quantized { weight, scales, biases, group_size, bits, mode } => {
                ops::quantized_matmul(x, weight, scales, biases.as_ref(), true, *group_size, *bits, mode)
            }
        }
    }

    pub(crate) fn arrays(&self) -> Vec<&Array> {
        match self {
            Embedding::Dense { weight } => vec![weight],
            Embedding::Quantized { weight, scales, biases, .. } => [weight, scales].into_iter().chain(biases.iter()).collect(),
        }
    }
}

struct Attention {
    wq: Linear,
    wk: Linear,
    wv: Linear,
    wo: Linear,
    q_norm: Array,
    k_norm: Array,
}

struct Mlp {
    gate: Linear,
    down: Linear,
    up: Linear,
}

struct Block {
    attention: Attention,
    mlp: Mlp,
    input_layer_norm: Array,
    post_attention_layer_norm: Array,
}

/// `Qwen3Model`.
pub struct Qwen3Model {
    pub configuration: Qwen3Configuration,
    embed_tokens: Embedding,
    layers: Vec<Block>,
    norm: Array,
    lm_head: Option<Linear>,
    scale: f32,
}

pub(crate) struct WeightMap {
    pub(crate) map: HashMap<String, Array>,
}

impl WeightMap {
    pub(crate) fn take(&mut self, key: &str) -> Result<Array, LlmError> {
        self.map.remove(key).ok_or_else(|| LlmError::Config(format!("missing weight {key}")))
    }

    /// `update(parameters:verify: [.all])`: weights the model does not consume are an error.
    pub(crate) fn finish(self, model: &str) -> Result<(), LlmError> {
        if self.map.is_empty() {
            return Ok(());
        }
        let mut keys: Vec<&String> = self.map.keys().collect();
        keys.sort();
        keys.truncate(20);
        Err(LlmError::Config(format!("Unhandled keys {keys:?} in {model}")))
    }

    pub(crate) fn linear(&mut self, path: &str, base: &BaseConfiguration) -> Result<Linear, LlmError> {
        let weight = self.take(&format!("{path}.weight"))?;
        let bias = self.map.remove(&format!("{path}.bias"));
        if self.map.contains_key(&format!("{path}.scales"))
            && let Some(q) = base.quantization_for(path)
        {
            return Ok(Linear::Quantized {
                weight,
                scales: self.take(&format!("{path}.scales"))?,
                biases: self.map.remove(&format!("{path}.biases")),
                bias,
                group_size: q.group_size,
                bits: q.bits,
                mode: q.mode.clone(),
            });
        }
        Ok(Linear::Dense { weight, bias })
    }

    pub(crate) fn embedding(&mut self, path: &str, base: &BaseConfiguration) -> Result<Embedding, LlmError> {
        let weight = self.take(&format!("{path}.weight"))?;
        if self.map.contains_key(&format!("{path}.scales"))
            && let Some(q) = base.quantization_for(path)
        {
            return Ok(Embedding::Quantized {
                weight,
                scales: self.take(&format!("{path}.scales"))?,
                biases: self.map.remove(&format!("{path}.biases")),
                group_size: q.group_size,
                bits: q.bits,
                mode: q.mode.clone(),
            });
        }
        Ok(Embedding::Dense { weight })
    }
}

impl Qwen3Model {
    /// Loads config + every `*.safetensors` of `dir` (sorted, merged), then `eval`s all weights.
    pub fn load(dir: &Path, base: &BaseConfiguration, config_json: &serde_json::Value) -> Result<Qwen3Model, LlmError> {
        if base.model_type != "qwen3" {
            return Err(LlmError::Config(format!("Unsupported model type: {}", base.model_type)));
        }
        let cfg = Qwen3Configuration::parse(config_json)?;
        let mut map = load_weight_files(dir)?;
        // Qwen3Model.sanitize: tied embeddings drop lm_head.weight.
        if cfg.tie_word_embeddings {
            map.remove("lm_head.weight");
        }
        let mut w = WeightMap { map };
        let mut layers = Vec::with_capacity(cfg.hidden_layers);
        for i in 0..cfg.hidden_layers {
            let p = format!("model.layers.{i}");
            layers.push(Block {
                attention: Attention {
                    wq: w.linear(&format!("{p}.self_attn.q_proj"), base)?,
                    wk: w.linear(&format!("{p}.self_attn.k_proj"), base)?,
                    wv: w.linear(&format!("{p}.self_attn.v_proj"), base)?,
                    wo: w.linear(&format!("{p}.self_attn.o_proj"), base)?,
                    q_norm: w.take(&format!("{p}.self_attn.q_norm.weight"))?,
                    k_norm: w.take(&format!("{p}.self_attn.k_norm.weight"))?,
                },
                mlp: Mlp {
                    gate: w.linear(&format!("{p}.mlp.gate_proj"), base)?,
                    down: w.linear(&format!("{p}.mlp.down_proj"), base)?,
                    up: w.linear(&format!("{p}.mlp.up_proj"), base)?,
                },
                input_layer_norm: w.take(&format!("{p}.input_layernorm.weight"))?,
                post_attention_layer_norm: w.take(&format!("{p}.post_attention_layernorm.weight"))?,
            });
        }
        let embed_tokens = w.embedding("model.embed_tokens", base)?;
        let norm = w.take("model.norm.weight")?;
        let lm_head = if cfg.tie_word_embeddings { None } else { Some(w.linear("lm_head", base)?) };
        // `model.update(parameters:verify: [.all])` (Load.swift:56): weights the model does not
        // consume are an error (missing ones already failed in `take`).
        if !w.map.is_empty() {
            let mut keys: Vec<&String> = w.map.keys().collect();
            keys.sort();
            return Err(LlmError::Config(format!("Unhandled keys {keys:?} in Qwen3Model")));
        }
        let scale = (cfg.head_dim as f32).powf(-0.5);
        let model = Qwen3Model { configuration: cfg, embed_tokens, layers, norm, lm_head, scale };
        // `eval(model)`: materialize every parameter.
        ember_mlx::transforms::eval(&model.parameters())?;
        Ok(model)
    }

    fn parameters(&self) -> Vec<&Array> {
        let mut v = self.embed_tokens.arrays();
        for l in &self.layers {
            for lin in [&l.attention.wq, &l.attention.wk, &l.attention.wv, &l.attention.wo, &l.mlp.gate, &l.mlp.down, &l.mlp.up] {
                v.extend(lin.arrays());
            }
            v.extend([&l.attention.q_norm, &l.attention.k_norm, &l.input_layer_norm, &l.post_attention_layer_norm]);
        }
        v.push(&self.norm);
        if let Some(h) = &self.lm_head {
            v.extend(h.arrays());
        }
        v
    }

    pub fn num_layers(&self) -> usize {
        self.layers.len()
    }

    /// `callAsFunction(inputs [B, L], cache:)` → logits [B, L, vocab].
    pub fn forward(&self, inputs: &Array, cache: &mut PromptCache) -> MlxResult<Array> {
        let cfg = &self.configuration;
        if cache.layers.len() != self.layers.len() {
            return Err(ember_mlx::Error(format!(
                "PromptCache has {} layers, model has {}",
                cache.layers.len(),
                self.layers.len()
            )));
        }
        let mut h = self.embed_tokens.forward(inputs)?;
        let (b, l) = (h.dim(0), h.dim(1));
        // createAttentionMask(h:cache: cache.first) → cache.makeMask(n: L, ...).
        let mask = match cache.layers.first() {
            Some(c) => c.make_mask(l),
            None => {
                if l > 1 {
                    fast::MaskMode::Causal
                } else {
                    fast::MaskMode::None
                }
            }
        };
        for (layer, c) in self.layers.iter().zip(cache.layers.iter_mut()) {
            let x = fast::rms_norm(&h, &layer.input_layer_norm, cfg.rms_norm_eps)?;
            let a = &layer.attention;
            let q = a.wq.forward(&x)?;
            let k = a.wk.forward(&x)?;
            let v = a.wv.forward(&x)?;
            let q = ops::transpose(
                &fast::rms_norm(&ops::reshape(&q, &[b, l, cfg.attention_heads, -1])?, &a.q_norm, cfg.rms_norm_eps)?,
                &[0, 2, 1, 3],
            )?;
            let k = ops::transpose(
                &fast::rms_norm(&ops::reshape(&k, &[b, l, cfg.kv_heads, -1])?, &a.k_norm, cfg.rms_norm_eps)?,
                &[0, 2, 1, 3],
            )?;
            let v = ops::transpose(&ops::reshape(&v, &[b, l, cfg.kv_heads, -1])?, &[0, 2, 1, 3])?;
            let offset = c.offset();
            let q = fast::rope(&q, cfg.head_dim, false, Some(cfg.rope_theta), cfg.rope_scale, offset)?;
            let k = fast::rope(&k, cfg.head_dim, false, Some(cfg.rope_theta), cfg.rope_scale, offset)?;
            let o = c.attention(&q, &k, &v, self.scale, &mask)?;
            let o = ops::reshape(&ops::transpose(&o, &[0, 2, 1, 3])?, &[b, l, -1])?;
            let r = a.wo.forward(&o)?;
            let hh = ops::add(&h, &r)?;
            let x2 = fast::rms_norm(&hh, &layer.post_attention_layer_norm, cfg.rms_norm_eps)?;
            let m = &layer.mlp;
            let r = m.down.forward(&ops::multiply(&ops::silu(&m.gate.forward(&x2)?)?, &m.up.forward(&x2)?)?)?;
            h = ops::add(&hh, &r)?;
        }
        let out = fast::rms_norm(&h, &self.norm, cfg.rms_norm_eps)?;
        match &self.lm_head {
            Some(head) => head.forward(&out),
            None => self.embed_tokens.as_linear(&out),
        }
    }
}

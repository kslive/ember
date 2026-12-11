//! Qwen3.5 (`model_type: qwen3_5`, dense text tower) — port of mlx-lm `models/qwen3_5`
//! (`Qwen3_5TextModel`, `DecoderLayer`, `GatedDeltaNet`, `checkpoint.sanitize`) with the
//! gated attention / MLP / gated RMSNorm of `models/qwen3_next/layers.py`.
//!
//! Hybrid stack: every `full_attention_interval`-th layer is gated softmax attention (GQA,
//! q/k RMSNorm, partial RoPE, sigmoid output gate, regular KV cache); the others are Gated
//! DeltaNet linear attention (causal depthwise conv + gated delta recurrence, O(1) state).
//! Vision tower and MTP weights shipped in the MLX conversions are ignored (never read).
use crate::LlmError;
use crate::config::BaseConfiguration;
use crate::gated_delta::{gated_delta_update, normalize_qk};
use crate::kv_cache::{ArraysCache, KVCache, KVCacheSimple, PromptCache};
use crate::model::{Embedding, Linear, WeightMap, load_weight_files};
use ember_mlx::fast::MaskMode;
use ember_mlx::{Array, Dtype, Result as MlxResult, fast, ops};
use serde_json::Value;
use std::path::Path;

/// `TextModelArgs` (dense subset; MoE variants are rejected).
#[derive(Clone, Debug, PartialEq)]
pub struct Qwen35Configuration {
    pub hidden_size: i32,
    pub num_hidden_layers: usize,
    pub intermediate_size: i32,
    pub num_attention_heads: i32,
    pub num_key_value_heads: i32,
    pub head_dim: i32,
    pub rms_norm_eps: f32,
    pub vocab_size: i32,
    pub linear_num_value_heads: i32,
    pub linear_num_key_heads: i32,
    pub linear_key_head_dim: i32,
    pub linear_value_head_dim: i32,
    pub linear_conv_kernel_dim: i32,
    pub full_attention_interval: usize,
    pub rope_theta: f32,
    pub partial_rotary_factor: f32,
    pub tie_word_embeddings: bool,
    pub max_position_embeddings: i64,
}

impl Qwen35Configuration {
    /// Parses `text_config` (or the top level for text-only checkpoints).
    pub fn parse(json: &Value) -> Result<Qwen35Configuration, LlmError> {
        let t = json.get("text_config").filter(|v| v.is_object()).unwrap_or(json);
        let int = |k: &str| t.get(k).and_then(Value::as_i64);
        let req = |k: &str| int(k).ok_or_else(|| LlmError::Config(format!("config.json: missing or invalid {k}")));
        if int("num_experts").unwrap_or(0) > 0 {
            return Err(LlmError::Config("Unsupported model type: qwen3_5 MoE".into()));
        }
        let rope = t.get("rope_parameters").or_else(|| t.get("rope_scaling")).filter(|v| v.is_object());
        let rope_type = rope
            .and_then(|r| r.get("type").or_else(|| r.get("rope_type")))
            .and_then(Value::as_str)
            .unwrap_or("default");
        if rope_type != "default" {
            return Err(LlmError::Config(format!("unsupported rope_scaling type {rope_type}")));
        }
        let rope_f = |k: &str, d: f64| {
            rope.and_then(|r| r.get(k)).or_else(|| t.get(k)).and_then(Value::as_f64).unwrap_or(d)
        };
        let hidden_size = req("hidden_size")? as i32;
        let num_attention_heads = req("num_attention_heads")? as i32;
        Ok(Qwen35Configuration {
            hidden_size,
            num_hidden_layers: req("num_hidden_layers")? as usize,
            intermediate_size: req("intermediate_size")? as i32,
            num_attention_heads,
            num_key_value_heads: req("num_key_value_heads")? as i32,
            head_dim: int("head_dim").map(|v| v as i32).unwrap_or(hidden_size / num_attention_heads),
            rms_norm_eps: t.get("rms_norm_eps").and_then(Value::as_f64).unwrap_or(1e-6) as f32,
            vocab_size: req("vocab_size")? as i32,
            linear_num_value_heads: req("linear_num_value_heads")? as i32,
            linear_num_key_heads: req("linear_num_key_heads")? as i32,
            linear_key_head_dim: req("linear_key_head_dim")? as i32,
            linear_value_head_dim: req("linear_value_head_dim")? as i32,
            linear_conv_kernel_dim: int("linear_conv_kernel_dim").unwrap_or(4) as i32,
            full_attention_interval: int("full_attention_interval").unwrap_or(4).max(1) as usize,
            rope_theta: rope_f("rope_theta", 100_000.0) as f32,
            partial_rotary_factor: rope_f("partial_rotary_factor", 0.25) as f32,
            tie_word_embeddings: t.get("tie_word_embeddings").and_then(Value::as_bool).unwrap_or(false),
            max_position_embeddings: int("max_position_embeddings").unwrap_or(131072),
        })
    }

    /// `DecoderLayer.is_linear`.
    pub fn is_linear(&self, layer: usize) -> bool {
        (layer + 1) % self.full_attention_interval != 0
    }
}

struct Mlp {
    gate: Linear,
    down: Linear,
    up: Linear,
}

impl Mlp {
    fn forward(&self, x: &Array) -> MlxResult<Array> {
        self.down.forward(&ops::multiply(&ops::silu(&self.gate.forward(x)?)?, &self.up.forward(x)?)?)
    }
}

/// `Qwen3NextAttention`: q_proj emits `[queries | gate]` per head; output is gated by
/// `sigmoid(gate)` before o_proj.
struct GatedAttention {
    q_proj: Linear,
    k_proj: Linear,
    v_proj: Linear,
    o_proj: Linear,
    q_norm: Array,
    k_norm: Array,
}

/// `GatedDeltaNet`.
struct GatedDeltaNet {
    in_proj_qkv: Linear,
    in_proj_z: Linear,
    in_proj_b: Linear,
    in_proj_a: Linear,
    /// Depthwise conv weight `[conv_dim, K, 1]` (MLX layout).
    conv1d: Array,
    dt_bias: Array,
    a_log: Array,
    /// `Qwen3NextRMSNormGated.weight`.
    norm: Array,
    out_proj: Linear,
}

enum Mixer {
    Linear(GatedDeltaNet),
    Attention(GatedAttention),
}

struct Layer {
    mixer: Mixer,
    mlp: Mlp,
    input_layernorm: Array,
    post_attention_layernorm: Array,
}

pub struct Qwen35Model {
    pub configuration: Qwen35Configuration,
    embed_tokens: Embedding,
    layers: Vec<Layer>,
    norm: Array,
    lm_head: Option<Linear>,
}

/// Weight-name layout of a checkpoint (`checkpoint._upgrade_mlx_layout` / `from_text_layout`).
struct Layout {
    /// Prefix of `embed_tokens` / `layers` / `norm`.
    model: &'static str,
    lm_head: &'static str,
    /// Prefixes that belong to the vision tower / MTP head (dropped).
    ignored: &'static [&'static str],
}

fn detect_layout(keys: &[&String]) -> Layout {
    if keys.iter().any(|k| k.starts_with("language_model.model.")) {
        // mlx-lm / mlx-vlm conversions (mlx-community/Qwen3.5-*-4bit).
        Layout { model: "language_model.model.", lm_head: "language_model.lm_head", ignored: &["vision_tower.", "language_model.mtp.", "mtp."] }
    } else if keys.iter().any(|k| k.starts_with("model.language_model.")) {
        // Hugging Face `Qwen3_5ForConditionalGeneration`.
        Layout { model: "model.language_model.", lm_head: "lm_head", ignored: &["model.visual.", "mtp."] }
    } else {
        Layout { model: "model.", lm_head: "lm_head", ignored: &["mtp.", "model.visual."] }
    }
}

/// HF stores these norms as an offset from 1; MLX conversions store `1 + weight`.
const OFFSET_NORMS: &[&str] = &[".input_layernorm.weight", ".post_attention_layernorm.weight", ".q_norm.weight", ".k_norm.weight"];

impl Qwen35Model {
    pub fn load(dir: &Path, base: &BaseConfiguration, config_json: &Value) -> Result<Qwen35Model, LlmError> {
        let cfg = Qwen35Configuration::parse(config_json)?;
        let mut map = load_weight_files(dir)?;
        let layout = {
            let keys: Vec<&String> = map.keys().collect();
            detect_layout(&keys)
        };
        map.retain(|k, _| !layout.ignored.iter().any(|p| k.starts_with(p)));
        // checkpoint.sanitize: HF checkpoints keep conv1d channels-first `[C, 1, K]` and
        // zero-centred norms; MLX conversions are already `[C, K, 1]` / `1 + w`.
        let from_hf = map.iter().any(|(k, v)| k.ends_with("conv1d.weight") && v.dim(-1) != 1);
        if from_hf {
            let final_norm = format!("{}norm.weight", layout.model);
            let one = Array::scalar_f32(1.0);
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                let v = map.remove(&k).unwrap();
                let v = if k.ends_with("conv1d.weight") && v.dim(-1) != 1 {
                    ops::swapaxes(&v, 1, 2)?
                } else if k == final_norm || OFFSET_NORMS.iter().any(|s| k.ends_with(s)) {
                    ops::astype(&ops::add(&v, &one)?, v.dtype())?
                } else {
                    v
                };
                map.insert(k, v);
            }
        }
        let head_key = format!("{}.weight", layout.lm_head);
        let tied = cfg.tie_word_embeddings || !map.contains_key(&head_key);
        if tied {
            map.remove(&head_key);
        }
        let mut w = WeightMap { map };
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let p = format!("{}layers.{i}", layout.model);
            let mixer = if cfg.is_linear(i) {
                let a = format!("{p}.linear_attn");
                Mixer::Linear(GatedDeltaNet {
                    in_proj_qkv: w.linear(&format!("{a}.in_proj_qkv"), base)?,
                    in_proj_z: w.linear(&format!("{a}.in_proj_z"), base)?,
                    in_proj_b: w.linear(&format!("{a}.in_proj_b"), base)?,
                    in_proj_a: w.linear(&format!("{a}.in_proj_a"), base)?,
                    conv1d: w.take(&format!("{a}.conv1d.weight"))?,
                    dt_bias: w.take(&format!("{a}.dt_bias"))?,
                    a_log: w.take(&format!("{a}.A_log"))?,
                    norm: w.take(&format!("{a}.norm.weight"))?,
                    out_proj: w.linear(&format!("{a}.out_proj"), base)?,
                })
            } else {
                let a = format!("{p}.self_attn");
                Mixer::Attention(GatedAttention {
                    q_proj: w.linear(&format!("{a}.q_proj"), base)?,
                    k_proj: w.linear(&format!("{a}.k_proj"), base)?,
                    v_proj: w.linear(&format!("{a}.v_proj"), base)?,
                    o_proj: w.linear(&format!("{a}.o_proj"), base)?,
                    q_norm: w.take(&format!("{a}.q_norm.weight"))?,
                    k_norm: w.take(&format!("{a}.k_norm.weight"))?,
                })
            };
            layers.push(Layer {
                mixer,
                mlp: Mlp {
                    gate: w.linear(&format!("{p}.mlp.gate_proj"), base)?,
                    down: w.linear(&format!("{p}.mlp.down_proj"), base)?,
                    up: w.linear(&format!("{p}.mlp.up_proj"), base)?,
                },
                input_layernorm: w.take(&format!("{p}.input_layernorm.weight"))?,
                post_attention_layernorm: w.take(&format!("{p}.post_attention_layernorm.weight"))?,
            });
        }
        let embed_tokens = w.embedding(&format!("{}embed_tokens", layout.model), base)?;
        let norm = w.take(&format!("{}norm.weight", layout.model))?;
        let lm_head = if tied { None } else { Some(w.linear(layout.lm_head, base)?) };
        w.finish("Qwen35Model")?;
        let model = Qwen35Model { configuration: cfg, embed_tokens, layers, norm, lm_head };
        ember_mlx::transforms::eval(&model.parameters())?;
        Ok(model)
    }

    fn parameters(&self) -> Vec<&Array> {
        let mut v = self.embed_tokens.arrays();
        for l in &self.layers {
            match &l.mixer {
                Mixer::Linear(g) => {
                    for lin in [&g.in_proj_qkv, &g.in_proj_z, &g.in_proj_b, &g.in_proj_a, &g.out_proj] {
                        v.extend(lin.arrays());
                    }
                    v.extend([&g.conv1d, &g.dt_bias, &g.a_log, &g.norm]);
                }
                Mixer::Attention(a) => {
                    for lin in [&a.q_proj, &a.k_proj, &a.v_proj, &a.o_proj] {
                        v.extend(lin.arrays());
                    }
                    v.extend([&a.q_norm, &a.k_norm]);
                }
            }
            for lin in [&l.mlp.gate, &l.mlp.down, &l.mlp.up] {
                v.extend(lin.arrays());
            }
            v.extend([&l.input_layernorm, &l.post_attention_layernorm]);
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

    /// `make_cache`: `ArraysCache(size=2)` for linear layers, `KVCache` for attention layers.
    pub fn new_cache(&self) -> PromptCache {
        PromptCache {
            layers: (0..self.layers.len())
                .map(|i| {
                    if self.configuration.is_linear(i) {
                        KVCache::Arrays(ArraysCache::default())
                    } else {
                        KVCache::Simple(KVCacheSimple::new())
                    }
                })
                .collect(),
        }
    }

    pub fn forward(&self, inputs: &Array, cache: &mut PromptCache) -> MlxResult<Array> {
        let cfg = &self.configuration;
        let mut h = self.embed_tokens.forward(inputs)?;
        let l = h.dim(1);
        // create_attention_mask(h, cache[fa_idx]): causal for a multi-token chunk.
        let fa_mask = cache.layers.get(cfg.full_attention_interval - 1).map(|c| c.make_mask(l)).unwrap_or(MaskMode::None);
        for (layer, c) in self.layers.iter().zip(cache.layers.iter_mut()) {
            let x = fast::rms_norm(&h, &layer.input_layernorm, cfg.rms_norm_eps)?;
            let r = match &layer.mixer {
                Mixer::Linear(g) => match c {
                    KVCache::Arrays(state) => self.gated_delta_net(g, &x, state)?,
                    _ => return Err(ember_mlx::Error("Qwen3.5 linear layer needs an ArraysCache".into())),
                },
                Mixer::Attention(a) => self.attention(a, &x, &fa_mask, c)?,
            };
            let hh = ops::add(&h, &r)?;
            let m = layer.mlp.forward(&fast::rms_norm(&hh, &layer.post_attention_layernorm, cfg.rms_norm_eps)?)?;
            h = ops::add(&hh, &m)?;
        }
        let out = fast::rms_norm(&h, &self.norm, cfg.rms_norm_eps)?;
        match &self.lm_head {
            Some(head) => head.forward(&out),
            None => self.embed_tokens.as_linear(&out),
        }
    }

    fn attention(&self, a: &GatedAttention, x: &Array, mask: &MaskMode, cache: &mut KVCache) -> MlxResult<Array> {
        let cfg = &self.configuration;
        let (b, l) = (x.dim(0), x.dim(1));
        let qg = ops::reshape(&a.q_proj.forward(x)?, &[b, l, cfg.num_attention_heads, -1])?;
        let mut parts = ops::split_sections(&qg, &[cfg.head_dim], -1)?;
        let gate = ops::reshape(&parts.pop().expect("gate"), &[b, l, -1])?;
        let queries = parts.pop().expect("queries");
        let keys = ops::reshape(&a.k_proj.forward(x)?, &[b, l, cfg.num_key_value_heads, -1])?;
        let values = ops::reshape(&a.v_proj.forward(x)?, &[b, l, cfg.num_key_value_heads, -1])?;
        let q = ops::transpose(&fast::rms_norm(&queries, &a.q_norm, cfg.rms_norm_eps)?, &[0, 2, 1, 3])?;
        let k = ops::transpose(&fast::rms_norm(&keys, &a.k_norm, cfg.rms_norm_eps)?, &[0, 2, 1, 3])?;
        let v = ops::transpose(&values, &[0, 2, 1, 3])?;
        let rot = (cfg.head_dim as f32 * cfg.partial_rotary_factor) as i32;
        let offset = cache.offset();
        let q = fast::rope(&q, rot, false, Some(cfg.rope_theta), 1.0, offset)?;
        let k = fast::rope(&k, rot, false, Some(cfg.rope_theta), 1.0, offset)?;
        let scale = (cfg.head_dim as f32).powf(-0.5);
        let o = cache.attention(&q, &k, &v, scale, mask)?;
        let o = ops::reshape(&ops::transpose(&o, &[0, 2, 1, 3])?, &[b, l, -1])?;
        a.o_proj.forward(&ops::multiply(&o, &ops::sigmoid(&gate)?)?)
    }

    fn gated_delta_net(&self, g: &GatedDeltaNet, x: &Array, cache: &mut ArraysCache) -> MlxResult<Array> {
        let cfg = &self.configuration;
        let (b, s) = (x.dim(0), x.dim(1));
        let (hk, dk) = (cfg.linear_num_key_heads, cfg.linear_key_head_dim);
        let (hv, dv) = (cfg.linear_num_value_heads, cfg.linear_value_head_dim);
        let key_dim = hk * dk;
        let conv_dim = 2 * key_dim + hv * dv;
        let n_keep = cfg.linear_conv_kernel_dim - 1;

        let qkv = g.in_proj_qkv.forward(x)?;
        let z = ops::reshape(&g.in_proj_z.forward(x)?, &[b, s, hv, dv])?;
        let beta_logits = g.in_proj_b.forward(x)?;
        let a = g.in_proj_a.forward(x)?;

        let conv_state = match cache.conv_state.take() {
            Some(c) => c,
            None => ops::zeros(&[b, n_keep, conv_dim], x.dtype())?,
        };
        let conv_input = ops::concatenate(&[&conv_state, &qkv], 1)?;
        let total = conv_input.dim(1);
        cache.conv_state = Some(ops::contiguous(&ops::slice(&conv_input, &[0, total - n_keep, 0], &[b, total, conv_dim])?)?);
        let conv_out = ops::silu(&ops::conv1d(&conv_input, &g.conv1d, 1, 0, 1, conv_dim)?)?;

        let mut parts = ops::split_sections(&conv_out, &[key_dim, 2 * key_dim], -1)?;
        let v = ops::reshape(&parts.pop().expect("v"), &[b, s, hv, dv])?;
        let k = ops::reshape(&parts.pop().expect("k"), &[b, s, hk, dk])?;
        let q = ops::reshape(&parts.pop().expect("q"), &[b, s, hk, dk])?;
        let (q, k) = normalize_qk(&q, &k, (dk as f32).powf(-0.5), 1e-6)?;

        let (out, state) = gated_delta_update(&q, &k, &v, &a, &beta_logits, &g.a_log, &g.dt_bias, cache.ssm_state.as_ref())?;
        cache.ssm_state = Some(state);
        cache.offset += s;

        // Qwen3NextRMSNormGated: precise_swiglu(out, z, rms_norm(out)).
        let normed = fast::rms_norm(&out, &g.norm, cfg.rms_norm_eps)?;
        let gated = ops::multiply(&ops::silu(&ops::astype(&z, Dtype::Float32)?)?, &ops::astype(&normed, Dtype::Float32)?)?;
        let gated = ops::astype(&gated, out.dtype())?;
        g.out_proj.forward(&ops::reshape(&gated, &[b, s, -1])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qwen35_4b_config() -> Value {
        serde_json::json!({
            "model_type": "qwen3_5",
            "quantization": {"group_size": 64, "bits": 4, "mode": "affine"},
            "text_config": {
                "attn_output_gate": true, "full_attention_interval": 4, "head_dim": 256,
                "hidden_size": 2560, "intermediate_size": 9216, "linear_conv_kernel_dim": 4,
                "linear_key_head_dim": 128, "linear_num_key_heads": 16, "linear_num_value_heads": 32,
                "linear_value_head_dim": 128, "max_position_embeddings": 262144,
                "model_type": "qwen3_5_text", "num_attention_heads": 16, "num_hidden_layers": 32,
                "num_key_value_heads": 4, "rms_norm_eps": 1e-6, "tie_word_embeddings": true,
                "vocab_size": 248320,
                "rope_parameters": {"mrope_interleaved": true, "mrope_section": [11, 11, 10],
                    "rope_type": "default", "rope_theta": 10000000, "partial_rotary_factor": 0.25}
            }
        })
    }

    #[test]
    fn parses_mlx_community_text_config() {
        let c = Qwen35Configuration::parse(&qwen35_4b_config()).unwrap();
        assert_eq!(c.num_hidden_layers, 32);
        assert_eq!(c.head_dim, 256);
        assert_eq!(c.rope_theta, 10_000_000.0);
        assert_eq!(c.partial_rotary_factor, 0.25);
        assert!(c.tie_word_embeddings);
        assert_eq!((c.linear_num_key_heads, c.linear_num_value_heads), (16, 32));
        // 3 linear layers, then one full-attention layer.
        assert_eq!((0..8).map(|i| c.is_linear(i)).collect::<Vec<_>>(), [true, true, true, false, true, true, true, false]);
    }

    #[test]
    fn rejects_moe_and_scaled_rope() {
        let mut j = qwen35_4b_config();
        j["text_config"]["num_experts"] = 256.into();
        assert!(Qwen35Configuration::parse(&j).is_err());
        let mut j = qwen35_4b_config();
        j["text_config"]["rope_parameters"]["rope_type"] = "yarn".into();
        assert!(Qwen35Configuration::parse(&j).is_err());
    }

    #[test]
    fn layout_detection() {
        let k = |s: &str| s.to_string();
        let (a, b, c) = (k("language_model.model.layers.0.mlp.up_proj.weight"), k("vision_tower.blocks.0.x"), k("model.language_model.norm.weight"));
        assert_eq!(detect_layout(&[&a, &b]).model, "language_model.model.");
        assert_eq!(detect_layout(&[&c]).model, "model.language_model.");
        assert_eq!(detect_layout(&[&k("model.layers.0.x")]).model, "model.");
    }

    /// A tiny random-weight model runs prefill + decode through the hybrid cache, and a
    /// prefill split into chunks gives the same logits as a single pass.
    #[test]
    fn tiny_model_chunked_prefill_matches_single_pass() {
        if !ember_mlx::metal_is_available() {
            return;
        }
        let _mlx = ember_mlx::exclusive();
        let model = tiny_model();
        let ids: Vec<i32> = vec![1, 5, 9, 3, 7, 2, 8];
        let full = {
            let mut cache = model.new_cache();
            model.forward(&Array::from_i32(&ids, &[1, 7]), &mut cache).unwrap()
        };
        let mut cache = model.new_cache();
        model.forward(&Array::from_i32(&ids[..4], &[1, 4]), &mut cache).unwrap();
        model.forward(&Array::from_i32(&ids[4..6], &[1, 2]), &mut cache).unwrap();
        let last = model.forward(&Array::from_i32(&ids[6..], &[1, 1]), &mut cache).unwrap();
        assert_eq!(cache.offset(), 7);
        assert!(!cache.is_trimmable());
        let a = ops::slice(&full, &[0, 6, 0], &[1, 7, 16]).unwrap().to_vec_f32().unwrap();
        let b = last.to_vec_f32().unwrap();
        let diff = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
        assert!(diff < 1e-3, "chunked vs single-pass logits differ by {diff}");
    }

    fn tiny_model() -> Qwen35Model {
        let mut seed = 7u64;
        let mut rnd = |shape: &[i32], scale: f32| {
            let n: i32 = shape.iter().product();
            let data: Vec<f32> = (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    (((seed >> 33) as f32 / (1u64 << 31) as f32) - 0.5) * scale
                })
                .collect();
            Array::from_f32(&data, shape)
        };
        let cfg = Qwen35Configuration {
            hidden_size: 64,
            num_hidden_layers: 4,
            intermediate_size: 96,
            num_attention_heads: 2,
            num_key_value_heads: 1,
            head_dim: 32,
            rms_norm_eps: 1e-6,
            vocab_size: 16,
            linear_num_value_heads: 4,
            linear_num_key_heads: 2,
            linear_key_head_dim: 32,
            linear_value_head_dim: 16,
            linear_conv_kernel_dim: 4,
            full_attention_interval: 2,
            rope_theta: 10000.0,
            partial_rotary_factor: 0.25,
            tie_word_embeddings: true,
            max_position_embeddings: 4096,
        };
        let dense = |w: Array| Linear::Dense { weight: w, bias: None };
        let (h, kd, vd) = (64, 2 * 32, 4 * 16);
        let conv_dim = 2 * kd + vd;
        let layers = (0..4)
            .map(|i| Layer {
                mixer: if cfg.is_linear(i) {
                    Mixer::Linear(GatedDeltaNet {
                        in_proj_qkv: dense(rnd(&[conv_dim, h], 0.3)),
                        in_proj_z: dense(rnd(&[vd, h], 0.3)),
                        in_proj_b: dense(rnd(&[4, h], 0.3)),
                        in_proj_a: dense(rnd(&[4, h], 0.3)),
                        conv1d: rnd(&[conv_dim, 4, 1], 0.5),
                        dt_bias: rnd(&[4], 1.0),
                        a_log: rnd(&[4], 1.0),
                        norm: rnd(&[16], 1.0),
                        out_proj: dense(rnd(&[h, vd], 0.3)),
                    })
                } else {
                    Mixer::Attention(GatedAttention {
                        q_proj: dense(rnd(&[2 * 32 * 2, h], 0.3)),
                        k_proj: dense(rnd(&[32, h], 0.3)),
                        v_proj: dense(rnd(&[32, h], 0.3)),
                        o_proj: dense(rnd(&[h, 64], 0.3)),
                        q_norm: rnd(&[32], 1.0),
                        k_norm: rnd(&[32], 1.0),
                    })
                },
                mlp: Mlp { gate: dense(rnd(&[96, h], 0.3)), down: dense(rnd(&[h, 96], 0.3)), up: dense(rnd(&[96, h], 0.3)) },
                input_layernorm: rnd(&[h], 1.0),
                post_attention_layernorm: rnd(&[h], 1.0),
            })
            .collect();
        Qwen35Model { configuration: cfg, embed_tokens: Embedding::Dense { weight: rnd(&[16, h], 1.0) }, layers, norm: rnd(&[h], 1.0), lm_head: None }
    }
}

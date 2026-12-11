//! DeepSeek-V3 layout (`model_type: deepseek_v3`) — port of mlx-lm `models/deepseek_v3`
//! (`DeepseekV3Attention` in its absorbed-MLA form, `group_expert_select`, `DeepseekV3MoE`,
//! `checkpoint.sanitize` for MLX conversions), `layers/moe.py` (`SwitchGLU`, sorted gather)
//! and `layers/rope.py` (`YarnRoPE`). Sber's GigaChat 3.x Lightning (10B-A1.8B) uses it.
//!
//! * Attention: multi-head latent attention without q-LoRA support gaps (both `q_proj` and
//!   `q_a_proj/q_b_proj` paths). The cache holds only the normalised KV latent + the shared
//!   rotary key ([`KVCache::Latent`]): 576 values per token per layer.
//! * MLP: the first `first_k_dense_replace` layers are dense SwiGLU; the rest are MoE with
//!   sigmoid scores, `e_score_correction_bias` (`noaux_tc`), top-k routed experts
//!   (`gather_qmm`) plus shared experts.
use crate::LlmError;
use crate::config::BaseConfiguration;
use crate::kv_cache::{KVCache, KVCacheSimple, PromptCache};
use crate::model::{Embedding, Linear, WeightMap, load_weight_files};
use ember_mlx::fast::MaskMode;
use ember_mlx::{Array, Dtype, Result as MlxResult, fast, ops};
use serde_json::Value;
use std::path::Path;

/// `ModelArgs` of mlx-lm `deepseek_v3` (same defaults).
#[derive(Clone, Debug, PartialEq)]
pub struct DeepseekV3Configuration {
    pub vocab_size: i32,
    pub hidden_size: i32,
    pub intermediate_size: i32,
    pub moe_intermediate_size: i32,
    pub num_hidden_layers: usize,
    pub num_attention_heads: i32,
    pub n_shared_experts: Option<i32>,
    pub n_routed_experts: Option<i32>,
    pub routed_scaling_factor: f32,
    pub kv_lora_rank: i32,
    pub q_lora_rank: Option<i32>,
    pub qk_rope_head_dim: i32,
    pub v_head_dim: i32,
    pub qk_nope_head_dim: i32,
    pub norm_topk_prob: bool,
    pub n_group: i32,
    pub topk_group: i32,
    pub num_experts_per_tok: i32,
    pub moe_layer_freq: usize,
    pub first_k_dense_replace: usize,
    pub rms_norm_eps: f32,
    pub rope_theta: f32,
    pub rope_scaling: Option<Value>,
    pub attention_bias: bool,
}

impl DeepseekV3Configuration {
    pub fn parse(j: &Value) -> Result<DeepseekV3Configuration, LlmError> {
        let int = |k: &str, d: i64| j.get(k).and_then(Value::as_i64).unwrap_or(d);
        let opt = |k: &str| j.get(k).and_then(Value::as_i64).map(|v| v as i32);
        let f = |k: &str, d: f64| j.get(k).and_then(Value::as_f64).unwrap_or(d);
        let topk_method = j.get("topk_method").and_then(Value::as_str).unwrap_or("noaux_tc");
        if topk_method != "noaux_tc" {
            return Err(LlmError::Config(format!("Unsupported topk method: {topk_method}")));
        }
        let scoring = j.get("scoring_func").and_then(Value::as_str).unwrap_or("sigmoid");
        if scoring != "sigmoid" {
            return Err(LlmError::Config(format!("Unsupported scoring_func: {scoring}")));
        }
        let cfg = DeepseekV3Configuration {
            vocab_size: int("vocab_size", 102400) as i32,
            hidden_size: int("hidden_size", 4096) as i32,
            intermediate_size: int("intermediate_size", 11008) as i32,
            moe_intermediate_size: int("moe_intermediate_size", 1407) as i32,
            num_hidden_layers: int("num_hidden_layers", 30) as usize,
            num_attention_heads: int("num_attention_heads", 32) as i32,
            n_shared_experts: opt("n_shared_experts"),
            n_routed_experts: opt("n_routed_experts"),
            routed_scaling_factor: f("routed_scaling_factor", 1.0) as f32,
            kv_lora_rank: int("kv_lora_rank", 512) as i32,
            q_lora_rank: match j.get("q_lora_rank") {
                Some(Value::Null) => None,
                Some(v) => v.as_i64().map(|v| v as i32),
                None => Some(1536),
            },
            qk_rope_head_dim: int("qk_rope_head_dim", 64) as i32,
            v_head_dim: int("v_head_dim", 128) as i32,
            qk_nope_head_dim: int("qk_nope_head_dim", 128) as i32,
            norm_topk_prob: j.get("norm_topk_prob").and_then(Value::as_bool).unwrap_or(true),
            n_group: int("n_group", 1) as i32,
            topk_group: int("topk_group", 1) as i32,
            num_experts_per_tok: int("num_experts_per_tok", 1) as i32,
            moe_layer_freq: int("moe_layer_freq", 1).max(1) as usize,
            first_k_dense_replace: int("first_k_dense_replace", 0) as usize,
            rms_norm_eps: f("rms_norm_eps", 1e-6) as f32,
            rope_theta: f("rope_theta", 10000.0) as f32,
            rope_scaling: j.get("rope_scaling").filter(|v| v.is_object()).cloned(),
            attention_bias: j.get("attention_bias").and_then(Value::as_bool).unwrap_or(false),
        };
        if cfg.n_group > 1 {
            // Group-limited routing (DeepSeek-V3 671B) is not needed by any catalog model.
            return Err(LlmError::Config(format!("Unsupported n_group {} (group-limited routing)", cfg.n_group)));
        }
        Ok(cfg)
    }

    fn q_head_dim(&self) -> i32 {
        self.qk_nope_head_dim + self.qk_rope_head_dim
    }

    fn is_moe_layer(&self, i: usize) -> bool {
        self.n_routed_experts.is_some() && i >= self.first_k_dense_replace && i % self.moe_layer_freq == 0
    }

    /// Softmax scale incl. the YaRN `mscale_all_dim` correction (`DeepseekV3Attention.__init__`).
    pub fn attention_scale(&self) -> f32 {
        let mut scale = (self.q_head_dim() as f64).powf(-0.5);
        if let Some(rs) = &self.rope_scaling {
            let mscale_all_dim = rs.get("mscale_all_dim").and_then(Value::as_f64).unwrap_or(0.0);
            if mscale_all_dim != 0.0 {
                let factor = rs.get("factor").and_then(Value::as_f64).unwrap_or(1.0);
                if factor > 1.0 {
                    let s = 0.1 * mscale_all_dim * factor.ln() + 1.0;
                    scale *= s * s;
                }
            }
        }
        scale as f32
    }
}

/// `initialize_rope(dims, base, traditional: true, scaling_config)` for `default`/`linear`
/// and `yarn` (`deepseek_yarn`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Rope {
    Plain { base: f32, scale: f32 },
    Yarn { freqs: Vec<f32>, mscale: f32 },
}

impl Rope {
    pub(crate) fn new(dims: i32, base: f32, scaling: Option<&Value>) -> Result<Rope, LlmError> {
        let Some(sc) = scaling else { return Ok(Rope::Plain { base, scale: 1.0 }) };
        let ty = sc.get("type").or_else(|| sc.get("rope_type")).and_then(Value::as_str).unwrap_or("default");
        let g = |k: &str, d: f64| sc.get(k).and_then(Value::as_f64).unwrap_or(d);
        match ty {
            "default" => Ok(Rope::Plain { base, scale: 1.0 }),
            "linear" => Ok(Rope::Plain { base, scale: 1.0 / g("factor", 1.0) as f32 }),
            "yarn" | "deepseek_yarn" => {
                let factor = g("factor", 1.0);
                let orig = g("original_max_position_embeddings", 4096.0);
                let (beta_fast, beta_slow) = (g("beta_fast", 32.0), g("beta_slow", 1.0));
                let (mscale, mscale_all_dim) = (g("mscale", 1.0), g("mscale_all_dim", 0.0));
                let truncate = sc.get("truncate").and_then(Value::as_bool).unwrap_or(true);
                let base = base as f64;
                let d = dims as f64;
                let correction_dim = |rot: f64| (d * (orig / (rot * 2.0 * std::f64::consts::PI)).ln()) / (2.0 * base.ln());
                let (mut low, mut high) = (correction_dim(beta_fast), correction_dim(beta_slow));
                if truncate {
                    low = low.floor();
                    high = high.ceil();
                }
                let (low, high) = (low.max(0.0), high.min(d - 1.0));
                let get_mscale = |scale: f64, m: f64| if scale <= 1.0 { 1.0 } else { 0.1 * m * scale.ln() + 1.0 };
                let ms = get_mscale(factor, mscale) / get_mscale(factor, mscale_all_dim);
                let half = (dims / 2) as usize;
                let hi = if low == high { high + 0.001 } else { high };
                let freqs = (0..half)
                    .map(|i| {
                        // float32 like `mx.arange(..., dtype=float32)` math in mlx-lm.
                        let extra = (base as f32).powf((2 * i) as f32 / dims as f32);
                        let inter = factor as f32 * extra;
                        let ramp = (((i as f64) - low) / (hi - low)).clamp(0.0, 1.0) as f32;
                        let mask = 1.0 - ramp;
                        (inter * extra) / (inter * mask + extra * (1.0 - mask))
                    })
                    .collect();
                Ok(Rope::Yarn { freqs, mscale: ms as f32 })
            }
            other => Err(LlmError::Config(format!("unsupported rope_scaling type {other}"))),
        }
    }

    fn apply(&self, x: &Array, dims: i32, offset: i32, freqs: Option<&Array>) -> MlxResult<Array> {
        match self {
            Rope::Plain { base, scale } => fast::rope(x, dims, true, Some(*base), *scale, offset),
            Rope::Yarn { mscale, .. } => {
                let x = if *mscale != 1.0 { ops::multiply(x, &Array::scalar_f32_as(*mscale, x.dtype())?)? } else { x.clone() };
                fast::rope_with_freqs(&x, dims, true, 1.0, offset, freqs.expect("yarn freqs"))
            }
        }
    }
}

struct Mlp {
    gate: Linear,
    up: Linear,
    down: Linear,
}

impl Mlp {
    fn forward(&self, x: &Array) -> MlxResult<Array> {
        self.down.forward(&ops::multiply(&ops::silu(&self.gate.forward(x)?)?, &self.up.forward(x)?)?)
    }
}

enum QueryProj {
    Direct(Linear),
    LoRA { a: Linear, norm: Array, b: Linear },
}

struct Attention {
    q: QueryProj,
    kv_a_proj_with_mqa: Linear,
    kv_a_layernorm: Array,
    /// `MultiLinear(qk_nope, kv_lora_rank, heads)`: weight `[H, kv_lora_rank, qk_nope]`.
    embed_q: Linear,
    /// `MultiLinear(kv_lora_rank, v_head_dim, heads)`: weight `[H, v_head_dim, kv_lora_rank]`.
    unembed_out: Linear,
    o_proj: Linear,
}

/// `SwitchGLU` (weights `[experts, out, in]`).
struct SwitchGlu {
    gate: Linear,
    up: Linear,
    down: Linear,
}

fn switch_linear(lin: &Linear, x: &Array, idx: &Array, sorted: bool) -> MlxResult<Array> {
    match lin {
        Linear::Quantized { weight, scales, biases, bias, group_size, bits, mode } => {
            let y = ops::gather_qmm(x, weight, scales, biases.as_ref(), None, Some(idx), true, *group_size, *bits, mode, sorted)?;
            match bias {
                Some(b) => ops::add(&y, &ops::expand_dims(&ops::take_axis(b, idx, 0)?, -2)?),
                None => Ok(y),
            }
        }
        Linear::Dense { weight, bias } => {
            let y = ops::gather_mm(x, &ops::swapaxes(weight, -1, -2)?, None, Some(idx), sorted)?;
            match bias {
                Some(b) => ops::add(&y, &ops::expand_dims(&ops::take_axis(b, idx, 0)?, -2)?),
                None => Ok(y),
            }
        }
    }
}

impl SwitchGlu {
    /// `x [B, L, D]`, `indices [B, L, k]` → `[B, L, k, D]`.
    fn forward(&self, x: &Array, indices: &Array) -> MlxResult<Array> {
        let s = indices.shape();
        let (b, l, k) = (s[0], s[1], s[2]);
        let d = x.dim(-1);
        let run = |x: &Array, idx: &Array, sorted: bool| -> MlxResult<Array> {
            let up = switch_linear(&self.up, x, idx, sorted)?;
            let gate = switch_linear(&self.gate, x, idx, sorted)?;
            switch_linear(&self.down, &ops::multiply(&ops::silu(&gate)?, &up)?, idx, sorted)
        };
        if indices.size() >= 64 {
            // _gather_sort / _scatter_unsort: group tokens by expert for contiguous weight reads.
            let flat = ops::flatten(indices)?;
            let order = ops::argsort_axis(&flat, 0)?;
            let inv_order = ops::argsort_axis(&order, 0)?;
            let rows = ops::floor_divide(&order, &Array::scalar_i32(k))?;
            let xs = ops::take_axis(&ops::reshape(x, &[b * l, 1, d])?, &rows, 0)?;
            let idx = ops::take_axis(&flat, &order, 0)?;
            let y = run(&xs, &idx, true)?;
            ops::reshape(&ops::take_axis(&y, &inv_order, 0)?, &[b, l, k, d])
        } else {
            let x5 = ops::expand_dims(&ops::expand_dims(x, -2)?, -3)?;
            ops::reshape(&run(&x5, indices, false)?, &[b, l, k, d])
        }
    }
}

struct Moe {
    gate_weight: Array,
    e_score_correction_bias: Array,
    switch_mlp: SwitchGlu,
    shared_experts: Option<Mlp>,
}

enum FeedForward {
    Dense(Mlp),
    Moe(Moe),
}

struct Layer {
    attn: Attention,
    mlp: FeedForward,
    input_layernorm: Array,
    post_attention_layernorm: Array,
}

pub struct DeepseekV3Model {
    pub configuration: DeepseekV3Configuration,
    embed_tokens: Embedding,
    layers: Vec<Layer>,
    norm: Array,
    lm_head: Linear,
    rope: Rope,
    rope_freqs: Option<Array>,
    scale: f32,
}

impl DeepseekV3Model {
    pub fn load(dir: &Path, base: &BaseConfiguration, config_json: &Value) -> Result<DeepseekV3Model, LlmError> {
        let cfg = DeepseekV3Configuration::parse(config_json)?;
        let mut map = load_weight_files(dir)?;
        // checkpoint.sanitize: drop the multi-token-prediction layer(s) and precomputed freqs.
        let n = cfg.num_hidden_layers;
        map.retain(|k, _| {
            if k.contains("rotary_emb.inv_freq") {
                return false;
            }
            match k.strip_prefix("model.layers.").and_then(|r| r.split('.').next()).and_then(|i| i.parse::<usize>().ok()) {
                Some(i) => i < n,
                None => true,
            }
        });
        if map.keys().any(|k| k.contains(".kv_b_proj.") || k.contains(".experts.0.")) {
            return Err(LlmError::Config(
                "deepseek_v3: un-converted checkpoint (kv_b_proj / per-expert weights); use an mlx-lm conversion".into(),
            ));
        }
        let mut w = WeightMap { map };
        let mut layers = Vec::with_capacity(n);
        for i in 0..n {
            let p = format!("model.layers.{i}");
            let a = format!("{p}.self_attn");
            let q = match cfg.q_lora_rank {
                None => QueryProj::Direct(w.linear(&format!("{a}.q_proj"), base)?),
                Some(_) => QueryProj::LoRA {
                    a: w.linear(&format!("{a}.q_a_proj"), base)?,
                    norm: w.take(&format!("{a}.q_a_layernorm.weight"))?,
                    b: w.linear(&format!("{a}.q_b_proj"), base)?,
                },
            };
            let attn = Attention {
                q,
                kv_a_proj_with_mqa: w.linear(&format!("{a}.kv_a_proj_with_mqa"), base)?,
                kv_a_layernorm: w.take(&format!("{a}.kv_a_layernorm.weight"))?,
                embed_q: w.linear(&format!("{a}.embed_q"), base)?,
                unembed_out: w.linear(&format!("{a}.unembed_out"), base)?,
                o_proj: w.linear(&format!("{a}.o_proj"), base)?,
            };
            let m = format!("{p}.mlp");
            let mlp = if cfg.is_moe_layer(i) {
                FeedForward::Moe(Moe {
                    gate_weight: w.take(&format!("{m}.gate.weight"))?,
                    e_score_correction_bias: w.take(&format!("{m}.gate.e_score_correction_bias"))?,
                    switch_mlp: SwitchGlu {
                        gate: w.linear(&format!("{m}.switch_mlp.gate_proj"), base)?,
                        up: w.linear(&format!("{m}.switch_mlp.up_proj"), base)?,
                        down: w.linear(&format!("{m}.switch_mlp.down_proj"), base)?,
                    },
                    shared_experts: match cfg.n_shared_experts {
                        Some(_) => Some(Mlp {
                            gate: w.linear(&format!("{m}.shared_experts.gate_proj"), base)?,
                            up: w.linear(&format!("{m}.shared_experts.up_proj"), base)?,
                            down: w.linear(&format!("{m}.shared_experts.down_proj"), base)?,
                        }),
                        None => None,
                    },
                })
            } else {
                FeedForward::Dense(Mlp {
                    gate: w.linear(&format!("{m}.gate_proj"), base)?,
                    up: w.linear(&format!("{m}.up_proj"), base)?,
                    down: w.linear(&format!("{m}.down_proj"), base)?,
                })
            };
            layers.push(Layer {
                attn,
                mlp,
                input_layernorm: w.take(&format!("{p}.input_layernorm.weight"))?,
                post_attention_layernorm: w.take(&format!("{p}.post_attention_layernorm.weight"))?,
            });
        }
        let embed_tokens = w.embedding("model.embed_tokens", base)?;
        let norm = w.take("model.norm.weight")?;
        let lm_head = w.linear("lm_head", base)?;
        w.finish("DeepseekV3Model")?;
        let rope = Rope::new(cfg.qk_rope_head_dim, cfg.rope_theta, cfg.rope_scaling.as_ref())?;
        let rope_freqs = match &rope {
            Rope::Yarn { freqs, .. } => Some(Array::from_f32(freqs, &[freqs.len() as i32])),
            Rope::Plain { .. } => None,
        };
        let scale = cfg.attention_scale();
        let model = DeepseekV3Model { configuration: cfg, embed_tokens, layers, norm, lm_head, rope, rope_freqs, scale };
        let mut params = model.parameters();
        params.extend(model.rope_freqs.iter());
        ember_mlx::transforms::eval(&params)?;
        Ok(model)
    }

    fn parameters(&self) -> Vec<&Array> {
        let mut v = self.embed_tokens.arrays();
        fn mlp_arrays<'a>(m: &'a Mlp, v: &mut Vec<&'a Array>) {
            for lin in [&m.gate, &m.up, &m.down] {
                v.extend(lin.arrays());
            }
        }
        for l in &self.layers {
            let a = &l.attn;
            match &a.q {
                QueryProj::Direct(q) => v.extend(q.arrays()),
                QueryProj::LoRA { a: qa, norm, b } => {
                    v.extend(qa.arrays());
                    v.push(norm);
                    v.extend(b.arrays());
                }
            }
            for lin in [&a.kv_a_proj_with_mqa, &a.embed_q, &a.unembed_out, &a.o_proj] {
                v.extend(lin.arrays());
            }
            v.push(&a.kv_a_layernorm);
            match &l.mlp {
                FeedForward::Dense(m) => mlp_arrays(m, &mut v),
                FeedForward::Moe(m) => {
                    v.extend([&m.gate_weight, &m.e_score_correction_bias]);
                    for lin in [&m.switch_mlp.gate, &m.switch_mlp.up, &m.switch_mlp.down] {
                        v.extend(lin.arrays());
                    }
                    if let Some(s) = &m.shared_experts {
                        mlp_arrays(s, &mut v);
                    }
                }
            }
            v.extend([&l.input_layernorm, &l.post_attention_layernorm]);
        }
        v.push(&self.norm);
        v.extend(self.lm_head.arrays());
        v
    }

    pub fn num_layers(&self) -> usize {
        self.layers.len()
    }

    pub fn new_cache(&self) -> PromptCache {
        PromptCache { layers: (0..self.layers.len()).map(|_| KVCache::Latent(KVCacheSimple::new())).collect() }
    }

    pub fn forward(&self, inputs: &Array, cache: &mut PromptCache) -> MlxResult<Array> {
        let cfg = &self.configuration;
        let mut h = self.embed_tokens.forward(inputs)?;
        let l = h.dim(1);
        // create_attention_mask(h, cache[0], return_array=True): boolean causal mask for L > 1.
        let mask = if l > 1 {
            let offset = cache.layers.first().map(|c| c.offset()).unwrap_or(0);
            let rinds = ops::arange_i32(0, offset + l)?;
            let linds = ops::arange_i32(offset, offset + l)?;
            Some(ops::greater_equal(&ops::expand_dims(&linds, -1)?, &ops::expand_dims(&rinds, 0)?)?)
        } else {
            None
        };
        for (layer, c) in self.layers.iter().zip(cache.layers.iter_mut()) {
            let KVCache::Latent(c) = c else {
                return Err(ember_mlx::Error("DeepSeek-V3 needs a latent cache".into()));
            };
            let x = fast::rms_norm(&h, &layer.input_layernorm, cfg.rms_norm_eps)?;
            let r = self.attention(&layer.attn, &x, mask.as_ref(), c)?;
            let hh = ops::add(&h, &r)?;
            let x2 = fast::rms_norm(&hh, &layer.post_attention_layernorm, cfg.rms_norm_eps)?;
            let r = match &layer.mlp {
                FeedForward::Dense(m) => m.forward(&x2)?,
                FeedForward::Moe(m) => self.moe(m, &x2)?,
            };
            h = ops::add(&hh, &r)?;
        }
        let out = fast::rms_norm(&h, &self.norm, cfg.rms_norm_eps)?;
        self.lm_head.forward(&out)
    }

    fn attention(&self, a: &Attention, x: &Array, mask: Option<&Array>, cache: &mut KVCacheSimple) -> MlxResult<Array> {
        let cfg = &self.configuration;
        let (b, l) = (x.dim(0), x.dim(1));
        let h = cfg.num_attention_heads;
        let q = match &a.q {
            QueryProj::Direct(p) => p.forward(x)?,
            QueryProj::LoRA { a: qa, norm, b: qb } => qb.forward(&fast::rms_norm(&qa.forward(x)?, norm, 1e-6)?)?,
        };
        let q = ops::transpose(&ops::reshape(&q, &[b, l, h, cfg.q_head_dim()])?, &[0, 2, 1, 3])?;
        let mut qp = ops::split_sections(&q, &[cfg.qk_nope_head_dim], -1)?;
        let q_pe = qp.pop().expect("q_pe");
        let q_nope = qp.pop().expect("q_nope");
        let mut kv = ops::split_sections(&a.kv_a_proj_with_mqa.forward(x)?, &[cfg.kv_lora_rank], -1)?;
        let k_pe = kv.pop().expect("k_pe");
        let compressed = kv.pop().expect("latent");
        let k_pe = ops::transpose(&ops::reshape(&k_pe, &[b, l, 1, cfg.qk_rope_head_dim])?, &[0, 2, 1, 3])?;
        let kv_latent = fast::rms_norm(&compressed, &a.kv_a_layernorm, 1e-6)?;

        let offset = cache.offset;
        let q_pe = self.rope.apply(&q_pe, cfg.qk_rope_head_dim, offset, self.rope_freqs.as_ref())?;
        let k_pe = self.rope.apply(&k_pe, cfg.qk_rope_head_dim, offset, self.rope_freqs.as_ref())?;
        let kv_latent = ops::expand_dims(&kv_latent, 1)?;
        let (kv_latent, k_pe) = cache.update(&kv_latent, &k_pe)?;

        let scaled_q_pe = ops::multiply(&q_pe, &Array::scalar_f32_as(self.scale, q_pe.dtype())?)?;
        let mut pe_scores = ops::matmul(&scaled_q_pe, &ops::swapaxes(&k_pe, -1, -2)?)?;
        if let Some(m) = mask {
            let min = Array::scalar_f32_as(dtype_min(pe_scores.dtype()), pe_scores.dtype())?;
            pe_scores = ops::where_(m, &pe_scores, &min)?;
        }
        let output = if l == 1 {
            let q_lat = a.embed_q.multi(&q_nope, true)?;
            let o = fast::scaled_dot_product_attention(&q_lat, &kv_latent, &kv_latent, self.scale, &MaskMode::Array(pe_scores))?;
            a.unembed_out.multi(&o, true)?
        } else {
            let k = a.embed_q.multi(&kv_latent, false)?;
            let v = a.unembed_out.multi(&kv_latent, true)?;
            fast::scaled_dot_product_attention(&q_nope, &k, &v, self.scale, &MaskMode::Array(pe_scores))?
        };
        let output = ops::reshape(&ops::transpose(&output, &[0, 2, 1, 3])?, &[b, l, -1])?;
        a.o_proj.forward(&output)
    }

    /// `DeepseekV3MoE.__call__` with `group_expert_select` (n_group = 1).
    fn moe(&self, m: &Moe, x: &Array) -> MlxResult<Array> {
        let cfg = &self.configuration;
        let k = cfg.num_experts_per_tok;
        let gates = ops::matmul(x, &ops::swapaxes(&m.gate_weight, -1, -2)?)?;
        let orig = ops::sigmoid(&ops::astype(&gates, Dtype::Float32)?)?;
        let biased = ops::add(&orig, &m.e_score_correction_bias)?;
        let part = ops::argpartition_axis(&ops::negative(&biased)?, k - 1, -1)?;
        let s = part.shape();
        let mut stop = s.clone();
        *stop.last_mut().unwrap() = k;
        let inds = ops::slice(&part, &vec![0; s.len()], &stop)?;
        let mut scores = ops::take_along_axis(&orig, &inds, -1)?;
        if k > 1 && cfg.norm_topk_prob {
            scores = ops::divide(&scores, &ops::sum_axis(&scores, -1, true)?)?;
        }
        if cfg.routed_scaling_factor != 1.0 {
            scores = ops::multiply(&scores, &Array::scalar_f32(cfg.routed_scaling_factor))?;
        }
        let y = m.switch_mlp.forward(x, &inds)?;
        let dtype = y.dtype();
        let y = ops::astype(&ops::sum_axis(&ops::multiply(&y, &ops::expand_dims(&scores, -1)?)?, -2, false)?, dtype)?;
        match &m.shared_experts {
            Some(s) => ops::add(&y, &s.forward(x)?),
            None => Ok(y),
        }
    }
}

/// `mx.finfo(dtype).min`.
fn dtype_min(d: Dtype) -> f32 {
    match d {
        Dtype::Float16 => -65504.0,
        Dtype::Bfloat16 => -3.389_531_4e38,
        _ => f32::MIN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gigachat31_config() -> Value {
        serde_json::json!({
            "architectures": ["DeepseekV3ForCausalLM"], "attention_bias": false, "bos_token_id": 1,
            "eos_token_id": 2, "first_k_dense_replace": 1, "hidden_act": "silu", "hidden_size": 1536,
            "intermediate_size": 8960, "kv_lora_rank": 512, "max_position_embeddings": 262144,
            "model_type": "deepseek_v3", "moe_intermediate_size": 1280, "moe_layer_freq": 1,
            "n_group": 1, "n_routed_experts": 64, "n_shared_experts": 1, "norm_topk_prob": true,
            "num_attention_heads": 32, "num_experts_per_tok": 4, "num_hidden_layers": 26,
            "num_key_value_heads": 32, "num_nextn_predict_layers": 0, "q_lora_rank": null,
            "qk_nope_head_dim": 128, "qk_rope_head_dim": 64, "rms_norm_eps": 1e-6,
            "rope_scaling": {"beta_fast": 32.0, "beta_slow": 1.0, "factor": 64.0, "mscale": 1.0,
                "mscale_all_dim": 1.0, "original_max_position_embeddings": 4096, "rope_type": "yarn"},
            "rope_theta": 100000, "routed_scaling_factor": 1, "scoring_func": "sigmoid",
            "topk_group": 1, "topk_method": "noaux_tc", "v_head_dim": 192, "vocab_size": 128256,
            "quantization": {"group_size": 64, "bits": 4, "mode": "affine"}
        })
    }

    #[test]
    fn parses_gigachat_lightning_config() {
        let c = DeepseekV3Configuration::parse(&gigachat31_config()).unwrap();
        assert_eq!(c.q_lora_rank, None);
        assert_eq!(c.q_head_dim(), 192);
        assert!(!c.is_moe_layer(0));
        assert!(c.is_moe_layer(1) && c.is_moe_layer(25));
        // 192^-0.5 · (0.1·ln 64 + 1)².
        let expected = 192f64.powf(-0.5) * (0.1 * 64f64.ln() + 1.0).powi(2);
        assert!((c.attention_scale() as f64 - expected).abs() < 1e-6);
    }

    #[test]
    fn rejects_group_routing_and_softmax_scores() {
        let mut j = gigachat31_config();
        j["n_group"] = 8.into();
        assert!(DeepseekV3Configuration::parse(&j).is_err());
        let mut j = gigachat31_config();
        j["scoring_func"] = "softmax".into();
        assert!(DeepseekV3Configuration::parse(&j).is_err());
    }

    /// YaRN frequencies follow mlx-lm `YarnRoPE` (dims=64, base=1e5, factor=64, original=4096,
    /// beta 32/1): the high-frequency band keeps `base^(2i/d)`, the low-frequency band is
    /// multiplied by `factor`, mscale is 1.
    #[test]
    fn yarn_freqs_match_reference() {
        let c = DeepseekV3Configuration::parse(&gigachat31_config()).unwrap();
        let Rope::Yarn { freqs, mscale } = Rope::new(64, 100000.0, c.rope_scaling.as_ref()).unwrap() else { panic!() };
        assert_eq!(freqs.len(), 32);
        assert_eq!(mscale, 1.0);
        assert!((freqs[0] - 1.0).abs() < 1e-6);
        // dims 0..low keep base^(2i/d); dims ≥ high are scaled by `factor`.
        let extra = |i: usize| 100000f32.powf((2 * i) as f32 / 64.0);
        assert!((freqs[1] - extra(1)).abs() / extra(1) < 1e-6);
        assert!((freqs[31] - 64.0 * extra(31)).abs() / (64.0 * extra(31)) < 1e-5);
    }

    #[test]
    fn switch_glu_sorted_and_unsorted_paths_agree() {
        if !ember_mlx::metal_is_available() {
            return;
        }
        let _mlx = ember_mlx::exclusive();
        let mut seed = 3u64;
        let mut rnd = |shape: &[i32]| {
            let n: i32 = shape.iter().product();
            let data: Vec<f32> = (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    ((seed >> 33) as f32 / (1u64 << 31) as f32) - 0.5
                })
                .collect();
            Array::from_f32(&data, shape)
        };
        let (e, d, hdim) = (8, 256, 128);
        let q = |w: Array| {
            let (wq, s, bb) = ops::quantize(&w, 64, 4, "affine").unwrap();
            Linear::Quantized { weight: wq, scales: s, biases: bb, bias: None, group_size: 64, bits: 4, mode: "affine".into() }
        };
        let sw = SwitchGlu { gate: q(rnd(&[e, hdim, d])), up: q(rnd(&[e, hdim, d])), down: q(rnd(&[e, d, hdim])) };
        // 20 tokens × top-4 = 80 ≥ 64 → sorted path; compare with per-token (unsorted) calls.
        let (l, k) = (20, 4);
        let x = rnd(&[1, l, d]);
        let idx: Vec<i32> = (0..l * k).map(|i| (i * 7 + i / k) % e).collect();
        let inds = Array::from_i32(&idx, &[1, l, k]);
        let sorted = sw.forward(&x, &inds).unwrap().to_vec_f32().unwrap();
        let mut unsorted = Vec::new();
        for t in 0..l {
            let xt = ops::slice(&x, &[0, t, 0], &[1, t + 1, d]).unwrap();
            let it = ops::slice(&inds, &[0, t, 0], &[1, t + 1, k]).unwrap();
            unsorted.extend(sw.forward(&xt, &it).unwrap().to_vec_f32().unwrap());
        }
        let diff = sorted.iter().zip(&unsorted).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        let scale = unsorted.iter().map(|a| a.abs()).fold(0.0f32, f32::max);
        assert_eq!(sorted.len(), (l * k * d) as usize);
        // The sorted (`gather_qmm_rhs`) kernel accumulates differently: ~7e-4 relative per
        // projection in mlx 0.32.5 Python too, so three chained projections stay under 5e-3.
        assert!(diff / scale < 5e-3, "sorted vs unsorted SwitchGLU differ by {diff} (max |y| {scale})");
    }
}

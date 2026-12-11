//! KV caches — port of mlx-swift-lm 3.31.4 `MLXLMCommon/KVCache.swift`: `KVCacheSimple`
//! (`:372-516`), `QuantizedKVCache` (`:821-1110`), `trimPromptCache` (`:1862-1876`),
//! `quantizedScaledDotProductAttention` (`:1884-1978`), `maybeQuantizeKVCache` (`:2001-2068`).
use ember_mlx::fast::MaskMode;
use ember_mlx::{Array, Dtype, Result, ops};

const AFFINE: &str = "affine";

/// `KVCacheSimple`: preallocates in steps of 256 along the sequence axis.
#[derive(Debug, Default)]
pub struct KVCacheSimple {
    keys: Option<Array>,
    values: Option<Array>,
    pub offset: i32,
}

impl KVCacheSimple {
    pub const STEP: i32 = 256;

    pub fn new() -> Self {
        Self::default()
    }

    /// `update(keys:values:)` → (keys[..offset], values[..offset]).
    pub fn update(&mut self, keys: &Array, values: &Array) -> Result<(Array, Array)> {
        let previous = self.offset;
        let ks = keys.shape(); // [B, H, L, D]
        let (b, h, l, kd) = (ks[0], ks[1], ks[2], ks[3]);
        let vd = values.dim(3);
        let reset = match &self.keys {
            Some(k) => previous + l > k.dim(2),
            None => true,
        };
        if reset {
            let n_steps = (Self::STEP + l - 1) / Self::STEP;
            let new_k = ops::zeros(&[b, h, n_steps * Self::STEP, kd], keys.dtype())?;
            let new_v = ops::zeros(&[b, h, n_steps * Self::STEP, vd], values.dtype())?;
            match (self.keys.take(), self.values.take()) {
                (Some(mut ck), Some(mut cv)) => {
                    if previous % Self::STEP != 0 {
                        ck = ellipsis_prefix(&ck, previous)?;
                        cv = ellipsis_prefix(&cv, previous)?;
                    }
                    self.keys = Some(ops::concatenate(&[&ck, &new_k], 2)?);
                    self.values = Some(ops::concatenate(&[&cv, &new_v], 2)?);
                }
                _ => {
                    self.keys = Some(new_k);
                    self.values = Some(new_v);
                }
            }
        }
        self.offset += l;
        let o = self.offset;
        let nk = ops::slice_update(self.keys.as_ref().unwrap(), keys, &[0, 0, previous, 0], &[b, h, o, kd])?;
        let nv = ops::slice_update(self.values.as_ref().unwrap(), values, &[0, 0, previous, 0], &[b, h, o, vd])?;
        let rk = ellipsis_prefix(&nk, o)?;
        let rv = ellipsis_prefix(&nv, o)?;
        self.keys = Some(nk);
        self.values = Some(nv);
        Ok((rk, rv))
    }

    /// `innerState()` (what `eval(cache)` / `asyncEval(cache)` evaluate).
    pub fn inner_state(&self) -> Vec<&Array> {
        self.keys.iter().chain(self.values.iter()).collect()
    }

    /// `trim(_:)`.
    pub fn trim(&mut self, n: i32) -> i32 {
        let trimmed = self.offset.min(n);
        self.offset -= trimmed;
        trimmed
    }

    /// `toQuantized(groupSize:bits:)`.
    pub fn to_quantized(&self, group_size: i32, bits: i32) -> Result<QuantizedKVCache> {
        if let (Some(keys), Some(values)) = (&self.keys, &self.values) {
            let ck = ellipsis_prefix(keys, self.offset)?;
            let cv = ellipsis_prefix(values, self.offset)?;
            let gs = resolved_kv_quantization_group_size(group_size, ck.dim(3), cv.dim(3)).ok_or_else(|| {
                ember_mlx::Error(format!(
                    "KV cache quantization requires head dimensions divisible by one of the supported group sizes (32, 64, 128). Requested group size: {group_size}. Key head dim: {}. Value head dim: {}.",
                    ck.dim(3),
                    cv.dim(3)
                ))
            })?;
            let mut q = QuantizedKVCache::new(gs, bits);
            q.offset = self.offset;
            let (kw, ks, kb) = ops::quantize(&ck, gs, bits, AFFINE)?;
            let (vw, vs, vb) = ops::quantize(&cv, gs, bits, AFFINE)?;
            q.keys = Some((kw, ks, kb));
            q.values = Some((vw, vs, vb));
            return Ok(q);
        }
        let mut q = QuantizedKVCache::new(group_size, bits);
        q.offset = self.offset;
        Ok(q)
    }
}

/// `a[.ellipsis, ..<n, 0...]` on a 4-D [B, H, T, D] array.
fn ellipsis_prefix(a: &Array, n: i32) -> Result<Array> {
    let s = a.shape();
    let mut stop = s.clone();
    let ax = s.len() - 2;
    stop[ax] = n;
    ops::slice(a, &vec![0; s.len()], &stop)
}

fn resolved_kv_quantization_group_size(requested: i32, key_head_dim: i32, value_head_dim: i32) -> Option<i32> {
    let requested = requested.max(1);
    [32, 64, 128]
        .into_iter()
        .filter(|g| key_head_dim % g == 0 && value_head_dim % g == 0)
        .min_by(|&l, &r| {
            let (ld, rd) = ((l - requested).abs(), (r - requested).abs());
            if ld == rd { l.cmp(&r) } else { ld.cmp(&rd) }
        })
}

type QTuple = (Array, Array, Option<Array>);

fn map_tuple(t: &QTuple, f: impl Fn(&Array) -> Result<Array>) -> Result<QTuple> {
    Ok((f(&t.0)?, f(&t.1)?, t.2.as_ref().map(&f).transpose()?))
}

/// `QuantizedKVCache` (affine, default 8 bits / group 64, step 256).
#[derive(Debug)]
pub struct QuantizedKVCache {
    keys: Option<QTuple>,
    values: Option<QTuple>,
    pub offset: i32,
    pub group_size: i32,
    pub bits: i32,
}

impl QuantizedKVCache {
    pub const STEP: i32 = 256;

    pub fn new(group_size: i32, bits: i32) -> Self {
        QuantizedKVCache { keys: None, values: None, offset: 0, group_size, bits }
    }

    pub fn inner_state(&self) -> Vec<&Array> {
        let mut v = Vec::new();
        for t in [&self.keys, &self.values].into_iter().flatten() {
            v.push(&t.0);
            v.push(&t.1);
            if let Some(b) = &t.2 {
                v.push(b);
            }
        }
        v
    }

    fn init_quant(&self, dim: i32, shape: &[i32], dtype: Dtype) -> Result<QTuple> {
        let mut full = shape.to_vec();
        full.push(dim);
        let temp = ops::zeros(&full, dtype)?;
        ops::quantize(&temp, self.group_size, self.bits, AFFINE)
    }

    fn expand_quant(t: &QTuple, new_shape: &[i32]) -> Result<QTuple> {
        map_tuple(t, |a| {
            let mut s = new_shape.to_vec();
            s.push(a.dim(-1));
            let z = ops::zeros(&s, a.dtype())?;
            ops::concatenate(&[a, &z], -2)
        })
    }

    /// `updateQuantized(keys:values:)` → quantized (keys, values) up to `offset`.
    pub fn update_quantized(&mut self, keys: &Array, values: &Array) -> Result<(QTuple, QTuple)> {
        let ks = keys.shape();
        let (b, n_kv_heads, num_steps, k_head_dim) = (ks[0], ks[1], ks[2], ks[3]);
        let v_head_dim = values.dim(3);
        let prev = self.offset;
        let effective = resolved_kv_quantization_group_size(self.group_size, k_head_dim, v_head_dim);
        if let Some(e) = effective
            && e != self.group_size
            && self.keys.is_none()
            && self.values.is_none()
            && self.offset == 0
        {
            self.group_size = e;
        }
        if effective.is_none() {
            return Err(ember_mlx::Error(format!(
                "KV cache quantization requires head dimensions divisible by one of the supported group sizes (32, 64, 128). Requested group size: {}. Key head dim: {k_head_dim}. Value head dim: {v_head_dim}.",
                self.group_size
            )));
        }
        let need_expand = match &self.keys {
            None => true,
            Some(k) => prev + num_steps > k.0.dim(-2),
        };
        if need_expand {
            let new_steps = ((Self::STEP + num_steps - 1) / Self::STEP) * Self::STEP;
            let shape = [b, n_kv_heads, new_steps];
            if let (Some(ek), Some(ev)) = (self.keys.take(), self.values.take()) {
                let (ek, ev) = if prev % Self::STEP != 0 {
                    let trim = |a: &Array| ellipsis_prefix(a, prev);
                    (map_tuple(&ek, trim)?, map_tuple(&ev, trim)?)
                } else {
                    (ek, ev)
                };
                self.keys = Some(Self::expand_quant(&ek, &shape)?);
                self.values = Some(Self::expand_quant(&ev, &shape)?);
            } else {
                self.keys = Some(self.init_quant(k_head_dim, &shape, keys.dtype())?);
                self.values = Some(self.init_quant(v_head_dim, &shape, keys.dtype())?);
            }
        }
        self.offset += num_steps;
        let o = self.offset;
        let qk = ops::quantize(keys, self.group_size, self.bits, AFFINE)?;
        let qv = ops::quantize(values, self.group_size, self.bits, AFFINE)?;
        let put = |dst: &Array, src: &Array| -> Result<Array> {
            let s = dst.shape();
            let mut start = vec![0; s.len()];
            let mut stop = s.clone();
            let ax = s.len() - 2;
            start[ax] = prev;
            stop[ax] = o;
            ops::slice_update(dst, src, &start, &stop)
        };
        let ck = self.keys.take().unwrap();
        let cv = self.values.take().unwrap();
        let nk = (
            put(&ck.0, &qk.0)?,
            put(&ck.1, &qk.1)?,
            match (&ck.2, &qk.2) {
                (Some(d), Some(s)) => Some(put(d, s)?),
                (d, _) => d.clone(),
            },
        );
        let nv = (
            put(&cv.0, &qv.0)?,
            put(&cv.1, &qv.1)?,
            match (&cv.2, &qv.2) {
                (Some(d), Some(s)) => Some(put(d, s)?),
                (d, _) => d.clone(),
            },
        );
        let tk = map_tuple(&nk, |a| ellipsis_prefix(a, o))?;
        let tv = map_tuple(&nv, |a| ellipsis_prefix(a, o))?;
        self.keys = Some(nk);
        self.values = Some(nv);
        Ok((tk, tv))
    }

    pub fn trim(&mut self, n: i32) -> i32 {
        let trimmed = self.offset.min(n);
        self.offset -= trimmed;
        trimmed
    }
}

/// mlx-lm `ArraysCache(size=2)` of a Gated DeltaNet layer: `[conv_state, ssm_state]`, plus the
/// token count (`advance`). Recurrent state cannot be rewound, so it is not trimmable.
#[derive(Debug, Default)]
pub struct ArraysCache {
    /// Last `kernel - 1` conv inputs `[B, K-1, conv_dim]`.
    pub conv_state: Option<Array>,
    /// Recurrent state `[B, Hv, Dv, Dk]` (float32).
    pub ssm_state: Option<Array>,
    pub offset: i32,
}

impl ArraysCache {
    pub fn inner_state(&self) -> Vec<&Array> {
        self.conv_state.iter().chain(self.ssm_state.iter()).collect()
    }
}

/// One layer's cache.
#[derive(Debug)]
pub enum KVCache {
    Simple(KVCacheSimple),
    Quantized(QuantizedKVCache),
    /// Multi-head latent attention (DeepSeek-V3): `KVCacheSimple` holding the compressed latent
    /// (`[B, 1, T, kv_lora_rank]`) as keys and the rotary key part (`[B, 1, T, rope_dim]`) as
    /// values. Never KV-quantized (mlx-lm's MLA reads it directly; it is already ~5× smaller).
    Latent(KVCacheSimple),
    /// Linear-attention (Gated DeltaNet) state.
    Arrays(ArraysCache),
}

impl KVCache {
    pub fn offset(&self) -> i32 {
        match self {
            KVCache::Simple(c) | KVCache::Latent(c) => c.offset,
            KVCache::Quantized(c) => c.offset,
            KVCache::Arrays(c) => c.offset,
        }
    }

    pub fn inner_state(&self) -> Vec<&Array> {
        match self {
            KVCache::Simple(c) | KVCache::Latent(c) => c.inner_state(),
            KVCache::Quantized(c) => c.inner_state(),
            KVCache::Arrays(c) => c.inner_state(),
        }
    }

    /// `isTrimmable`: attention caches yes, recurrent state no.
    pub fn is_trimmable(&self) -> bool {
        !matches!(self, KVCache::Arrays(_))
    }

    pub fn trim(&mut self, n: i32) -> i32 {
        match self {
            KVCache::Simple(c) | KVCache::Latent(c) => c.trim(n),
            KVCache::Quantized(c) => c.trim(n),
            KVCache::Arrays(_) => 0,
        }
    }

    /// `BaseKVCache.makeMask(n:windowSize: nil, returnArray: false)`.
    pub fn make_mask(&self, n: i32) -> MaskMode {
        if n == 1 { MaskMode::None } else { MaskMode::Causal }
    }

    /// `attentionWithCacheUpdate(queries:keys:values:cache:scale:mask:)`.
    pub fn attention(&mut self, queries: &Array, keys: &Array, values: &Array, scale: f32, mask: &MaskMode) -> Result<Array> {
        match self {
            KVCache::Quantized(c) => {
                let (qk, qv) = c.update_quantized(keys, values)?;
                quantized_scaled_dot_product_attention(queries, &qk, &qv, scale, mask, c.group_size, c.bits)
            }
            KVCache::Simple(c) => {
                let (k, v) = c.update(keys, values)?;
                ember_mlx::fast::scaled_dot_product_attention(queries, &k, &v, scale, mask)
            }
            KVCache::Latent(_) | KVCache::Arrays(_) => {
                Err(ember_mlx::Error("attention() called on a latent/recurrent cache layer".into()))
            }
        }
    }
}

/// `quantizedScaledDotProductAttention` (affine). Masked scores are replaced with
/// `Float.leastNormalMagnitude` (a tiny *positive* float, not -inf) exactly like mlx-swift-lm.
pub fn quantized_scaled_dot_product_attention(
    queries: &Array,
    quantized_keys: &QTuple,
    quantized_values: &QTuple,
    scale: f32,
    mask: &MaskMode,
    group_size: i32,
    bits: i32,
) -> Result<Array> {
    let qs = queries.shape();
    let (b, n_q_heads, l, d) = (qs[0], qs[1], qs[2], qs[3]);
    let n_kv_heads = quantized_keys.0.dim(-3);
    let n_repeats = n_q_heads / n_kv_heads;

    let mut scaled = ops::multiply(queries, &Array::scalar_f32_as(scale, queries.dtype())?)?;
    let (mut qk, mut qv) = (quantized_keys.clone(), quantized_values.clone());
    if n_repeats > 1 {
        scaled = ops::reshape(&scaled, &[b, n_kv_heads, n_repeats, l, d])?;
        let ex = |a: &Array| ops::expand_dims(a, -3);
        qk = map_tuple(&qk, ex)?;
        qv = map_tuple(&qv, ex)?;
    }
    let mut scores = ops::quantized_matmul(&scaled, &qk.0, &qk.1, qk.2.as_ref(), true, group_size, bits, AFFINE)?;
    let least_normal = Array::scalar_f32(f32::MIN_POSITIVE);
    match mask {
        MaskMode::Causal => {
            let (q_l, k_l) = (scores.dim(-2), scores.dim(-1));
            let q_idx = ops::add(&ops::arange_i32(0, q_l)?, &Array::scalar_i32(k_l - q_l))?;
            let k_idx = ops::arange_i32(0, k_l)?;
            let causal = ops::greater_equal(&ops::expand_dims(&q_idx, -1)?, &ops::expand_dims(&k_idx, -2)?)?;
            scores = ops::where_(&causal, &scores, &least_normal)?;
        }
        MaskMode::Array(m) => {
            scores = if m.dtype() == Dtype::Bool {
                ops::where_(m, &scores, &least_normal)?
            } else {
                ops::add(&scores, m)?
            };
        }
        MaskMode::None => {}
    }
    let weights = ops::softmax_axis(&scores, -1, false)?;
    let mut out = ops::quantized_matmul(&weights, &qv.0, &qv.1, qv.2.as_ref(), false, group_size, bits, AFFINE)?;
    if n_repeats > 1 {
        out = ops::reshape(&out, &[b, n_q_heads, l, d])?;
    }
    Ok(out)
}

/// Per-layer caches of one model (`[KVCache]`), retained across calls by LiveLLM.
#[derive(Debug, Default)]
pub struct PromptCache {
    pub layers: Vec<KVCache>,
}

impl PromptCache {
    /// `model.newCache(parameters:)` without `maxKVSize`: one `KVCacheSimple` per layer.
    pub fn new(num_layers: usize) -> PromptCache {
        PromptCache { layers: (0..num_layers).map(|_| KVCache::Simple(KVCacheSimple::new())).collect() }
    }

    /// `cache[0].offset`.
    pub fn offset(&self) -> usize {
        self.layers.first().map(|c| c.offset().max(0) as usize).unwrap_or(0)
    }

    /// `canTrimPromptCache`: every layer trimmable (false for recurrent models like Qwen3.5,
    /// so LiveLLM re-prefills instead of rewinding).
    pub fn is_trimmable(&self) -> bool {
        self.layers.iter().all(KVCache::is_trimmable)
    }

    pub fn inner_state(&self) -> Vec<&Array> {
        self.layers.iter().flat_map(|c| c.inner_state()).collect()
    }
}

/// `trimPromptCache(_:numTokens:)` → tokens actually trimmed (from the first layer).
pub fn trim_prompt_cache(cache: &mut PromptCache, num_tokens: usize) -> usize {
    if !cache.is_trimmable() || cache.layers.is_empty() {
        return 0;
    }
    let n = num_tokens.min(i32::MAX as usize) as i32;
    for c in cache.layers.iter_mut().skip(1) {
        c.trim(n);
    }
    cache.layers[0].trim(n) as usize
}

/// `maybeQuantizeKVCache(cache:kvBits:kvGroupSize:quantizedKVStart:)` (no kvScheme).
pub fn maybe_quantize_kv_cache(
    cache: &mut PromptCache,
    kv_bits: Option<i32>,
    kv_group_size: i32,
    quantized_kv_start: i32,
) -> Result<()> {
    let Some(bits) = kv_bits else { return Ok(()) };
    let quantizable = |c: &KVCache| matches!(c, KVCache::Simple(s) if s.offset > quantized_kv_start);
    if !cache.layers.iter().any(quantizable) {
        return Ok(());
    }
    for c in cache.layers.iter_mut() {
        if let KVCache::Simple(s) = c {
            let compatible = match (&s.keys, &s.values) {
                (Some(k), Some(v)) => resolved_kv_quantization_group_size(kv_group_size, k.dim(3), v.dim(3)).is_some(),
                _ => true,
            };
            if compatible {
                *c = KVCache::Quantized(s.to_quantized(kv_group_size, bits)?);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_size_resolution_matches_swift() {
        assert_eq!(resolved_kv_quantization_group_size(64, 128, 128), Some(64));
        assert_eq!(resolved_kv_quantization_group_size(64, 96, 96), Some(32));
        assert_eq!(resolved_kv_quantization_group_size(48, 128, 128), Some(32));
        assert_eq!(resolved_kv_quantization_group_size(64, 80, 80), None);
        assert_eq!(resolved_kv_quantization_group_size(64, 100, 100), None);
    }
}

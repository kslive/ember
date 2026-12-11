//! `MLXFast` kernels.
use crate::{Array, Result, gpu, op, sys};

/// `MLXFast.rmsNorm(x, weight:, eps:)`.
pub fn rms_norm(x: &Array, weight: &Array, eps: f32) -> Result<Array> {
    op!(mlx_fast_rms_norm(x.as_raw(), weight.as_raw(), eps, gpu()))
}

/// `MLXFast.RoPE(x, dimensions:, traditional:, base:, scale:, offset:)` (no custom freqs).
pub fn rope(x: &Array, dims: i32, traditional: bool, base: Option<f32>, scale: f32, offset: i32) -> Result<Array> {
    let base = sys::mlx_optional_float { value: base.unwrap_or(0.0), has_value: base.is_some() };
    op!(mlx_fast_rope(x.as_raw(), dims, traditional, base, scale, offset, Array::null_raw(), gpu()))
}

/// Attention mask mode (`MLXFast.ScaledDotProductAttentionMaskMode`).
#[derive(Clone, Debug)]
pub enum MaskMode {
    None,
    Causal,
    Array(Array),
}

/// `MLXFast.scaledDotProductAttention(queries:keys:values:scale:mask:)` (no sinks).
pub fn scaled_dot_product_attention(q: &Array, k: &Array, v: &Array, scale: f32, mask: &MaskMode) -> Result<Array> {
    let (mode, arr) = match mask {
        MaskMode::None => (c"", Array::null_raw()),
        MaskMode::Causal => (c"causal", Array::null_raw()),
        MaskMode::Array(a) => (c"", a.as_raw()),
    };
    op!(mlx_fast_scaled_dot_product_attention(
        q.as_raw(),
        k.as_raw(),
        v.as_raw(),
        scale,
        mode.as_ptr(),
        arr,
        Array::null_raw(),
        gpu()
    ))
}

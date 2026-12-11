//! `MLXFast` kernels.
use crate::{Array, Result, gpu, op, sys};

/// `MLXFast.rmsNorm(x, weight:, eps:)`.
pub fn rms_norm(x: &Array, weight: &Array, eps: f32) -> Result<Array> {
    op!(mlx_fast_rms_norm(x.as_raw(), weight.as_raw(), eps, gpu()))
}

/// `MLXFast.rmsNorm(x, weight: nil, eps:)`.
pub fn rms_norm_no_weight(x: &Array, eps: f32) -> Result<Array> {
    op!(mlx_fast_rms_norm(x.as_raw(), Array::null_raw(), eps, gpu()))
}

/// `MLXFast.RoPE(x, dimensions:, traditional:, base:, scale:, offset:)` (no custom freqs).
pub fn rope(x: &Array, dims: i32, traditional: bool, base: Option<f32>, scale: f32, offset: i32) -> Result<Array> {
    let base = sys::mlx_optional_float { value: base.unwrap_or(0.0), has_value: base.is_some() };
    op!(mlx_fast_rope(x.as_raw(), dims, traditional, base, scale, offset, Array::null_raw(), gpu()))
}

/// `MLXFast.RoPE(x, dimensions:, traditional:, base: nil, scale:, offset:, freqs:)` (YaRN etc.).
pub fn rope_with_freqs(x: &Array, dims: i32, traditional: bool, scale: f32, offset: i32, freqs: &Array) -> Result<Array> {
    let base = sys::mlx_optional_float { value: 0.0, has_value: false };
    op!(mlx_fast_rope(x.as_raw(), dims, traditional, base, scale, offset, freqs.as_raw(), gpu()))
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

/// Template argument of a custom Metal kernel.
#[derive(Clone, Copy, Debug)]
pub enum TemplateArg {
    Dtype(crate::Dtype),
    Int(i32),
    Bool(bool),
}

/// `MLXFast.metalKernel(name:inputNames:outputNames:source:)` (row-contiguous inputs, no
/// atomic outputs). An immutable kernel description; MLX compiles it once per template
/// instantiation.
pub struct MetalKernel(sys::mlx_fast_metal_kernel);

// The kernel object is immutable after creation; MLX synchronizes its library cache.
unsafe impl Send for MetalKernel {}
unsafe impl Sync for MetalKernel {}

impl Drop for MetalKernel {
    fn drop(&mut self) {
        unsafe { sys::mlx_fast_metal_kernel_free(self.0) };
    }
}

impl MetalKernel {
    pub fn new(name: &str, input_names: &[&str], output_names: &[&str], source: &str) -> MetalKernel {
        let cstrs = |names: &[&str]| names.iter().map(|n| std::ffi::CString::new(*n).unwrap()).collect::<Vec<_>>();
        let (ins, outs) = (cstrs(input_names), cstrs(output_names));
        let ptrs = |v: &[std::ffi::CString]| v.iter().map(|c| c.as_ptr()).collect::<Vec<_>>();
        let (in_p, out_p) = (ptrs(&ins), ptrs(&outs));
        let name = std::ffi::CString::new(name).unwrap();
        let source = std::ffi::CString::new(source).unwrap();
        unsafe {
            let vin = sys::mlx_vector_string_new_data(in_p.as_ptr() as *mut _, in_p.len());
            let vout = sys::mlx_vector_string_new_data(out_p.as_ptr() as *mut _, out_p.len());
            let k = sys::mlx_fast_metal_kernel_new(name.as_ptr(), vin, vout, source.as_ptr(), c"".as_ptr(), true, false);
            sys::mlx_vector_string_free(vin);
            sys::mlx_vector_string_free(vout);
            MetalKernel(k)
        }
    }

    /// `kernel(inputs, template:, grid:, threadGroup:, outputShapes:, outputDTypes:)`.
    pub fn apply(
        &self,
        inputs: &[&Array],
        template: &[(&str, TemplateArg)],
        grid: (i32, i32, i32),
        thread_group: (i32, i32, i32),
        outputs: &[(&[i32], crate::Dtype)],
    ) -> Result<Vec<Array>> {
        crate::ready()?;
        unsafe {
            let cfg = sys::mlx_fast_metal_kernel_config_new();
            let names: Vec<std::ffi::CString> = template.iter().map(|(n, _)| std::ffi::CString::new(*n).unwrap()).collect();
            for ((_, arg), name) in template.iter().zip(&names) {
                match *arg {
                    TemplateArg::Dtype(d) => sys::mlx_fast_metal_kernel_config_add_template_arg_dtype(cfg, name.as_ptr(), d.to_raw()),
                    TemplateArg::Int(i) => sys::mlx_fast_metal_kernel_config_add_template_arg_int(cfg, name.as_ptr(), i),
                    TemplateArg::Bool(b) => sys::mlx_fast_metal_kernel_config_add_template_arg_bool(cfg, name.as_ptr(), b),
                };
            }
            sys::mlx_fast_metal_kernel_config_set_grid(cfg, grid.0, grid.1, grid.2);
            sys::mlx_fast_metal_kernel_config_set_thread_group(cfg, thread_group.0, thread_group.1, thread_group.2);
            for (shape, dtype) in outputs {
                sys::mlx_fast_metal_kernel_config_add_output_arg(cfg, shape.as_ptr(), shape.len(), dtype.to_raw());
            }
            let raw: Vec<sys::mlx_array> = inputs.iter().map(|a| a.as_raw()).collect();
            let vin = sys::mlx_vector_array_new_data(raw.as_ptr(), raw.len());
            let mut res = sys::mlx_vector_array_new();
            let rc = sys::mlx_fast_metal_kernel_apply(&mut res, self.0, vin, cfg, gpu());
            let out = crate::check(rc, "mlx_fast_metal_kernel_apply").map(|_| crate::ops::vector_to_vec(res));
            sys::mlx_vector_array_free(res);
            sys::mlx_vector_array_free(vin);
            sys::mlx_fast_metal_kernel_config_free(cfg);
            out
        }
    }
}

//! Array operations (each mirrors the mlx-swift wrapper's mlx-c call and default arguments).
use crate::{Array, Dtype, Result, gpu, op, sys};
use std::ffi::CString;

fn vec_of(arrays: &[&Array]) -> sys::mlx_vector_array {
    let raw: Vec<sys::mlx_array> = arrays.iter().map(|a| a.as_raw()).collect();
    unsafe { sys::mlx_vector_array_new_data(raw.as_ptr(), raw.len()) }
}

pub(crate) fn opt_int(v: Option<i32>) -> sys::mlx_optional_int {
    sys::mlx_optional_int { value: v.unwrap_or(0), has_value: v.is_some() }
}

pub fn reshape(a: &Array, shape: &[i32]) -> Result<Array> {
    op!(mlx_reshape(a.as_raw(), shape.as_ptr(), shape.len(), gpu()))
}

pub fn transpose(a: &Array, axes: &[i32]) -> Result<Array> {
    op!(mlx_transpose_axes(a.as_raw(), axes.as_ptr(), axes.len(), gpu()))
}

pub fn flatten(a: &Array) -> Result<Array> {
    op!(mlx_flatten(a.as_raw(), 0, -1, gpu()))
}

pub fn expand_dims(a: &Array, axis: i32) -> Result<Array> {
    op!(mlx_expand_dims(a.as_raw(), axis, gpu()))
}

pub fn contiguous(a: &Array) -> Result<Array> {
    op!(mlx_contiguous(a.as_raw(), false, gpu()))
}

pub fn astype(a: &Array, dtype: Dtype) -> Result<Array> {
    op!(mlx_astype(a.as_raw(), dtype.to_raw(), gpu()))
}

pub fn add(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_add(a.as_raw(), b.as_raw(), gpu()))
}

pub fn subtract(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_subtract(a.as_raw(), b.as_raw(), gpu()))
}

pub fn multiply(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_multiply(a.as_raw(), b.as_raw(), gpu()))
}

pub fn divide(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_divide(a.as_raw(), b.as_raw(), gpu()))
}

pub fn negative(a: &Array) -> Result<Array> {
    op!(mlx_negative(a.as_raw(), gpu()))
}

pub fn exp(a: &Array) -> Result<Array> {
    op!(mlx_exp(a.as_raw(), gpu()))
}

pub fn matmul(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_matmul(a.as_raw(), b.as_raw(), gpu()))
}

pub fn log(a: &Array) -> Result<Array> {
    op!(mlx_log(a.as_raw(), gpu()))
}

pub fn sigmoid(a: &Array) -> Result<Array> {
    op!(mlx_sigmoid(a.as_raw(), gpu()))
}

pub fn equal(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_equal(a.as_raw(), b.as_raw(), gpu()))
}

pub fn less(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_less(a.as_raw(), b.as_raw(), gpu()))
}

pub fn greater(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_greater(a.as_raw(), b.as_raw(), gpu()))
}

pub fn greater_equal(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_greater_equal(a.as_raw(), b.as_raw(), gpu()))
}

/// `MLX.where(condition, x, y)`.
pub fn where_(cond: &Array, x: &Array, y: &Array) -> Result<Array> {
    op!(mlx_where(cond.as_raw(), x.as_raw(), y.as_raw(), gpu()))
}

/// `a[start..<stop]` per axis (stride 1).
pub fn slice(a: &Array, start: &[i32], stop: &[i32]) -> Result<Array> {
    let strides = vec![1i32; start.len()];
    op!(mlx_slice(
        a.as_raw(),
        start.as_ptr(),
        start.len(),
        stop.as_ptr(),
        stop.len(),
        strides.as_ptr(),
        strides.len(),
        gpu()
    ))
}

/// `src[start..<stop] = update` (functional; returns the updated array).
pub fn slice_update(src: &Array, update: &Array, start: &[i32], stop: &[i32]) -> Result<Array> {
    let strides = vec![1i32; start.len()];
    op!(mlx_slice_update(
        src.as_raw(),
        update.as_raw(),
        start.as_ptr(),
        start.len(),
        stop.as_ptr(),
        stop.len(),
        strides.as_ptr(),
        strides.len(),
        gpu()
    ))
}

pub fn concatenate(arrays: &[&Array], axis: i32) -> Result<Array> {
    let v = vec_of(arrays);
    let r = op!(mlx_concatenate_axis(v, axis, gpu()));
    unsafe { sys::mlx_vector_array_free(v) };
    r
}

pub fn zeros(shape: &[i32], dtype: Dtype) -> Result<Array> {
    op!(mlx_zeros(shape.as_ptr(), shape.len(), dtype.to_raw(), gpu()))
}

/// `MLXArray(start ..< stop)` / `MLXArray.arange` (int32).
pub fn arange_i32(start: i32, stop: i32) -> Result<Array> {
    op!(mlx_arange(start as f64, stop as f64, 1.0, Dtype::Int32.to_raw(), gpu()))
}

pub fn take_axis(a: &Array, indices: &Array, axis: i32) -> Result<Array> {
    op!(mlx_take_axis(a.as_raw(), indices.as_raw(), axis, gpu()))
}

/// `takeAlong(a, indices, axis:)`.
pub fn take_along_axis(a: &Array, indices: &Array, axis: i32) -> Result<Array> {
    op!(mlx_take_along_axis(a.as_raw(), indices.as_raw(), axis, gpu()))
}

/// `putAlong(a, indices, values:, axis:)`.
pub fn put_along_axis(a: &Array, indices: &Array, values: &Array, axis: i32) -> Result<Array> {
    op!(mlx_put_along_axis(a.as_raw(), indices.as_raw(), values.as_raw(), axis, gpu()))
}

/// `argSort(a, axis:)`.
pub fn argsort_axis(a: &Array, axis: i32) -> Result<Array> {
    op!(mlx_argsort_axis(a.as_raw(), axis, gpu()))
}

/// `argPartition(a, kth:, axis:)`.
pub fn argpartition_axis(a: &Array, kth: i32, axis: i32) -> Result<Array> {
    op!(mlx_argpartition_axis(a.as_raw(), kth, axis, gpu()))
}

/// `cumsum(a, axis:, reverse: false, inclusive: true)` with explicit flags.
pub fn cumsum(a: &Array, axis: i32, reverse: bool, inclusive: bool) -> Result<Array> {
    op!(mlx_cumsum(a.as_raw(), axis, reverse, inclusive, gpu()))
}

pub fn logsumexp_axis(a: &Array, axis: i32, keepdims: bool) -> Result<Array> {
    op!(mlx_logsumexp_axis(a.as_raw(), axis, keepdims, gpu()))
}

/// MLXNN `logSoftmax(x, axis:)` = `x - logSumExp(x, axis:, keepDims: true)`.
pub fn log_softmax(a: &Array, axis: i32) -> Result<Array> {
    subtract(a, &logsumexp_axis(a, axis, true)?)
}

/// `softmax(a, axis:, precise: false)`.
pub fn softmax_axis(a: &Array, axis: i32, precise: bool) -> Result<Array> {
    op!(mlx_softmax_axis(a.as_raw(), axis, precise, gpu()))
}

pub fn max_axis(a: &Array, axis: i32, keepdims: bool) -> Result<Array> {
    op!(mlx_max_axis(a.as_raw(), axis, keepdims, gpu()))
}

pub fn argmax_axis(a: &Array, axis: i32, keepdims: bool) -> Result<Array> {
    op!(mlx_argmax_axis(a.as_raw(), axis, keepdims, gpu()))
}

/// `quantized(w, groupSize:, bits:, mode:)` → (wq, scales, biases?).
pub fn quantize(w: &Array, group_size: i32, bits: i32, mode: &str) -> Result<(Array, Array, Option<Array>)> {
    crate::ready()?;
    let mode = CString::new(mode).unwrap();
    let mut res = unsafe { sys::mlx_vector_array_new() };
    let rc = unsafe {
        sys::mlx_quantize(
            &mut res,
            w.as_raw(),
            opt_int(Some(group_size)),
            opt_int(Some(bits)),
            mode.as_ptr(),
            Array::null_raw(),
            gpu(),
        )
    };
    let out = crate::check(rc, "mlx_quantize").map(|_| {
        let n = unsafe { sys::mlx_vector_array_size(res) };
        let get = |i: usize| {
            let mut a = unsafe { sys::mlx_array_new() };
            unsafe { sys::mlx_vector_array_get(&mut a, res, i) };
            Array::from_raw(a)
        };
        (get(0), get(1), if n > 2 { Some(get(2)) } else { None })
    });
    unsafe { sys::mlx_vector_array_free(res) };
    out
}

/// `dequantized(w, scales:, biases:, groupSize:, bits:, mode:)` (no global scale, default dtype).
pub fn dequantize(
    w: &Array,
    scales: &Array,
    biases: Option<&Array>,
    group_size: i32,
    bits: i32,
    mode: &str,
) -> Result<Array> {
    let mode = CString::new(mode).unwrap();
    let nodt = sys::mlx_optional_dtype { value: Dtype::Float16.to_raw(), has_value: false };
    op!(mlx_dequantize(
        w.as_raw(),
        scales.as_raw(),
        biases.map(|b| b.as_raw()).unwrap_or(Array::null_raw()),
        opt_int(Some(group_size)),
        opt_int(Some(bits)),
        mode.as_ptr(),
        Array::null_raw(),
        nodt,
        gpu()
    ))
}

/// `quantizedMM(x, w, scales:, biases:, transpose:, groupSize:, bits:, mode:)`.
pub fn quantized_matmul(
    x: &Array,
    w: &Array,
    scales: &Array,
    biases: Option<&Array>,
    transpose: bool,
    group_size: i32,
    bits: i32,
    mode: &str,
) -> Result<Array> {
    let mode = CString::new(mode).unwrap();
    op!(mlx_quantized_matmul(
        x.as_raw(),
        w.as_raw(),
        scales.as_raw(),
        biases.map(|b| b.as_raw()).unwrap_or(Array::null_raw()),
        transpose,
        opt_int(Some(group_size)),
        opt_int(Some(bits)),
        mode.as_ptr(),
        gpu()
    ))
}

/// `MLXNN.silu`: `compile(shapeless: true) { x * sigmoid(x) }` (mlx-swift
/// `Source/MLXNN/Activations.swift:212-214`). The compiled (fused) kernel rounds differently from
/// two separate ops, so greedy parity with Ember requires going through `mlx_compile`.
pub fn silu(x: &Array) -> Result<Array> {
    crate::transforms::apply_compiled_unary(&SILU, silu_body, x)
}

static SILU: crate::transforms::CompiledFn = crate::transforms::CompiledFn::new();

fn silu_body(x: &Array) -> Result<Array> {
    multiply(x, &sigmoid(x)?)
}

// Ops used by the Qwen3.5 (Gated DeltaNet) and DeepSeek-V3 (MLA + MoE) models.

pub fn sqrt(a: &Array) -> Result<Array> {
    op!(mlx_sqrt(a.as_raw(), gpu()))
}

pub fn rsqrt(a: &Array) -> Result<Array> {
    op!(mlx_rsqrt(a.as_raw(), gpu()))
}

pub fn square(a: &Array) -> Result<Array> {
    op!(mlx_square(a.as_raw(), gpu()))
}

pub fn maximum(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_maximum(a.as_raw(), b.as_raw(), gpu()))
}

pub fn floor_divide(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_floor_divide(a.as_raw(), b.as_raw(), gpu()))
}

pub fn logaddexp(a: &Array, b: &Array) -> Result<Array> {
    op!(mlx_logaddexp(a.as_raw(), b.as_raw(), gpu()))
}

/// MLXNN `softplus(x)` = `logAddExp(x, 0)`.
pub fn softplus(a: &Array) -> Result<Array> {
    logaddexp(a, &Array::scalar_f32_as(0.0, a.dtype())?)
}

pub fn sum_axis(a: &Array, axis: i32, keepdims: bool) -> Result<Array> {
    op!(mlx_sum_axis(a.as_raw(), axis, keepdims, gpu()))
}

pub fn swapaxes(a: &Array, axis1: i32, axis2: i32) -> Result<Array> {
    op!(mlx_swapaxes(a.as_raw(), axis1, axis2, gpu()))
}

pub fn repeat_axis(a: &Array, repeats: i32, axis: i32) -> Result<Array> {
    op!(mlx_repeat_axis(a.as_raw(), repeats, axis, gpu()))
}

pub fn stack(arrays: &[&Array], axis: i32) -> Result<Array> {
    let v = vec_of(arrays);
    let r = op!(mlx_stack_axis(v, axis, gpu()));
    unsafe { sys::mlx_vector_array_free(v) };
    r
}

/// `split(a, indices:, axis:)` at the given split points.
pub fn split_sections(a: &Array, indices: &[i32], axis: i32) -> Result<Vec<Array>> {
    crate::ready()?;
    let mut res = unsafe { sys::mlx_vector_array_new() };
    let rc = unsafe { sys::mlx_split_sections(&mut res, a.as_raw(), indices.as_ptr(), indices.len(), axis, gpu()) };
    let out = crate::check(rc, "mlx_split_sections").map(|_| vector_to_vec(res));
    unsafe { sys::mlx_vector_array_free(res) };
    out
}

pub(crate) fn vector_to_vec(v: sys::mlx_vector_array) -> Vec<Array> {
    let n = unsafe { sys::mlx_vector_array_size(v) };
    (0..n)
        .map(|i| {
            let mut a = unsafe { sys::mlx_array_new() };
            unsafe { sys::mlx_vector_array_get(&mut a, v, i) };
            Array::from_raw(a)
        })
        .collect()
}

/// `conv1d(x [N, L, Cin], w [Cout, K, Cin/groups], stride:, padding:, dilation:, groups:)`.
pub fn conv1d(x: &Array, w: &Array, stride: i32, padding: i32, dilation: i32, groups: i32) -> Result<Array> {
    op!(mlx_conv1d(x.as_raw(), w.as_raw(), stride, padding, dilation, groups, gpu()))
}

/// `gatherQuantizedMM(x, w, scales:, biases:, lhsIndices:, rhsIndices:, transpose:, groupSize:,
/// bits:, mode:, sortedIndices:)` (MoE expert matmul).
#[allow(clippy::too_many_arguments)]
pub fn gather_qmm(
    x: &Array,
    w: &Array,
    scales: &Array,
    biases: Option<&Array>,
    lhs_indices: Option<&Array>,
    rhs_indices: Option<&Array>,
    transpose: bool,
    group_size: i32,
    bits: i32,
    mode: &str,
    sorted_indices: bool,
) -> Result<Array> {
    let mode = CString::new(mode).unwrap();
    op!(mlx_gather_qmm(
        x.as_raw(),
        w.as_raw(),
        scales.as_raw(),
        biases.map(|b| b.as_raw()).unwrap_or(Array::null_raw()),
        lhs_indices.map(|b| b.as_raw()).unwrap_or(Array::null_raw()),
        rhs_indices.map(|b| b.as_raw()).unwrap_or(Array::null_raw()),
        transpose,
        opt_int(Some(group_size)),
        opt_int(Some(bits)),
        mode.as_ptr(),
        sorted_indices,
        gpu()
    ))
}

/// `gatherMM(a, b, lhsIndices:, rhsIndices:, sortedIndices:)` (unquantized MoE experts).
pub fn gather_mm(a: &Array, b: &Array, lhs_indices: Option<&Array>, rhs_indices: Option<&Array>, sorted_indices: bool) -> Result<Array> {
    op!(mlx_gather_mm(
        a.as_raw(),
        b.as_raw(),
        lhs_indices.map(|b| b.as_raw()).unwrap_or(Array::null_raw()),
        rhs_indices.map(|b| b.as_raw()).unwrap_or(Array::null_raw()),
        sorted_indices,
        gpu()
    ))
}

//! Gated delta rule recurrence (Qwen3.5 / Qwen3-Next linear attention) — port of mlx-lm
//! `layers/recurrent.py` (`compute_g`, `normalize_qk`, `gated_delta_update`, ops fallback) and
//! `kernels/gated_delta.py` (the scalar-gate Metal kernel; same source as mlx-swift-lm
//! `MLXLMCommon/GatedDelta.swift`).
use ember_mlx::fast::{MetalKernel, TemplateArg};
use ember_mlx::{Array, Dtype, Result, fast, ops};
use std::sync::LazyLock;

/// `compute_g`: `exp(-exp(A_log.f32) * softplus(a + dt_bias))` (float32).
pub(crate) fn compute_g(a_log: &Array, a: &Array, dt_bias: &Array) -> Result<Array> {
    let decay_rate = ops::exp(&ops::astype(a_log, Dtype::Float32)?)?;
    let dt = ops::softplus(&ops::add(a, dt_bias)?)?;
    ops::exp(&ops::negative(&ops::multiply(&decay_rate, &dt)?)?)
}

/// `normalize_qk`: L2-normalise q/k and fold the `Dk^-0.5` readout scale into q. The reference
/// l2norm eps is added to `sum(x²)`; `rms_norm` adds it to `mean(x²)`, hence `eps * inv_scale²`.
pub(crate) fn normalize_qk(q: &Array, k: &Array, inv_scale: f32, eps: f32) -> Result<(Array, Array)> {
    let rms_eps = eps * inv_scale * inv_scale;
    let q = ops::multiply(&fast::rms_norm_no_weight(q, rms_eps)?, &Array::scalar_f32_as(inv_scale * inv_scale, q.dtype())?)?;
    let k = ops::multiply(&fast::rms_norm_no_weight(k, rms_eps)?, &Array::scalar_f32_as(inv_scale, k.dtype())?)?;
    Ok((q, k))
}

const KERNEL_SOURCE: &str = r#"
        auto n = thread_position_in_grid.z;
        auto b_idx = n / Hv;
        auto hv_idx = n % Hv;
        auto hk_idx = hv_idx / (Hv / Hk);
        constexpr int n_per_t = Dk / 32;

        // q, k: [B, T, Hk, Dk]
        auto q_ = q + b_idx * T * Hk * Dk + hk_idx * Dk;
        auto k_ = k + b_idx * T * Hk * Dk + hk_idx * Dk;

        // v, y: [B, T, Hv, Dv]
        auto v_ = v + b_idx * T * Hv * Dv + hv_idx * Dv;
        y += b_idx * T * Hv * Dv + hv_idx * Dv;

        auto dk_idx = thread_position_in_threadgroup.x;
        auto dv_idx = thread_position_in_grid.y;

        // state_in, state_out: [B, Hv, Dv, Dk]
        auto i_state = state_in + (n * Dv + dv_idx) * Dk;
        auto o_state = state_out + (n * Dv + dv_idx) * Dk;

        float state[n_per_t];
        for (int i = 0; i < n_per_t; ++i) {
          auto s_idx = n_per_t * dk_idx + i;
          state[i] = static_cast<float>(i_state[s_idx]);
        }

        // g: [B, T, Hv]
        auto g_ = g + b_idx * T * Hv;
        auto beta_ = beta + b_idx * T * Hv;

        for (int t = 0; t < T; ++t) {
          float kv_mem = 0.0f;
          for (int i = 0; i < n_per_t; ++i) {
            auto s_idx = n_per_t * dk_idx + i;
            state[i] = state[i] * g_[hv_idx];
            kv_mem += state[i] * k_[s_idx];
          }
          kv_mem = simd_sum(kv_mem);

          auto delta = (v_[dv_idx] - kv_mem) * beta_[hv_idx];

          float out = 0.0f;
          for (int i = 0; i < n_per_t; ++i) {
            auto s_idx = n_per_t * dk_idx + i;
            state[i] = state[i] + k_[s_idx] * delta;
            out += state[i] * q_[s_idx];
          }
          out = simd_sum(out);
          if (thread_index_in_simdgroup == 0) {
            y[dv_idx] = static_cast<InT>(out);
          }
          // Increment data pointers to next time step
          q_ += Hk * Dk;
          k_ += Hk * Dk;
          v_ += Hv * Dv;
          y += Hv * Dv;
          g_ += Hv;
          beta_ += Hv;
        }
        for (int i = 0; i < n_per_t; ++i) {
          auto s_idx = n_per_t * dk_idx + i;
          o_state[s_idx] = static_cast<StT>(state[i]);
        }
"#;

static KERNEL: LazyLock<MetalKernel> = LazyLock::new(|| {
    MetalKernel::new("gated_delta_step", &["q", "k", "v", "g", "beta", "state_in", "T"], &["y", "state_out"], KERNEL_SOURCE)
});

/// `gated_delta_kernel` (unmasked, scalar gate): q, k `[B, T, Hk, Dk]`, v `[B, T, Hv, Dv]`,
/// g, beta `[B, T, Hv]`, state `[B, Hv, Dv, Dk]` → (y `[B, T, Hv, Dv]`, state).
fn gated_delta_kernel(q: &Array, k: &Array, v: &Array, g: &Array, beta: &Array, state: &Array) -> Result<(Array, Array)> {
    let ks = k.shape();
    let (b, t, hk, dk) = (ks[0], ks[1], ks[2], ks[3]);
    let (hv, dv) = (v.dim(2), v.dim(3));
    let state_shape = state.shape();
    let mut out = KERNEL.apply(
        &[q, k, v, g, beta, state, &Array::scalar_i32(t)],
        &[
            ("InT", TemplateArg::Dtype(q.dtype())),
            ("StT", TemplateArg::Dtype(state.dtype())),
            ("Dk", TemplateArg::Int(dk)),
            ("Dv", TemplateArg::Int(dv)),
            ("Hk", TemplateArg::Int(hk)),
            ("Hv", TemplateArg::Int(hv)),
        ],
        (32, dv, b * hv),
        (32, 4, 1),
        &[(&[b, t, hv, dv], q.dtype()), (&state_shape, state.dtype())],
    )?;
    let state_out = out.pop().expect("two outputs");
    let y = out.pop().expect("two outputs");
    Ok((y, state_out))
}

/// `_gated_delta_step_ops` (one recurrent step; q, k `[B, H, Dk]`, v `[B, H, Dv]`, g, beta
/// `[B, H]`, state `[B, H, Dv, Dk]`).
fn step_ops(q: &Array, k: &Array, v: &Array, g: &Array, beta: &Array, state: &Array) -> Result<(Array, Array)> {
    let decay = ops::expand_dims(&ops::expand_dims(g, -1)?, -1)?;
    let state = ops::multiply(state, &decay)?;
    let k_e = ops::expand_dims(k, -2)?;
    let kv_mem = ops::sum_axis(&ops::multiply(&state, &k_e)?, -1, false)?;
    let delta = ops::multiply(&ops::subtract(v, &kv_mem)?, &ops::expand_dims(beta, -1)?)?;
    let state = ops::add(&state, &ops::multiply(&k_e, &ops::expand_dims(&delta, -1)?)?)?;
    let y = ops::sum_axis(&ops::multiply(&state, &ops::expand_dims(q, -2)?)?, -1, false)?;
    Ok((ops::astype(&y, q.dtype())?, state))
}

/// `gated_delta_ops`: the sequential reference (used when `Dk` is not a multiple of 32).
fn gated_delta_ops(q: &Array, k: &Array, v: &Array, g: &Array, beta: &Array, state: &Array) -> Result<(Array, Array)> {
    let qs = q.shape();
    let (b, t, hk, dk) = (qs[0], qs[1], qs[2], qs[3]);
    let (hv, dv) = (v.dim(2), v.dim(3));
    let (mut q, mut k) = (q.clone(), k.clone());
    if hv / hk > 1 {
        q = ops::repeat_axis(&q, hv / hk, -2)?;
        k = ops::repeat_axis(&k, hv / hk, -2)?;
    }
    let at = |a: &Array, i: i32| -> Result<Array> {
        let s = a.shape();
        let mut start = vec![0; s.len()];
        let mut stop = s.clone();
        start[1] = i;
        stop[1] = i + 1;
        let sl = ops::slice(a, &start, &stop)?;
        let mut ns = s.clone();
        ns.remove(1);
        ops::reshape(&sl, &ns)
    };
    let mut state = state.clone();
    let mut ys = Vec::with_capacity(t as usize);
    for i in 0..t {
        let (y, s) = step_ops(&at(&q, i)?, &at(&k, i)?, &at(v, i)?, &at(g, i)?, &at(beta, i)?, &state)?;
        ys.push(y);
        state = s;
    }
    let refs: Vec<&Array> = ys.iter().collect();
    let y = ops::stack(&refs, 1)?;
    debug_assert_eq!(y.shape(), vec![b, t, hv, dv]);
    let _ = dk;
    Ok((y, state))
}

/// `gated_delta_update(q, k, v, a, b, A_log, dt_bias, state)` (no mask). The caller has
/// already applied [`normalize_qk`]. Returns (y `[B, T, Hv, Dv]`, new float32 state).
#[allow(clippy::too_many_arguments)]
pub(crate) fn gated_delta_update(
    q: &Array,
    k: &Array,
    v: &Array,
    a: &Array,
    b: &Array,
    a_log: &Array,
    dt_bias: &Array,
    state: Option<&Array>,
) -> Result<(Array, Array)> {
    let beta = ops::sigmoid(b)?;
    let g = compute_g(a_log, a, dt_bias)?;
    let state = match state {
        Some(s) => s.clone(),
        None => {
            let (bs, dk) = (q.dim(0), q.dim(3));
            let (hv, dv) = (v.dim(2), v.dim(3));
            ops::zeros(&[bs, hv, dv, dk], Dtype::Float32)?
        }
    };
    let dk = k.dim(-1);
    if dk >= 32 && dk % 32 == 0 && ember_mlx::metal_is_available() {
        gated_delta_kernel(q, k, v, &g, &beta, &state)
    } else {
        gated_delta_ops(q, k, v, &g, &beta, &state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rand(shape: &[i32], seed: u64) -> Array {
        let n: i32 = shape.iter().product();
        let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let data: Vec<f32> = (0..n)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((x >> 33) as f32 / (1u64 << 31) as f32) - 0.5
            })
            .collect();
        Array::from_f32(&data, shape)
    }

    /// The Metal kernel and the sequential ops reference agree (GQA-style Hv = 2·Hk, T > 1,
    /// non-zero initial state).
    #[test]
    fn kernel_matches_ops_reference() {
        if !ember_mlx::metal_is_available() {
            return;
        }
        let _mlx = ember_mlx::exclusive();
        let (b, t, hk, hv, dk, dv) = (1, 5, 2, 4, 64, 32);
        let (q, k) = normalize_qk(&rand(&[b, t, hk, dk], 1), &rand(&[b, t, hk, dk], 2), (dk as f32).powf(-0.5), 1e-6).unwrap();
        let v = rand(&[b, t, hv, dv], 3);
        let a = rand(&[b, t, hv], 4);
        let bb = rand(&[b, t, hv], 5);
        let a_log = rand(&[hv], 6);
        let dt_bias = rand(&[hv], 7);
        let s0 = rand(&[b, hv, dv, dk], 8);
        let beta = ops::sigmoid(&bb).unwrap();
        let g = compute_g(&a_log, &a, &dt_bias).unwrap();
        let (y1, s1) = gated_delta_kernel(&q, &k, &v, &g, &beta, &s0).unwrap();
        let (y2, s2) = gated_delta_ops(&q, &k, &v, &g, &beta, &s0).unwrap();
        let max_diff = |x: &Array, y: &Array| {
            let (x, y) = (x.to_vec_f32().unwrap(), y.to_vec_f32().unwrap());
            assert_eq!(x.len(), y.len());
            x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max)
        };
        assert_eq!(y1.shape(), vec![b, t, hv, dv]);
        assert!(max_diff(&y1, &y2) < 1e-4, "y diff {}", max_diff(&y1, &y2));
        assert!(max_diff(&s1, &s2) < 1e-4, "state diff {}", max_diff(&s1, &s2));
    }

    /// Splitting a sequence into two calls (carrying the state) equals one call — what the
    /// chunked prefill + decode loop relies on.
    #[test]
    fn state_carry_equals_single_pass() {
        if !ember_mlx::metal_is_available() {
            return;
        }
        let _mlx = ember_mlx::exclusive();
        let (b, t, h, d) = (1, 6, 2, 32);
        let q = rand(&[b, t, h, d], 11);
        let k = rand(&[b, t, h, d], 12);
        let v = rand(&[b, t, h, d], 13);
        let a = rand(&[b, t, h], 14);
        let bb = rand(&[b, t, h], 15);
        let a_log = rand(&[h], 16);
        let dt = rand(&[h], 17);
        let (y_all, s_all) = gated_delta_update(&q, &k, &v, &a, &bb, &a_log, &dt, None).unwrap();
        let part = |x: &Array, lo: i32, hi: i32| {
            let s = x.shape();
            let mut start = vec![0; s.len()];
            let mut stop = s.clone();
            start[1] = lo;
            stop[1] = hi;
            ops::slice(x, &start, &stop).unwrap()
        };
        let (y1, s1) =
            gated_delta_update(&part(&q, 0, 4), &part(&k, 0, 4), &part(&v, 0, 4), &part(&a, 0, 4), &part(&bb, 0, 4), &a_log, &dt, None)
                .unwrap();
        let (y2, s2) = gated_delta_update(
            &part(&q, 4, 6),
            &part(&k, 4, 6),
            &part(&v, 4, 6),
            &part(&a, 4, 6),
            &part(&bb, 4, 6),
            &a_log,
            &dt,
            Some(&s1),
        )
        .unwrap();
        let y = ops::concatenate(&[&y1, &y2], 1).unwrap();
        let (a1, a2) = (y.to_vec_f32().unwrap(), y_all.to_vec_f32().unwrap());
        assert!(a1.iter().zip(&a2).all(|(x, y)| (x - y).abs() < 1e-5));
        let (b1, b2) = (s2.to_vec_f32().unwrap(), s_all.to_vec_f32().unwrap());
        assert!(b1.iter().zip(&b2).all(|(x, y)| (x - y).abs() < 1e-5));
    }
}

//! GPU smoke tests of the safe wrappers (run on the Metal device; no model files needed).
use ember_mlx::{Array, Dtype, fast, memory, ops, random, transforms};

/// The harness runs tests in parallel; MLX use must be serialized (see `ember_mlx::exclusive`).
fn lock() -> ember_mlx::MlxGuard {
    ember_mlx::exclusive()
}

#[test]
fn error_handler_returns_err_instead_of_exiting() {
    let _g = lock();
    let a = Array::from_f32(&[1.0, 2.0, 3.0], &[3]);
    let err = ops::reshape(&a, &[2, 2]).unwrap_err();
    assert!(err.0.contains("mlx_reshape"), "{err}");
    // The process is still alive and MLX keeps working.
    let b = ops::reshape(&a, &[3, 1]).unwrap();
    assert_eq!(b.shape(), vec![3, 1]);
}

#[test]
fn compiled_silu_matches_definition_closely() {
    let _g = lock();
    let x = Array::from_f32(&[-2.0, -0.5, 0.0, 0.5, 2.0], &[5]);
    let y = ops::silu(&x).unwrap().to_vec_f32().unwrap();
    let reference: Vec<f32> = [-2.0f32, -0.5, 0.0, 0.5, 2.0].iter().map(|v| v / (1.0 + (-v).exp())).collect();
    for (a, b) in y.iter().zip(&reference) {
        assert!((a - b).abs() < 1e-5, "{a} vs {b}");
    }
    // Second call reuses the compiled closure.
    assert_eq!(ops::silu(&x).unwrap().to_vec_f32().unwrap(), y);
}

#[test]
fn quantize_dequantize_roundtrip_8bit() {
    let _g = lock();
    let data: Vec<f32> = (0..128).map(|i| (i as f32 - 64.0) / 17.0).collect();
    let w = Array::from_f32(&data, &[2, 64]);
    let (wq, scales, biases) = ops::quantize(&w, 64, 8, "affine").unwrap();
    assert_eq!(wq.dtype(), Dtype::Uint32);
    let back = ops::dequantize(&wq, &scales, biases.as_ref(), 64, 8, "affine").unwrap().to_vec_f32().unwrap();
    for (a, b) in back.iter().zip(&data) {
        assert!((a - b).abs() < 0.02, "{a} vs {b}");
    }
}

#[test]
fn seeded_categorical_is_reproducible() {
    let _g = lock();
    let logits = Array::from_f32(&[0.1, 0.5, 2.0, -1.0, 0.3, 1.2, 0.0, 0.7], &[1, 8]);
    let draw = |seed| {
        let mut rs = random::RandomState::with_seed(seed).unwrap();
        (0..16).map(|_| random::categorical(&logits, -1, &rs.next_key().unwrap()).unwrap().item_u32().unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(draw(42), draw(42));
    assert_ne!(draw(42), draw(43));
}

#[test]
fn sdpa_causal_and_rope_run() {
    let _g = lock();
    let q = ops::zeros(&[1, 2, 3, 8], Dtype::Float32).unwrap();
    let q = fast::rope(&q, 8, false, Some(10000.0), 1.0, 5).unwrap();
    let o = fast::scaled_dot_product_attention(&q, &q, &q, 0.35, &fast::MaskMode::Causal).unwrap();
    transforms::eval(&[&o]).unwrap();
    assert_eq!(o.shape(), vec![1, 2, 3, 8]);
}

#[test]
fn cache_limit_roundtrip() {
    let _g = lock();
    let prev = memory::set_cache_limit(128 * 1024 * 1024);
    assert_eq!(memory::set_cache_limit(prev), 128 * 1024 * 1024);
    memory::clear_cache();
}

#[test]
fn ops_require_the_lock_and_nesting_is_rejected() {
    let a = Array::from_f32(&[1.0], &[1]);
    let err = ops::negative(&a).unwrap_err();
    assert!(err.0.contains("exclusive"), "{err}");
    let _g = lock();
    assert!(ops::negative(&a).is_ok());
    assert!(ember_mlx::try_exclusive().is_err());
}

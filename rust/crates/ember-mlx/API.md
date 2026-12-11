# ember-mlx — API (T14, owner LLM)

Thin, safe layer over mlx-c `0726ca9` + a **static MLX 0.31.1 (`ce45c52`) JIT build** — the same engine
as Ember 1.7.1's `Cmlx.framework` (mlx-swift 0.31.6). Prerequisite: `rust/scripts/build-mlx.sh` (≈1 min;
cmake + ninja; output `rust/vendor/build/mlx-install`, override with env `EMBER_MLX_INSTALL`). The build
script of this crate fails with a message pointing to the script when the install is missing.

Linking: `libmlx.a`, `libmlxc.a`, frameworks Metal/Foundation/QuartzCore/Accelerate, libc++, clang_rt.osx.
No dylibs. Cargo `links = "mlx"` exports `DEP_MLX_METALLIB` (= `…/mlx-install/lib/mlx.metallib`).

## Metallib (runtime)
MLX looks for the 3.8 MB JIT metallib in this order: `<exe dir>/mlx.metallib`, `<exe dir>/Resources/mlx.metallib`,
**`<exe dir>/../Resources/mlx.metallib`** (patch 0004 → app bundle `Contents/Resources/mlx.metallib`), then the
baked last resort: `rust/resources/mlx/mlx.metallib` of the build checkout for the default build (unbundled tests/tools), a deleted path for `build-mlx.sh --app` (`EMBER_MLX_INSTALL=rust/vendor/build/mlx-install-app`, use it for app bundles).
`build-app.sh` must copy `rust/resources/mlx/mlx.metallib` to `Contents/Resources/mlx.metallib`.

## API
```rust
pub mod sys;                      // raw bindgen FFI (mlx_*)
pub fn init();                    // installs mlx_set_error_handler once (never exits); called by every wrapper
pub fn exclusive() -> MlxGuard;   // process-wide MLX lock; every op/eval errors without it; nested use panics
pub fn try_exclusive() -> Result<MlxGuard>; // nested use → Err
pub fn metal_is_available() -> bool;
pub struct Error(pub String);     // message from the MLX error handler
pub type Result<T, E = Error>;

pub enum Dtype { Bool, Uint8, …, Float32, Float64, Bfloat16, Complex64 }
pub struct Array;                 // RAII (Clone = shared ref, Drop = mlx_array_free); Send
impl Array {
    fn from_raw/as_raw; fn scalar_f32/scalar_i32/scalar_bool; fn scalar_f32_as(v, dtype);
    fn from_i32/from_u32/from_f32(data, shape); fn shape/dim/ndim/size/dtype;
    fn eval; fn item_i32/item_u32/item_f32; fn to_vec_f32/to_vec_i32;
}
pub mod ops {   // all on the calling thread's default GPU stream (Swift StreamOrDevice.default)
    reshape, transpose, flatten, expand_dims, contiguous, astype, add, subtract, multiply, divide,
    matmul, negative, exp, log, sigmoid, equal, less, greater, greater_equal, where_, slice,
    slice_update, concatenate, zeros, arange_i32, take_axis, take_along_axis, put_along_axis,
    argsort_axis, argpartition_axis, cumsum, logsumexp_axis, log_softmax, softmax_axis, max_axis,
    argmax_axis, quantize, dequantize, quantized_matmul,
    silu   // MLXNN.silu = mlx_compile(shapeless) of x*sigmoid(x) — required for bit parity
}
pub mod fast { rms_norm, rope, scaled_dot_product_attention, enum MaskMode { None, Causal, Array(Array) } }
pub mod random { key, split, categorical, struct RandomState { with_seed, from_uptime, next_key } }
pub mod transforms { eval, async_eval, synchronize, CompiledFn, apply_compiled_unary }
pub mod io { load_safetensors(path) -> Vec<(String, Array)> }   // CPU stream, like mlx-swift loadArrays
pub mod memory { set_cache_limit, set_memory_limit, clear_cache, active_memory, peak_memory, cache_memory, reset_peak_memory }
```
Threading: hold `exclusive()` around any graph building/evaluation (ember-llm does this in
`ModelContainer::{load, perform}`).

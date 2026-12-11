//! `MLX.Memory`: buffer cache limit / clear and memory counters.
use crate::{check, init, sys};

/// `MLX.Memory.cacheLimit = bytes` → previous limit.
pub fn set_cache_limit(bytes: usize) -> usize {
    init();
    let mut prev = 0usize;
    let _ = check(unsafe { sys::mlx_set_cache_limit(&mut prev, bytes) }, "mlx_set_cache_limit");
    prev
}

/// `MLX.Memory.memoryLimit = bytes` → previous limit.
pub fn set_memory_limit(bytes: usize) -> usize {
    init();
    let mut prev = 0usize;
    let _ = check(unsafe { sys::mlx_set_memory_limit(&mut prev, bytes) }, "mlx_set_memory_limit");
    prev
}

/// `MLX.Memory.clearCache()`.
pub fn clear_cache() {
    init();
    let _ = check(unsafe { sys::mlx_clear_cache() }, "mlx_clear_cache");
}

fn read(f: unsafe extern "C" fn(*mut usize) -> std::ffi::c_int) -> usize {
    init();
    let mut v = 0usize;
    unsafe { f(&mut v) };
    v
}

/// `MLX.Memory.activeMemory`.
pub fn active_memory() -> usize {
    read(sys::mlx_get_active_memory)
}

/// `MLX.Memory.peakMemory`.
pub fn peak_memory() -> usize {
    read(sys::mlx_get_peak_memory)
}

/// `MLX.Memory.cacheMemory`.
pub fn cache_memory() -> usize {
    read(sys::mlx_get_cache_memory)
}

/// `MLX.Memory.peakMemory = 0`.
pub fn reset_peak_memory() {
    init();
    unsafe { sys::mlx_reset_peak_memory() };
}

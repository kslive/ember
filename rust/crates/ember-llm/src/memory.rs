//! Memory policy: `MLX.Memory.cacheLimit` / `clearCache()` and the RAM gate
//! (`SummaryService.swift:136-170`, `LiveLLM.swift:75-95`).
pub use ember_mlx::memory::{active_memory, cache_memory, clear_cache, peak_memory, reset_peak_memory, set_cache_limit};

/// `MLX.Memory.cacheLimit = 128 * 1024 * 1024` set before every load.
pub const EMBER_CACHE_LIMIT: usize = 128 * 1024 * 1024;

/// `Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824`.
pub fn physical_memory_gb() -> f64 {
    ember_platform::hw::physical_memory() as f64 / 1_073_741_824.0
}

/// `SummaryService.hasEnoughRAM(minGB:physicalGB:)`: `physicalGB >= minGB - 0.5`.
pub fn has_enough_ram(min_gb: i64, physical_gb: f64) -> bool {
    physical_gb >= min_gb as f64 - 0.5
}

/// Runs `f` at `QOS_CLASS_UTILITY` on the current thread and restores the previous QoS class
/// afterwards (Swift ran generation in `Task.detached(priority: .utility)`; here it runs on the
/// caller's worker thread).
pub fn with_utility_qos<R>(f: impl FnOnce() -> R) -> R {
    use libc::{pthread_get_qos_class_np, pthread_self, pthread_set_qos_class_self_np, qos_class_t};
    let mut prev = qos_class_t::QOS_CLASS_UNSPECIFIED;
    let mut rel = 0;
    // SAFETY: pthread QoS calls on the current thread with valid out-pointers.
    unsafe {
        pthread_get_qos_class_np(pthread_self(), &mut prev, &mut rel);
        pthread_set_qos_class_self_np(qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    let r = f();
    if !matches!(prev, qos_class_t::QOS_CLASS_UNSPECIFIED) {
        // SAFETY: as above.
        unsafe { pthread_set_qos_class_self_np(prev, rel) };
    }
    r
}

#[cfg(test)]
mod tests {
    use super::has_enough_ram;

    // SummaryLogicTests.testHasEnoughRAMGate
    #[test]
    fn has_enough_ram_gate() {
        assert!(has_enough_ram(16, 16.0));
        assert!(has_enough_ram(16, 32.0));
        assert!(!has_enough_ram(16, 8.0));
        assert!(has_enough_ram(8, 8.0));
        assert!(!has_enough_ram(8, 6.0));
    }
}

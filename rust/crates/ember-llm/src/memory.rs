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

/// Puts the calling thread at `QOS_CLASS_UTILITY` (Swift `Task.detached(priority: .utility)`).
/// Call once on the worker thread before `ModelContainer::perform`.
pub fn set_current_thread_utility_qos() {
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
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

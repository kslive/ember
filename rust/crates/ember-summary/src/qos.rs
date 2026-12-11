//! Swift ran MLX generation in `Task.detached(priority: .utility)` (SS:295, LL:131).
//! Here generation runs on the calling worker thread, so the thread's QoS class is
//! lowered to `QOS_CLASS_UTILITY` for the duration and restored afterwards.

use libc::{pthread_get_qos_class_np, pthread_self, pthread_set_qos_class_self_np, qos_class_t};

/// Runs `f` at `QOS_CLASS_UTILITY` on the current thread.
pub fn with_utility<R>(f: impl FnOnce() -> R) -> R {
    let mut prev = qos_class_t::QOS_CLASS_UNSPECIFIED;
    let mut rel = 0;
    // SAFETY: plain pthread QoS calls on the current thread with valid out-pointers.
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


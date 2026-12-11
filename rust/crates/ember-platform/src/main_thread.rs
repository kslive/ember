//! Main-thread hops (the Rust counterpart of `@MainActor` / `DispatchQueue.main.async`).
//!
//! Work is enqueued on the GCD main queue, which the AppKit run loop drains — the same queue
//! Swift's `DispatchQueue.main.async(After)` uses, so ordering relative to other main-queue
//! work is preserved (FIFO per submission).

use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};

/// `DispatchQueue.main.async { f() }`.
pub fn run_on_main(f: impl FnOnce() + Send + 'static) {
    DispatchQueue::main().exec_async(f);
}

/// `DispatchQueue.main.asyncAfter(deadline: .now() + d) { f() }`.
pub fn run_on_main_after(d: Duration, f: impl FnOnce() + Send + 'static) {
    let when = DispatchTime::try_from(d).unwrap_or(DispatchTime::NOW);
    // `after` cannot fail in dispatch2 0.3 (the Result is reserved for future validation).
    let _ = DispatchQueue::main().after(when, f);
}

/// `Thread.isMainThread`.
pub fn is_main_thread() -> bool {
    objc2::MainThreadMarker::new().is_some()
}

/// Runs `f` on the main thread and waits for its result (`DispatchQueue.main.sync`).
/// Calls `f` directly when already on the main thread (GCD would deadlock).
pub fn run_on_main_sync<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    if is_main_thread() {
        return f();
    }
    let mut out = None;
    let slot = &mut out;
    DispatchQueue::main().exec_sync(move || *slot = Some(f()));
    out.expect("main queue ran the closure")
}

//! Panic containment at AppKit entry points. A Rust panic must never unwind into Objective-C
//! frames (that aborts the process from inside AppKit), so every `define_class!` method and block
//! AppKit invokes runs its Rust body through [`contain`]: a panic is logged and the entry point
//! returns its fallback instead.

use std::any::Any;
use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    static CONTAINED: Cell<usize> = const { Cell::new(0) };
}

/// Runs `f` (the body of the AppKit entry point `site`). A panic is logged — the panic hook has
/// already reported message, location and backtrace — and `None` is returned.
pub fn contain<R>(site: &'static str, f: impl FnOnce() -> R) -> Option<R> {
    DEPTH.with(|d| d.set(d.get() + 1));
    let r = catch_unwind(AssertUnwindSafe(f));
    DEPTH.with(|d| d.set(d.get() - 1));
    match r {
        Ok(v) => Some(v),
        Err(payload) => {
            CONTAINED.with(|c| c.set(c.get() + 1));
            eprintln!("ember-ui: contained panic in {site}: {}", payload_message(&*payload));
            None
        }
    }
}

/// True while running inside [`contain`]: a panic hook should log and return (the entry point
/// recovers) instead of aborting.
pub fn is_containing() -> bool {
    DEPTH.with(|d| d.get() > 0)
}

/// Panics contained so far on this thread (tests assert a dispatch stayed panic-free).
pub fn contained_panics() -> usize {
    CONTAINED.with(|c| c.get())
}

fn payload_message(p: &(dyn Any + Send)) -> &str {
    p.downcast_ref::<&str>().copied().or_else(|| p.downcast_ref::<String>().map(String::as_str)).unwrap_or("<non-string payload>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_and_reports_depth() {
        assert!(!is_containing());
        assert_eq!(contain("ok", || {
            assert!(is_containing());
            7
        }), Some(7));
        let r: Option<()> = contain("guard test", || panic!("expected test panic"));
        assert_eq!(r, None);
        assert!(!is_containing());
    }
}

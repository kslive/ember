//! Task-cancellation token: the Rust stand-in for Swift `Task.cancel()` /
//! `withTaskCancellationHandler` (cancellable sleeps + one-shot cancel handlers).

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Handler = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    cancelled: bool,
    handlers: Vec<(u64, Handler)>,
    next_id: u64,
}

/// Cloneable cancellation flag shared between a task and whoever may cancel it.
#[derive(Clone, Default)]
pub struct Cancel(Arc<(Mutex<State>, Condvar)>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels the task: wakes sleepers and runs registered handlers once.
    pub fn cancel(&self) {
        let handlers = {
            let mut s = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
            if s.cancelled {
                return;
            }
            s.cancelled = true;
            std::mem::take(&mut s.handlers)
        };
        self.0.1.notify_all();
        for (_, h) in handlers {
            h();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).cancelled
    }

    /// Sleeps `d`; returns `false` (early) when cancelled — Swift `try await Task.sleep`.
    pub fn sleep(&self, d: Duration) -> bool {
        let deadline = Instant::now() + d;
        let mut s = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if s.cancelled {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            s = self.0.1.wait_timeout(s, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Runs `f` on cancel (immediately if already cancelled) while the returned guard lives —
    /// `withTaskCancellationHandler(operation:onCancel:)`.
    pub fn on_cancel(&self, f: impl FnOnce() + Send + 'static) -> CancelHandler {
        let mut s = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.cancelled {
            drop(s);
            f();
            return CancelHandler { cancel: self.clone(), id: None };
        }
        let id = s.next_id;
        s.next_id += 1;
        s.handlers.push((id, Box::new(f)));
        CancelHandler { cancel: self.clone(), id: Some(id) }
    }
}

/// Unregisters its handler on drop.
pub struct CancelHandler {
    cancel: Cancel,
    id: Option<u64>,
}

impl Drop for CancelHandler {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            let mut s = self.cancel.0.0.lock().unwrap_or_else(|e| e.into_inner());
            s.handlers.retain(|(i, _)| *i != id);
        }
    }
}

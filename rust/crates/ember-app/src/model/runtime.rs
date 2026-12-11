//! Main-thread task runtime — the Rust stand-in for Swift's `@MainActor` `Task { … }`.
//!
//! `AppModel` is main-thread only (specs/04 §1). Swift flows such as `process()` or the deferred
//! drain are `async` functions on the main actor: code between `await`s runs on main without
//! interleaving, and other main work may run at every `await`. This module reproduces exactly that:
//!
//! * [`spawn`] = `Task { … }` created from the main actor: the future is polled ONLY on the main
//!   thread, first on the next main-queue turn (Swift never runs a new `Task` synchronously).
//! * Wakers hop back with `ember_platform::main_thread::run_on_main`, so every poll is a GCD
//!   main-queue item, ordered with all other main work.
//! * [`run_blocking`] = `Task.detached { … }.value` / an awaited service call that runs off-main:
//!   the closure runs on its own thread, the awaiting task resumes on main with the result.
//! * [`Task::cancel`] + [`is_cancelled`] = cooperative cancellation (`Task.isCancelled` of the
//!   task currently being polled; nested `await`s share the task, like Swift).
//! * [`sleep`] = `try? await Task.sleep(…)`: returns early (with `false`) once the task is cancelled.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use ember_platform::http::CancelToken;
use ember_platform::main_thread::{run_on_main, run_on_main_after};

type LocalFuture = Pin<Box<dyn Future<Output = ()>>>;

struct TaskCtx {
    cancelled: Cell<bool>,
    finished: Cell<bool>,
    joiners: RefCell<Vec<Waker>>,
    tokens: RefCell<Vec<CancelToken>>,
}

struct Slot {
    future: Option<LocalFuture>,
    ctx: Rc<TaskCtx>,
}

thread_local! {
    static TASKS: RefCell<HashMap<u64, Slot>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
    static CURRENT: RefCell<Vec<Rc<TaskCtx>>> = const { RefCell::new(Vec::new()) };
}

/// Waker of one main-thread task. `Send + Sync`: wakes come from worker threads and timers.
struct TaskWaker {
    id: u64,
    scheduled: AtomicBool,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if !self.scheduled.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            run_on_main(move || poll_task(&me));
        }
    }
}

fn poll_task(w: &Arc<TaskWaker>) {
    w.scheduled.store(false, Ordering::SeqCst);
    // Take the future out so a poll that spawns/cancels other tasks can borrow the table.
    let Some((mut future, ctx)) = TASKS.with(|t| {
        let mut t = t.borrow_mut();
        let slot = t.get_mut(&w.id)?;
        Some((slot.future.take()?, slot.ctx.clone()))
    }) else {
        return;
    };
    let waker = Waker::from(w.clone());
    let mut cx = Context::from_waker(&waker);
    CURRENT.with(|c| c.borrow_mut().push(ctx.clone()));
    let done = future.as_mut().poll(&mut cx).is_ready();
    CURRENT.with(|c| c.borrow_mut().pop());
    if done {
        TASKS.with(|t| t.borrow_mut().remove(&w.id));
        ctx.finished.set(true);
        for j in ctx.joiners.borrow_mut().drain(..) {
            j.wake();
        }
    } else {
        TASKS.with(|t| {
            if let Some(slot) = t.borrow_mut().get_mut(&w.id) {
                slot.future = Some(future);
            }
        });
    }
}

/// Handle of a main-thread task (Swift `Task<Void, Never>`). Dropping it does NOT cancel the task.
#[derive(Clone)]
pub struct Task {
    ctx: Rc<TaskCtx>,
    waker: Waker,
}

impl Task {
    /// `task.cancel()`: marks the task cancelled and wakes it so cancellable sleeps return.
    pub fn cancel(&self) {
        if self.ctx.finished.get() {
            return;
        }
        self.ctx.cancelled.set(true);
        for t in self.ctx.tokens.borrow_mut().drain(..) {
            t.cancel();
        }
        self.waker.wake_by_ref();
    }

    pub fn is_cancelled(&self) -> bool {
        self.ctx.cancelled.get()
    }

    pub fn is_finished(&self) -> bool {
        self.ctx.finished.get()
    }

    /// `await task.value`.
    pub fn join(&self) -> Join {
        Join { ctx: self.ctx.clone() }
    }
}

/// Future of [`Task::join`].
pub struct Join {
    ctx: Rc<TaskCtx>,
}

impl Future for Join {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.ctx.finished.get() {
            Poll::Ready(())
        } else {
            self.ctx.joiners.borrow_mut().push(cx.waker().clone());
            Poll::Pending
        }
    }
}

/// `Task { @MainActor in … }`: schedules `future` on the main thread (first poll on the next
/// main-queue turn). Must be called on the thread that owns the app model (the main thread).
pub fn spawn(future: impl Future<Output = ()> + 'static) -> Task {
    let id = NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    let ctx = Rc::new(TaskCtx { cancelled: Cell::new(false), finished: Cell::new(false), joiners: RefCell::new(Vec::new()), tokens: RefCell::new(Vec::new()) });
    TASKS.with(|t| t.borrow_mut().insert(id, Slot { future: Some(Box::pin(future)), ctx: ctx.clone() }));
    let waker = Waker::from(Arc::new(TaskWaker { id, scheduled: AtomicBool::new(false) }));
    waker.wake_by_ref();
    Task { ctx, waker }
}

/// `Task.isCancelled` of the task currently being polled (false outside any task).
pub fn is_cancelled() -> bool {
    CURRENT.with(|c| c.borrow().last().is_some_and(|t| t.cancelled.get()))
}

/// A `CancelToken` tied to the current task's cancellation (Swift task cancellation reaching
/// `URLSession` / an implicit model download). Outside any task: a token nobody cancels.
pub fn cancel_token() -> CancelToken {
    let token = CancelToken::new();
    CURRENT.with(|c| {
        if let Some(t) = c.borrow().last() {
            if t.cancelled.get() {
                token.cancel();
            } else {
                t.tokens.borrow_mut().push(token.clone());
            }
        }
    });
    token
}

/// Number of live (unfinished) tasks on this thread — used by headless drivers to know when the
/// app went quiet.
pub fn pending_tasks() -> usize {
    TASKS.with(|t| t.borrow().len())
}

/// `try? await Task.sleep(for: d)`. Resolves to `true` after `d`, or `false` early when the
/// current task is cancelled (Swift throws `CancellationError`, which `try?` swallows).
pub fn sleep(d: Duration) -> Sleep {
    Sleep { deadline: Instant::now() + d, armed: false }
}

pub struct Sleep {
    deadline: Instant,
    armed: bool,
}

impl Future for Sleep {
    type Output = bool;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<bool> {
        if is_cancelled() {
            return Poll::Ready(false);
        }
        let now = Instant::now();
        if now >= self.deadline {
            return Poll::Ready(true);
        }
        if !self.armed {
            self.armed = true;
            let waker = cx.waker().clone();
            run_on_main_after(self.deadline - now, move || waker.wake());
        }
        Poll::Pending
    }
}

/// `await Task.yield()`: lets other queued main work run once.
pub fn yield_now() -> YieldNow {
    YieldNow(false)
}

pub struct YieldNow(bool);

impl Future for YieldNow {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

struct BlockingState<R> {
    result: Option<R>,
    waker: Option<Waker>,
}

/// `await Task.detached(priority: .utility) { f() }.value` — runs `f` on a new worker thread and
/// resumes the awaiting main task with its result. Not cancellable (like Swift detached work);
/// cooperative aborts go through the services' abort flags.
pub fn run_blocking<R: Send + 'static>(name: &str, f: impl FnOnce() -> R + Send + 'static) -> Blocking<R> {
    let state = Arc::new(Mutex::new(BlockingState { result: None, waker: None }));
    let st = state.clone();
    let spawned = std::thread::Builder::new().name(format!("ember.{name}")).spawn(move || {
        let r = f();
        let waker = {
            let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
            s.result = Some(r);
            s.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    });
    if let Err(e) = spawned {
        panic!("Ember: cannot spawn worker thread {name}: {e}");
    }
    Blocking { state }
}

pub struct Blocking<R> {
    state: Arc<Mutex<BlockingState<R>>>,
}

impl<R> Future for Blocking<R> {
    type Output = R;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<R> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match s.result.take() {
            Some(r) => Poll::Ready(r),
            None => {
                s.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

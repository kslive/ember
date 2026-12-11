//! FFI to mlx-c over a static MLX 0.31.1 build (JIT kernels) — the engine inside Ember 1.7.1
//! (mlx-swift 0.31.6). Build prerequisite: `rust/scripts/build-mlx.sh`.
//!
//! * [`sys`]: raw bindgen FFI over `mlx/c/mlx.h` (mlx-c `0726ca9`).
//! * [`Array`]: RAII handle (`mlx_array_free` on drop, `mlx_array_set` on clone).
//! * Ops are thin wrappers that mirror the mlx-swift call (same mlx-c function, same optional
//!   arguments), so graphs — and therefore kernels and rounding — are identical to Swift.
//! * Errors: [`init`] installs `mlx_set_error_handler` once; the default handler prints and
//!   **exits the process** (e.g. on a missing metallib). Failed calls return [`Error`] instead.
//! * Every op runs on the calling thread's default GPU stream (Swift `StreamOrDevice.default`).
#![allow(clippy::too_many_arguments)]

pub mod sys {
    #![allow(non_camel_case_types, non_upper_case_globals, non_snake_case, dead_code, unused_imports)]
    #![allow(clippy::all, unsafe_op_in_unsafe_fn)]
    include!(concat!(env!("OUT_DIR"), "/mlx_sys.rs"));
}

mod array;
pub mod fast;
pub mod io;
pub mod memory;
pub mod ops;
pub mod random;
pub mod transforms;

pub use array::{Array, Dtype};

use std::cell::RefCell;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Once;

/// An error reported by MLX through the installed error handler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

pub type Result<T, E = Error> = std::result::Result<T, E>;

thread_local! {
    static LAST_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

unsafe extern "C" fn error_handler(msg: *const c_char, _data: *mut c_void) {
    let text = if msg.is_null() {
        "unknown MLX error".to_owned()
    } else {
        unsafe { CStr::from_ptr(msg) }.to_string_lossy().into_owned()
    };
    LAST_ERROR.with(|e| *e.borrow_mut() = Some(text));
}

/// Installs the non-exiting MLX error handler (idempotent; every wrapper calls it).
pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        sys::mlx_set_error_handler(Some(error_handler), std::ptr::null_mut(), None);
    });
}

/// Maps an mlx-c status code to `Result`, taking the handler's message.
pub(crate) fn check(rc: c_int, what: &str) -> Result<()> {
    if rc == 0 {
        return Ok(());
    }
    let msg = LAST_ERROR.with(|e| e.borrow_mut().take());
    Err(Error(match msg {
        Some(m) => format!("{what}: {m}"),
        None => format!("{what} failed"),
    }))
}

struct StreamBox(sys::mlx_stream);
impl Drop for StreamBox {
    fn drop(&mut self) {
        if !self.0.ctx.is_null() {
            unsafe { sys::mlx_stream_free(self.0) };
        }
    }
}

thread_local! {
    static GPU_STREAM: RefCell<Option<StreamBox>> = const { RefCell::new(None) };
    static CPU_STREAM: RefCell<Option<StreamBox>> = const { RefCell::new(None) };
    /// This thread holds [`exclusive`].
    static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Creates (once per thread) the default stream; a failure (e.g. no device / metallib) is
/// returned with the handler's message and **not** cached, so a later call retries.
fn ensure_stream(
    slot: &'static std::thread::LocalKey<RefCell<Option<StreamBox>>>,
    make: unsafe extern "C" fn() -> sys::mlx_stream,
    what: &str,
) -> Result<sys::mlx_stream> {
    slot.with(|s| {
        if let Some(b) = s.borrow().as_ref() {
            return Ok(b.0);
        }
        init();
        let st = unsafe { make() };
        if st.ctx.is_null() {
            return Err(Error(match LAST_ERROR.with(|e| e.borrow_mut().take()) {
                Some(m) => format!("{what}: {m}"),
                None => format!("{what} failed"),
            }));
        }
        *s.borrow_mut() = Some(StreamBox(st));
        Ok(st)
    })
}

/// Entry check of every graph-building / evaluating wrapper: the caller must hold
/// [`exclusive`], and the thread's default GPU stream must exist.
pub(crate) fn ready() -> Result<()> {
    if !HELD.with(|h| h.get()) {
        return Err(Error("MLX used without holding ember_mlx::exclusive()".into()));
    }
    ensure_stream(&GPU_STREAM, sys::mlx_default_gpu_stream_new, "mlx_default_gpu_stream_new").map(|_| ())
}

/// Default GPU stream of this thread (Swift `StreamOrDevice.default`); valid after [`ready`].
pub(crate) fn gpu() -> sys::mlx_stream {
    GPU_STREAM.with(|s| s.borrow().as_ref().map(|b| b.0).unwrap_or(sys::mlx_stream { ctx: std::ptr::null_mut() }))
}

/// Default CPU stream of this thread (mlx-swift `loadArrays` loads safetensors on the CPU).
pub(crate) fn cpu() -> Result<sys::mlx_stream> {
    ensure_stream(&CPU_STREAM, sys::mlx_default_cpu_stream_new, "mlx_default_cpu_stream_new")
}

/// Result-producing call: `op!(mlx_fn(args..))` → `Result<Array>`.
macro_rules! op {
    ($f:ident($($a:expr),* $(,)?)) => {{
        match $crate::ready() {
            Err(e) => Err(e),
            Ok(()) => {
                let mut r = unsafe { $crate::sys::mlx_array_new() };
                let rc = unsafe { $crate::sys::$f(&mut r, $($a),*) };
                let arr = $crate::Array::from_raw(r);
                $crate::check(rc, stringify!($f)).map(|_| arr)
            }
        }
    }};
}
pub(crate) use op;

/// Is a Metal GPU usable (mlx `metal::is_available`)?
pub fn metal_is_available() -> bool {
    init();
    let mut ok = false;
    unsafe { sys::mlx_metal_is_available(&mut ok) };
    ok
}

static EXCLUSIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Proof that this thread holds the process-wide MLX lock (see [`exclusive`]).
pub struct MlxGuard {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl Drop for MlxGuard {
    fn drop(&mut self) {
        HELD.with(|h| h.set(false));
    }
}

/// Process-wide MLX lock. MLX graph building/evaluation is not thread-safe across threads (every
/// thread's default GPU stream is the same Metal command queue); concurrent use crashes. Swift
/// Ember relies on never running two model containers at once; ember-llm takes this lock in
/// `ModelContainer::{load, perform}`. Every op/eval wrapper returns an error unless the calling
/// thread holds it. Blocks while another thread holds it — never call on the main thread.
///
/// Panics on nested use from the same thread (it would deadlock).
pub fn exclusive() -> MlxGuard {
    try_exclusive().unwrap_or_else(|e| panic!("{e}"))
}

/// [`exclusive`] that reports nested use as an error instead of panicking.
pub fn try_exclusive() -> Result<MlxGuard> {
    if HELD.with(|h| h.get()) {
        return Err(Error(
            "ember_mlx::exclusive() is already held by this thread (nested ModelContainer::perform/load)".into(),
        ));
    }
    let guard = EXCLUSIVE.lock().unwrap_or_else(|p| p.into_inner());
    HELD.with(|h| h.set(true));
    Ok(MlxGuard { _guard: guard })
}

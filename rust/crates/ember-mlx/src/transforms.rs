//! eval / async_eval / synchronize and `mlx_compile` for unary closures.
use crate::{Array, Result, check, gpu, sys};
use std::sync::OnceLock;

fn vec_of(arrays: &[&Array]) -> sys::mlx_vector_array {
    let raw: Vec<sys::mlx_array> = arrays.iter().map(|a| a.as_raw()).collect();
    unsafe { sys::mlx_vector_array_new_data(raw.as_ptr(), raw.len()) }
}

/// `eval(arrays)` (blocking).
pub fn eval(arrays: &[&Array]) -> Result<()> {
    crate::ready()?;
    let v = vec_of(arrays);
    let rc = unsafe { sys::mlx_eval(v) };
    unsafe { sys::mlx_vector_array_free(v) };
    check(rc, "mlx_eval")
}

/// `asyncEval(arrays)`.
pub fn async_eval(arrays: &[&Array]) -> Result<()> {
    crate::ready()?;
    let v = vec_of(arrays);
    let rc = unsafe { sys::mlx_async_eval(v) };
    unsafe { sys::mlx_vector_array_free(v) };
    check(rc, "mlx_async_eval")
}

/// `Stream().synchronize()` on this thread's default GPU stream.
pub fn synchronize() -> Result<()> {
    crate::ready()?;
    check(unsafe { sys::mlx_synchronize(gpu()) }, "mlx_synchronize")
}

struct ClosureBox(sys::mlx_closure);
// A compiled closure is an immutable, process-wide function object; MLX's compiler cache is
// internally synchronized.
unsafe impl Send for ClosureBox {}
unsafe impl Sync for ClosureBox {}

/// Lazily compiled (`shapeless: true`) unary function, shared by the whole process.
pub struct CompiledFn(OnceLock<std::result::Result<ClosureBox, String>>);

impl CompiledFn {
    pub const fn new() -> Self {
        CompiledFn(OnceLock::new())
    }
}

impl Default for CompiledFn {
    fn default() -> Self {
        Self::new()
    }
}

type UnaryFn = fn(&Array) -> Result<Array>;

unsafe extern "C" fn trampoline(
    res: *mut sys::mlx_vector_array,
    input: sys::mlx_vector_array,
    payload: *mut std::ffi::c_void,
) -> std::ffi::c_int {
    let f: UnaryFn = unsafe { std::mem::transmute::<*mut std::ffi::c_void, UnaryFn>(payload) };
    let mut x = unsafe { sys::mlx_array_new() };
    unsafe { sys::mlx_vector_array_get(&mut x, input, 0) };
    let x = Array::from_raw(x);
    match f(&x) {
        Ok(y) => {
            unsafe { sys::mlx_vector_array_set_value(res, y.as_raw()) };
            0
        }
        Err(_) => 1,
    }
}

/// Applies `body` through a process-wide `mlx_compile(closure, shapeless: true)`.
pub fn apply_compiled_unary(slot: &CompiledFn, body: UnaryFn, x: &Array) -> Result<Array> {
    crate::ready()?;
    let compiled = slot.0.get_or_init(|| unsafe {
        let f = sys::mlx_closure_new_func_payload(Some(trampoline), body as *mut std::ffi::c_void, None);
        let mut c = sys::mlx_closure_new();
        let rc = sys::mlx_compile(&mut c, f, true);
        sys::mlx_closure_free(f);
        check(rc, "mlx_compile").map(|_| ClosureBox(c)).map_err(|e| e.0)
    });
    let closure = match compiled {
        Ok(c) => c.0,
        Err(e) => return Err(crate::Error(e.clone())),
    };
    unsafe {
        let inp = sys::mlx_vector_array_new_value(x.as_raw());
        let mut out = sys::mlx_vector_array_new();
        let rc = sys::mlx_closure_apply(&mut out, closure, inp);
        sys::mlx_vector_array_free(inp);
        let r = check(rc, "mlx_closure_apply").map(|_| {
            let mut y = sys::mlx_array_new();
            sys::mlx_vector_array_get(&mut y, out, 0);
            Array::from_raw(y)
        });
        sys::mlx_vector_array_free(out);
        r
    }
}

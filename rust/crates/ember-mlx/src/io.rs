//! safetensors loading (mlx-swift `loadArrays(url:)`: `mlx_load_safetensors` on the CPU stream).
use crate::{Array, Error, Result, check, cpu, sys};
use std::ffi::{CStr, CString};
use std::path::Path;

/// Loads every tensor of one `.safetensors` file (lazy, mmapped by MLX), in file order.
pub fn load_safetensors(path: &Path) -> Result<Vec<(String, Array)>> {
    crate::ready()?;
    let cpu = cpu()?;
    let c = CString::new(path.to_str().ok_or_else(|| Error(format!("non-UTF-8 path {}", path.display())))?)
        .map_err(|e| Error(e.to_string()))?;
    let mut out = Vec::new();
    unsafe {
        let mut map = sys::mlx_map_string_to_array_new();
        let mut meta = sys::mlx_map_string_to_string_new();
        let rc = sys::mlx_load_safetensors(&mut map, &mut meta, c.as_ptr(), cpu);
        let res = check(rc, "mlx_load_safetensors");
        if res.is_ok() {
            let it = sys::mlx_map_string_to_array_iterator_new(map);
            loop {
                let mut k: *const std::ffi::c_char = std::ptr::null();
                let mut v = sys::mlx_array_new();
                if sys::mlx_map_string_to_array_iterator_next(&mut k, &mut v, it) != 0 {
                    sys::mlx_array_free(v);
                    break;
                }
                out.push((CStr::from_ptr(k).to_string_lossy().into_owned(), Array::from_raw(v)));
            }
            sys::mlx_map_string_to_array_iterator_free(it);
        }
        sys::mlx_map_string_to_array_free(map);
        sys::mlx_map_string_to_string_free(meta);
        res?;
    }
    Ok(out)
}

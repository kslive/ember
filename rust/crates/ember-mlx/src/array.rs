use crate::{Result, check, init, sys};

/// MLX dtypes (subset of `mlx_dtype` used by Ember plus the rest for completeness).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dtype {
    Bool,
    Uint8,
    Uint16,
    Uint32,
    Uint64,
    Int8,
    Int16,
    Int32,
    Int64,
    Float16,
    Float32,
    Float64,
    Bfloat16,
    Complex64,
}

impl Dtype {
    pub fn to_raw(self) -> sys::mlx_dtype {
        use Dtype::*;
        match self {
            Bool => sys::mlx_dtype__MLX_BOOL,
            Uint8 => sys::mlx_dtype__MLX_UINT8,
            Uint16 => sys::mlx_dtype__MLX_UINT16,
            Uint32 => sys::mlx_dtype__MLX_UINT32,
            Uint64 => sys::mlx_dtype__MLX_UINT64,
            Int8 => sys::mlx_dtype__MLX_INT8,
            Int16 => sys::mlx_dtype__MLX_INT16,
            Int32 => sys::mlx_dtype__MLX_INT32,
            Int64 => sys::mlx_dtype__MLX_INT64,
            Float16 => sys::mlx_dtype__MLX_FLOAT16,
            Float32 => sys::mlx_dtype__MLX_FLOAT32,
            Float64 => sys::mlx_dtype__MLX_FLOAT64,
            Bfloat16 => sys::mlx_dtype__MLX_BFLOAT16,
            Complex64 => sys::mlx_dtype__MLX_COMPLEX64,
        }
    }

    pub fn from_raw(raw: sys::mlx_dtype) -> Dtype {
        use Dtype::*;
        #[allow(non_upper_case_globals)]
        match raw {
            sys::mlx_dtype__MLX_BOOL => Bool,
            sys::mlx_dtype__MLX_UINT8 => Uint8,
            sys::mlx_dtype__MLX_UINT16 => Uint16,
            sys::mlx_dtype__MLX_UINT32 => Uint32,
            sys::mlx_dtype__MLX_UINT64 => Uint64,
            sys::mlx_dtype__MLX_INT8 => Int8,
            sys::mlx_dtype__MLX_INT16 => Int16,
            sys::mlx_dtype__MLX_INT32 => Int32,
            sys::mlx_dtype__MLX_INT64 => Int64,
            sys::mlx_dtype__MLX_FLOAT16 => Float16,
            sys::mlx_dtype__MLX_FLOAT64 => Float64,
            sys::mlx_dtype__MLX_BFLOAT16 => Bfloat16,
            sys::mlx_dtype__MLX_COMPLEX64 => Complex64,
            _ => Float32,
        }
    }
}

/// Owned reference to an MLX array (shared, reference-counted on the C++ side; lazily evaluated).
pub struct Array(sys::mlx_array);

// An `mlx_array` is a heap handle to a `std::shared_ptr`-backed array. Moving the handle to
// another thread is fine; concurrent graph building on the same arrays is not (callers
// serialize model access, like mlx-swift-lm's ModelContainer).
unsafe impl Send for Array {}

impl Drop for Array {
    fn drop(&mut self) {
        if !self.0.ctx.is_null() {
            unsafe { sys::mlx_array_free(self.0) };
        }
    }
}

impl Clone for Array {
    fn clone(&self) -> Array {
        let mut r = unsafe { sys::mlx_array_new() };
        unsafe { sys::mlx_array_set(&mut r, self.0) };
        Array(r)
    }
}

impl std::fmt::Debug for Array {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Array({:?}, {:?})", self.shape(), self.dtype())
    }
}

impl Array {
    /// Takes ownership of a raw handle.
    pub fn from_raw(raw: sys::mlx_array) -> Array {
        Array(raw)
    }

    /// Borrowed raw handle (valid while `self` lives).
    pub fn as_raw(&self) -> sys::mlx_array {
        self.0
    }

    /// The "none" array mlx-c accepts for optional array arguments (`MLXArray.mlxNone`).
    pub(crate) fn null_raw() -> sys::mlx_array {
        sys::mlx_array { ctx: std::ptr::null_mut() }
    }

    /// `MLXArray(Float)` (0-d float32).
    pub fn scalar_f32(v: f32) -> Array {
        init();
        Array(unsafe { sys::mlx_array_new_float(v) })
    }

    /// `MLXArray(Int32)` (0-d int32).
    pub fn scalar_i32(v: i32) -> Array {
        init();
        Array(unsafe { sys::mlx_array_new_int(v) })
    }

    /// `MLXArray(Bool)`.
    pub fn scalar_bool(v: bool) -> Array {
        init();
        Array(unsafe { sys::mlx_array_new_bool(v) })
    }

    /// mlx-swift `Float.asMLXArray(dtype:)` → `MLXArray(value, dtype:)`: float32 scalar, then
    /// `astype` for other float dtypes (bf16 via `mlx_astype`, exactly as `init(bfloat16:)`).
    pub fn scalar_f32_as(v: f32, dtype: Dtype) -> Result<Array> {
        let s = Array::scalar_f32(v);
        if dtype == Dtype::Float32 { Ok(s) } else { crate::ops::astype(&s, dtype) }
    }

    pub fn from_i32(data: &[i32], shape: &[i32]) -> Array {
        init();
        Array(unsafe {
            sys::mlx_array_new_data(data.as_ptr().cast(), shape.as_ptr(), shape.len() as i32, Dtype::Int32.to_raw())
        })
    }

    pub fn from_u32(data: &[u32], shape: &[i32]) -> Array {
        init();
        Array(unsafe {
            sys::mlx_array_new_data(data.as_ptr().cast(), shape.as_ptr(), shape.len() as i32, Dtype::Uint32.to_raw())
        })
    }

    pub fn from_f32(data: &[f32], shape: &[i32]) -> Array {
        init();
        Array(unsafe {
            sys::mlx_array_new_data(data.as_ptr().cast(), shape.as_ptr(), shape.len() as i32, Dtype::Float32.to_raw())
        })
    }

    pub fn ndim(&self) -> usize {
        unsafe { sys::mlx_array_ndim(self.0) }
    }

    pub fn shape(&self) -> Vec<i32> {
        let n = self.ndim();
        if n == 0 {
            return Vec::new();
        }
        unsafe { std::slice::from_raw_parts(sys::mlx_array_shape(self.0), n).to_vec() }
    }

    /// `array.dim(axis)` with negative axes counted from the end.
    pub fn dim(&self, axis: isize) -> i32 {
        let shape = self.shape();
        let i = if axis < 0 { shape.len() as isize + axis } else { axis };
        shape[i as usize]
    }

    pub fn size(&self) -> usize {
        unsafe { sys::mlx_array_size(self.0) }
    }

    pub fn dtype(&self) -> Dtype {
        Dtype::from_raw(unsafe { sys::mlx_array_dtype(self.0) })
    }

    /// Evaluates this array (blocking).
    pub fn eval(&self) -> Result<()> {
        crate::ready()?;
        check(unsafe { sys::mlx_array_eval(self.0) }, "mlx_array_eval")
    }

    /// `array.item(Int.self)` for an int32 scalar (evaluates).
    pub fn item_i32(&self) -> Result<i32> {
        crate::ready()?;
        let mut v = 0i32;
        check(unsafe { sys::mlx_array_item_int32(&mut v, self.0) }, "mlx_array_item_int32")?;
        Ok(v)
    }

    pub fn item_u32(&self) -> Result<u32> {
        crate::ready()?;
        let mut v = 0u32;
        check(unsafe { sys::mlx_array_item_uint32(&mut v, self.0) }, "mlx_array_item_uint32")?;
        Ok(v)
    }

    pub fn item_f32(&self) -> Result<f32> {
        crate::ready()?;
        let mut v = 0f32;
        check(unsafe { sys::mlx_array_item_float32(&mut v, self.0) }, "mlx_array_item_float32")?;
        Ok(v)
    }

    /// Host copy of a float32 array (evaluates; converts other dtypes first).
    pub fn to_vec_f32(&self) -> Result<Vec<f32>> {
        let a = if self.dtype() == Dtype::Float32 { self.clone() } else { crate::ops::astype(self, Dtype::Float32)? };
        let a = crate::ops::contiguous(&a)?;
        a.eval()?;
        let p = unsafe { sys::mlx_array_data_float32(a.0) };
        Ok(unsafe { std::slice::from_raw_parts(p, a.size()) }.to_vec())
    }

    /// Host copy as int32 (evaluates; converts other dtypes first).
    pub fn to_vec_i32(&self) -> Result<Vec<i32>> {
        let a = if self.dtype() == Dtype::Int32 { self.clone() } else { crate::ops::astype(self, Dtype::Int32)? };
        let a = crate::ops::contiguous(&a)?;
        a.eval()?;
        let p = unsafe { sys::mlx_array_data_int32(a.0) };
        Ok(unsafe { std::slice::from_raw_parts(p, a.size()) }.to_vec())
    }
}

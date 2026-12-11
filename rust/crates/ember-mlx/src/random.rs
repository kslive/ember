//! `MLXRandom` subset: keys, split, categorical, and mlx-swift's `RandomState`.
use crate::{Array, Result, check, gpu, op, sys};

/// `MLXRandom.key(seed)`.
pub fn key(seed: u64) -> Result<Array> {
    op!(mlx_random_key(seed))
}

/// `MLXRandom.split(key:)` → (a, b).
pub fn split(key: &Array) -> Result<(Array, Array)> {
    crate::ready()?;
    let mut a = unsafe { sys::mlx_array_new() };
    let mut b = unsafe { sys::mlx_array_new() };
    let rc = unsafe { sys::mlx_random_split(&mut a, &mut b, key.as_raw(), gpu()) };
    let (a, b) = (Array::from_raw(a), Array::from_raw(b));
    check(rc, "mlx_random_split").map(|_| (a, b))
}

/// `categorical(logits, axis:, key:)`.
pub fn categorical(logits: &Array, axis: i32, key: &Array) -> Result<Array> {
    op!(mlx_random_categorical(logits.as_raw(), axis, key.as_raw(), gpu()))
}

/// Port of `MLXRandom.RandomState` (mlx-swift `State.swift`): `key(seed)`; every use splits the
/// key, keeps the first half and hands out the second (`next()`).
pub struct RandomState {
    state: Array,
}

impl RandomState {
    /// `RandomState(seed:)`.
    pub fn with_seed(seed: u64) -> Result<RandomState> {
        Ok(RandomState { state: key(seed)? })
    }

    /// `RandomState()`: seeded with `DispatchTime.now().uptimeNanoseconds`
    /// (`clock_gettime_nsec_np(CLOCK_UPTIME_RAW)`).
    pub fn from_uptime() -> Result<RandomState> {
        let now = unsafe { libc_uptime_nanos() };
        RandomState::with_seed(now)
    }

    /// `next()`.
    pub fn next_key(&mut self) -> Result<Array> {
        let (a, b) = split(&self.state)?;
        self.state = a;
        Ok(b)
    }
}

unsafe extern "C" {
    fn clock_gettime_nsec_np(clock_id: u32) -> u64;
}
const CLOCK_UPTIME_RAW: u32 = 8;

unsafe fn libc_uptime_nanos() -> u64 {
    unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
}

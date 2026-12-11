//! Unified logging (`os.Logger(subsystem:category:)`). Subsystem = flavor log subsystem
//! (`com.kslff.ember` / `com.kslff.ember.rs`); categories used by 1.7.1: `pipeline`, `live`,
//! `audio`, `mic`, `calldetect`, `launch`.
//!
//! Swift interpolations are almost all `privacy: .public`; the plain methods log public text,
//! the `*_private` variant redacts it like `privacy: .private`.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::sync::{LazyLock, Mutex};

use crate::flavor::identity;

unsafe extern "C" {
    fn ember_os_log_create(subsystem: *const c_char, category: *const c_char) -> *mut c_void;
    fn ember_os_log_public(log: *mut c_void, ty: u8, msg: *const c_char);
    fn ember_os_log_private(log: *mut c_void, ty: u8, msg: *const c_char);
}

/// `os_log_type_t`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Level {
    Default = 0x00,
    Info = 0x01,
    Debug = 0x02,
    Error = 0x10,
    Fault = 0x11,
}

/// A `Logger` for one category. Cheap to create (handles are cached per category, never freed
/// — os_log handles are immortal).
#[derive(Clone, Copy, Debug)]
pub struct Logger(usize);

static HANDLES: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

impl Logger {
    pub fn new(category: &str) -> Logger {
        let mut map = HANDLES.lock().unwrap_or_else(|e| e.into_inner());
        let h = *map.entry(category.to_owned()).or_insert_with(|| {
            let sub = cstr(identity().log_subsystem);
            let cat = cstr(category);
            // SAFETY: valid C strings; os_log_create copies them.
            unsafe { ember_os_log_create(sub.as_ptr(), cat.as_ptr()) as usize }
        });
        Logger(h)
    }

    pub fn log(&self, level: Level, msg: &str, public: bool) {
        let m = cstr(msg);
        // SAFETY: the handle came from os_log_create; the string outlives the call.
        unsafe {
            if public {
                ember_os_log_public(self.0 as *mut c_void, level as u8, m.as_ptr());
            } else {
                ember_os_log_private(self.0 as *mut c_void, level as u8, m.as_ptr());
            }
        }
    }

    /// `log.notice(...)` / `log.log(...)` (default level).
    pub fn notice(&self, msg: &str) {
        self.log(Level::Default, msg, true)
    }
    pub fn info(&self, msg: &str) {
        self.log(Level::Info, msg, true)
    }
    pub fn debug(&self, msg: &str) {
        self.log(Level::Debug, msg, true)
    }
    /// `log.warning(...)` is an alias of `error` in `os.Logger`.
    pub fn warning(&self, msg: &str) {
        self.log(Level::Error, msg, true)
    }
    pub fn error(&self, msg: &str) {
        self.log(Level::Error, msg, true)
    }
    pub fn fault(&self, msg: &str) {
        self.log(Level::Fault, msg, true)
    }
    pub fn error_private(&self, msg: &str) {
        self.log(Level::Error, msg, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_without_crashing() {
        let l = Logger::new("pipeline");
        l.info("ember-platform log test");
        l.error_private("secret");
        assert_eq!(Logger::new("pipeline").0, l.0);
    }
}

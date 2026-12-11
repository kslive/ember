//! Preferences backend for the ported `UserDefaults.standard` reads/writes.
//!
//! [`UserDefaultsPrefs`] delegates to `ember_platform::prefs` (NSUserDefaults with exact CF
//! types, ARCHITECTURE §4.2). [`MemoryPrefs`] mirrors the NSUserDefaults getter conversions
//! for tests. [`standard`] returns the process backend (NSUserDefaults) unless the current
//! thread runs inside [`with_backend`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

/// Typed preference store with NSUserDefaults semantics: a missing key is `None`, never `false`/`0`.
pub trait PrefsBackend: Send + Sync {
    fn contains(&self, key: &str) -> bool;
    fn remove(&self, key: &str);
    /// `object(forKey:) as? Bool`.
    fn bool(&self, key: &str) -> Option<bool>;
    fn set_bool(&self, key: &str, v: bool);
    /// `string(forKey:)` (numbers convert to their string form).
    fn string(&self, key: &str) -> Option<String>;
    fn set_string(&self, key: &str, v: &str);
    /// `None` if absent, else `double(forKey:)`.
    fn f64(&self, key: &str) -> Option<f64>;
    fn set_f64(&self, key: &str, v: f64);
    /// `None` if absent, else `integer(forKey:)`.
    fn i64(&self, key: &str) -> Option<i64>;
    fn set_i64(&self, key: &str, v: i64);
    /// `object(forKey:) as? Date`.
    fn date(&self, key: &str) -> Option<SystemTime>;
    fn set_date(&self, key: &str, v: SystemTime);
    fn data(&self, key: &str) -> Option<Vec<u8>>;
    fn set_data(&self, key: &str, v: &[u8]);
    fn strings(&self, key: &str) -> Option<Vec<String>>;
    fn set_strings(&self, key: &str, v: &[String]);

    /// `UserDefaults.integer(forKey:)` (0 when absent).
    fn integer(&self, key: &str) -> i64 {
        self.i64(key).unwrap_or(0)
    }
}

/// `UserDefaults.standard` (the bundle's domain) through `ember_platform::prefs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct UserDefaultsPrefs;

impl PrefsBackend for UserDefaultsPrefs {
    fn contains(&self, key: &str) -> bool {
        ember_platform::prefs::contains(key)
    }
    fn remove(&self, key: &str) {
        ember_platform::prefs::remove(key)
    }
    fn bool(&self, key: &str) -> Option<bool> {
        ember_platform::prefs::bool(key)
    }
    fn set_bool(&self, key: &str, v: bool) {
        ember_platform::prefs::set_bool(key, v)
    }
    fn string(&self, key: &str) -> Option<String> {
        ember_platform::prefs::string(key)
    }
    fn set_string(&self, key: &str, v: &str) {
        ember_platform::prefs::set_string(key, v)
    }
    fn f64(&self, key: &str) -> Option<f64> {
        ember_platform::prefs::f64(key)
    }
    fn set_f64(&self, key: &str, v: f64) {
        ember_platform::prefs::set_f64(key, v)
    }
    fn i64(&self, key: &str) -> Option<i64> {
        ember_platform::prefs::i64(key)
    }
    fn set_i64(&self, key: &str, v: i64) {
        ember_platform::prefs::set_i64(key, v)
    }
    fn date(&self, key: &str) -> Option<SystemTime> {
        ember_platform::prefs::date(key)
    }
    fn set_date(&self, key: &str, v: SystemTime) {
        ember_platform::prefs::set_date(key, v)
    }
    fn data(&self, key: &str) -> Option<Vec<u8>> {
        ember_platform::prefs::data(key)
    }
    fn set_data(&self, key: &str, v: &[u8]) {
        ember_platform::prefs::set_data(key, v)
    }
    fn strings(&self, key: &str) -> Option<Vec<String>> {
        ember_platform::prefs::strings(key)
    }
    fn set_strings(&self, key: &str, v: &[String]) {
        ember_platform::prefs::set_strings(key, v)
    }
}

/// A stored preference value (the plist types Ember writes).
#[derive(Clone, Debug, PartialEq)]
pub enum PrefValue {
    Bool(bool),
    String(String),
    F64(f64),
    I64(i64),
    Date(SystemTime),
    Data(Vec<u8>),
    Strings(Vec<String>),
}

/// In-memory backend with NSUserDefaults getter conversions (tests, tools).
#[derive(Debug, Default)]
pub struct MemoryPrefs {
    map: Mutex<HashMap<String, PrefValue>>,
}

impl MemoryPrefs {
    pub fn new() -> MemoryPrefs {
        MemoryPrefs::default()
    }

    /// Raw stored value (type inspection in tests).
    pub fn value(&self, key: &str) -> Option<PrefValue> {
        self.map.lock().unwrap().get(key).cloned()
    }

    fn put(&self, key: &str, v: PrefValue) {
        self.map.lock().unwrap().insert(key.to_string(), v);
    }
}

/// `-[NSString integerValue]`/`doubleValue`: leading whitespace, optional sign, digits; else 0.
fn leading_number(s: &str) -> f64 {
    let t = s.trim_start();
    let end = t
        .char_indices()
        .take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+')))
        .map(|(i, c)| i + c.len_utf8())
        .last()
        .unwrap_or(0);
    t[..end].parse().unwrap_or(0.0)
}

impl PrefsBackend for MemoryPrefs {
    fn contains(&self, key: &str) -> bool {
        self.map.lock().unwrap().contains_key(key)
    }
    fn remove(&self, key: &str) {
        self.map.lock().unwrap().remove(key);
    }
    fn bool(&self, key: &str) -> Option<bool> {
        match self.value(key)? {
            PrefValue::Bool(b) => Some(b),
            PrefValue::I64(0) => Some(false),
            PrefValue::I64(1) => Some(true),
            PrefValue::F64(0.0) => Some(false),
            PrefValue::F64(1.0) => Some(true),
            _ => None,
        }
    }
    fn set_bool(&self, key: &str, v: bool) {
        self.put(key, PrefValue::Bool(v))
    }
    fn string(&self, key: &str) -> Option<String> {
        match self.value(key)? {
            PrefValue::String(s) => Some(s),
            PrefValue::I64(i) => Some(i.to_string()),
            PrefValue::F64(f) => Some(f.to_string()),
            PrefValue::Bool(b) => Some(if b { "1" } else { "0" }.to_string()),
            _ => None,
        }
    }
    fn set_string(&self, key: &str, v: &str) {
        self.put(key, PrefValue::String(v.to_string()))
    }
    fn f64(&self, key: &str) -> Option<f64> {
        Some(match self.value(key)? {
            PrefValue::F64(f) => f,
            PrefValue::I64(i) => i as f64,
            PrefValue::Bool(b) => f64::from(u8::from(b)),
            PrefValue::String(s) => leading_number(&s),
            _ => 0.0,
        })
    }
    fn set_f64(&self, key: &str, v: f64) {
        self.put(key, PrefValue::F64(v))
    }
    fn i64(&self, key: &str) -> Option<i64> {
        Some(match self.value(key)? {
            PrefValue::I64(i) => i,
            PrefValue::F64(f) => f as i64,
            PrefValue::Bool(b) => i64::from(b),
            PrefValue::String(s) => leading_number(&s) as i64,
            _ => 0,
        })
    }
    fn set_i64(&self, key: &str, v: i64) {
        self.put(key, PrefValue::I64(v))
    }
    fn date(&self, key: &str) -> Option<SystemTime> {
        match self.value(key)? {
            PrefValue::Date(d) => Some(d),
            _ => None,
        }
    }
    fn set_date(&self, key: &str, v: SystemTime) {
        self.put(key, PrefValue::Date(v))
    }
    fn data(&self, key: &str) -> Option<Vec<u8>> {
        match self.value(key)? {
            PrefValue::Data(d) => Some(d),
            PrefValue::String(s) => Some(s.into_bytes()),
            _ => None,
        }
    }
    fn set_data(&self, key: &str, v: &[u8]) {
        self.put(key, PrefValue::Data(v.to_vec()))
    }
    fn strings(&self, key: &str) -> Option<Vec<String>> {
        match self.value(key)? {
            PrefValue::Strings(v) => Some(v),
            _ => None,
        }
    }
    fn set_strings(&self, key: &str, v: &[String]) {
        self.put(key, PrefValue::Strings(v.to_vec()))
    }
}

thread_local! {
    static OVERRIDE: RefCell<Vec<Arc<dyn PrefsBackend>>> = const { RefCell::new(Vec::new()) };
}

/// The `UserDefaults.standard` equivalent: NSUserDefaults, or the innermost [`with_backend`]
/// backend on this thread.
pub fn standard() -> Arc<dyn PrefsBackend> {
    static DEFAULTS: LazyLock<Arc<dyn PrefsBackend>> = LazyLock::new(|| Arc::new(UserDefaultsPrefs));
    OVERRIDE.with(|o| o.borrow().last().cloned()).unwrap_or_else(|| DEFAULTS.clone())
}

/// Runs `f` with `backend` as this thread's [`standard`] backend (tests, isolated tools).
pub fn with_backend<B: PrefsBackend + 'static, R>(backend: Arc<B>, f: impl FnOnce(&B) -> R) -> R {
    struct Pop;
    impl Drop for Pop {
        fn drop(&mut self) {
            OVERRIDE.with(|o| o.borrow_mut().pop());
        }
    }
    OVERRIDE.with(|o| o.borrow_mut().push(backend.clone()));
    let _pop = Pop;
    f(&backend)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_prefs_mirror_user_defaults_getters() {
        let p = MemoryPrefs::new();
        assert_eq!(p.bool("k"), None);
        p.set_i64("k", 1);
        assert_eq!(p.bool("k"), Some(true));
        p.set_i64("k", 2);
        assert_eq!(p.bool("k"), None);
        p.set_string("k", "true");
        assert_eq!(p.bool("k"), None);
        assert_eq!(p.integer("missing"), 0);
        p.set_string("n", " 42abc");
        assert_eq!(p.i64("n"), Some(42));
        p.set_i64("n", 5);
        assert_eq!(p.string("n").as_deref(), Some("5"));
    }

    #[test]
    fn with_backend_scopes_standard() {
        let a = Arc::new(MemoryPrefs::new());
        with_backend(a.clone(), |_| {
            standard().set_string("x", "1");
            let b = Arc::new(MemoryPrefs::new());
            with_backend(b, |b| {
                assert!(standard().string("x").is_none());
                assert!(b.string("x").is_none());
            });
            assert_eq!(standard().string("x").as_deref(), Some("1"));
        });
        assert_eq!(a.string("x").as_deref(), Some("1"));
    }
}

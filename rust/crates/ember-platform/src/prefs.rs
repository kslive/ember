//! `UserDefaults` with the exact CF value types Ember 1.7.1 writes (specs/08 §3).
//!
//! Domain: the flavor's bundle id (`com.kslff.ember` / `com.kslff.ember.rs`). Inside the app
//! bundle with that id this is `NSUserDefaults.standardUserDefaults` (same search list as
//! Swift `UserDefaults.standard`); outside it (tests, tools) a suite with the bundle id, so the
//! keys still land in the right plist. `EMBER_DEFAULTS_SUITE` overrides the domain (tests);
//! it may never name the installed Ember's domain.
//!
//! Type contract: Bool → CFBoolean, String → CFString, Double → CFNumber(double),
//! Int → CFNumber(SInt64), Date → CFDate, Data → CFData, `[String]` → CFArray of CFString.
//! "Missing" is `None`, distinct from `false` / `0` (Swift `(object(forKey:) as? Bool) ?? default`).

use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_foundation::{NSArray, NSBundle, NSData, NSDate, NSNumber, NSString, NSUserDefaults};

use crate::flavor::{Flavor, identity};

/// The installed Ember's defaults domain. Dev builds must never write it.
pub const PROD_DOMAIN: &str = "com.kslff.ember";

/// A defaults domain handle. `NSUserDefaults` is documented thread-safe.
pub struct Defaults {
    inner: Retained<NSUserDefaults>,
    domain: String,
}

// SAFETY: NSUserDefaults is thread-safe (Apple docs: "The UserDefaults class is thread-safe").
unsafe impl Send for Defaults {}
unsafe impl Sync for Defaults {}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn system_time_from_unix(secs: f64) -> SystemTime {
    if secs >= 0.0 {
        UNIX_EPOCH + Duration::from_secs_f64(secs)
    } else {
        UNIX_EPOCH - Duration::from_secs_f64(-secs)
    }
}

fn unix_from_system_time(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// Swift `as? Bool` on a bridged plist value: only an `NSNumber` whose value is exactly 0 or 1.
fn as_bool(obj: &AnyObject) -> Option<bool> {
    let n = obj.downcast_ref::<NSNumber>()?;
    let v = n.doubleValue();
    if v == 0.0 {
        Some(false)
    } else if v == 1.0 {
        Some(true)
    } else {
        None
    }
}

impl Defaults {
    /// A named domain (`UserDefaults(suiteName:)`). `None` when Foundation refuses the name
    /// (e.g. it equals the running bundle's own id — use [`standard`] then).
    pub fn suite(name: &str) -> Option<Defaults> {
        let inner = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&ns(name)))?;
        Some(Defaults { inner, domain: name.to_owned() })
    }

    /// Domain name these defaults persist to.
    pub fn domain(&self) -> &str {
        &self.domain
    }

    fn guard_write(&self) {
        assert!(
            !(identity().flavor == Flavor::Dev && self.domain == PROD_DOMAIN),
            "dev flavor must never write the installed Ember's defaults domain"
        );
    }

    fn object(&self, key: &str) -> Option<Retained<AnyObject>> {
        self.inner.objectForKey(&ns(key))
    }

    pub fn contains(&self, key: &str) -> bool {
        self.object(key).is_some()
    }

    pub fn remove(&self, key: &str) {
        self.guard_write();
        self.inner.removeObjectForKey(&ns(key));
    }

    /// `(object(forKey:) as? Bool)`.
    pub fn bool(&self, key: &str) -> Option<bool> {
        self.object(key).as_deref().and_then(as_bool)
    }

    /// `set(Bool, forKey:)` → CFBoolean.
    pub fn set_bool(&self, key: &str, v: bool) {
        self.guard_write();
        self.inner.setBool_forKey(v, &ns(key));
    }

    /// `string(forKey:)` (numbers are returned as their string value, like Foundation).
    pub fn string(&self, key: &str) -> Option<String> {
        self.inner.stringForKey(&ns(key)).map(|s| s.to_string())
    }

    /// `set(String, forKey:)` → CFString.
    pub fn set_string(&self, key: &str, v: &str) {
        self.guard_write();
        let s = ns(v);
        // SAFETY: NSString is a valid property-list object.
        unsafe { self.inner.setObject_forKey(Some(&s), &ns(key)) };
    }

    /// `None` when absent, else `double(forKey:)`.
    pub fn f64(&self, key: &str) -> Option<f64> {
        self.object(key)?;
        Some(self.inner.doubleForKey(&ns(key)))
    }

    /// `set(Double, forKey:)` → CFNumber(double).
    pub fn set_f64(&self, key: &str, v: f64) {
        self.guard_write();
        self.inner.setDouble_forKey(v, &ns(key));
    }

    /// `None` when absent, else `integer(forKey:)`.
    pub fn i64(&self, key: &str) -> Option<i64> {
        self.object(key)?;
        Some(self.inner.integerForKey(&ns(key)) as i64)
    }

    /// `set(Int, forKey:)` → CFNumber(SInt64).
    pub fn set_i64(&self, key: &str, v: i64) {
        self.guard_write();
        self.inner.setInteger_forKey(v as isize, &ns(key));
    }

    /// `object(forKey:) as? Date`.
    pub fn date(&self, key: &str) -> Option<SystemTime> {
        let obj = self.object(key)?;
        let d = obj.downcast_ref::<NSDate>()?;
        Some(system_time_from_unix(d.timeIntervalSince1970()))
    }

    /// `set(Date, forKey:)` → CFDate (plist `<date>`).
    pub fn set_date(&self, key: &str, v: SystemTime) {
        self.guard_write();
        let d = NSDate::dateWithTimeIntervalSince1970(unix_from_system_time(v));
        // SAFETY: NSDate is a valid property-list object.
        unsafe { self.inner.setObject_forKey(Some(&d), &ns(key)) };
    }

    /// `data(forKey:)`.
    pub fn data(&self, key: &str) -> Option<Vec<u8>> {
        self.inner.dataForKey(&ns(key)).map(|d| d.to_vec())
    }

    /// `set(Data, forKey:)` → CFData.
    pub fn set_data(&self, key: &str, v: &[u8]) {
        self.guard_write();
        let d = NSData::with_bytes(v);
        // SAFETY: NSData is a valid property-list object.
        unsafe { self.inner.setObject_forKey(Some(&d), &ns(key)) };
    }

    /// `stringArray(forKey:)`.
    pub fn strings(&self, key: &str) -> Option<Vec<String>> {
        let arr = self.inner.stringArrayForKey(&ns(key))?;
        Some(arr.iter().map(|s| s.to_string()).collect())
    }

    /// `set([String], forKey:)` → CFArray of CFString.
    pub fn set_strings(&self, key: &str, v: &[String]) {
        self.guard_write();
        let items: Vec<Retained<NSString>> = v.iter().map(|s| ns(s)).collect();
        let arr = NSArray::from_retained_slice(&items);
        // SAFETY: NSArray of NSString is a valid property-list object.
        unsafe { self.inner.setObject_forKey(Some(&arr), &ns(key)) };
    }

    /// Flushes pending writes to cfprefsd (`synchronize`). Not needed in the app; used by
    /// short-lived tools before exit.
    pub fn synchronize(&self) -> bool {
        self.inner.synchronize()
    }

    /// Copies one raw value (any plist type, CF type preserved) from `src` into this domain.
    /// Returns false when `src` has no value for `key`.
    pub fn copy_value_from(&self, src: &Defaults, key: &str) -> bool {
        self.guard_write();
        let Some(obj) = src.object(key) else { return false };
        // SAFETY: the value came out of a defaults domain, so it is a property-list object.
        unsafe { self.inner.setObject_forKey(Some(&obj), &ns(key)) };
        true
    }
}

/// Keys of a domain's persistent (on-disk) dictionary, read-only (`persistentDomain(forName:)`).
/// Empty when the domain does not exist.
pub fn persistent_domain_keys(domain: &str) -> Vec<String> {
    let d = NSUserDefaults::standardUserDefaults();
    let Some(dict) = d.persistentDomainForName(&ns(domain)) else { return Vec::new() };
    let mut keys: Vec<String> = dict.allKeys().iter().map(|k| k.to_string()).collect();
    keys.sort();
    keys
}

/// Copies every value of the persistent domain `src` (read-only `persistentDomain(forName:)`)
/// for which `keep(key)` is true into `dst`, preserving each value's CF type. Returns the
/// copied keys (sorted). Writing `com.kslff.ember` is refused in dev builds.
pub fn copy_persistent_domain(src: &str, dst: &Defaults, keep: &dyn Fn(&str) -> bool) -> Vec<String> {
    dst.guard_write();
    let d = NSUserDefaults::standardUserDefaults();
    let Some(dict) = d.persistentDomainForName(&ns(src)) else { return Vec::new() };
    let mut copied = Vec::new();
    for key in dict.allKeys().iter() {
        let k = key.to_string();
        if !keep(&k) {
            continue;
        }
        let Some(v) = dict.objectForKey(&key) else { continue };
        // SAFETY: the value came out of a defaults domain, so it is a property-list object.
        unsafe { dst.inner.setObject_forKey(Some(&v), &key) };
        copied.push(k);
    }
    copied.sort();
    copied
}

fn resolve_standard() -> Defaults {
    let want = identity().bundle_id;
    if let Ok(over) = std::env::var("EMBER_DEFAULTS_SUITE")
        && !over.is_empty()
    {
        assert!(over != PROD_DOMAIN || identity().flavor == Flavor::Prod, "EMBER_DEFAULTS_SUITE must not be {PROD_DOMAIN}");
        return Defaults::suite(&over).expect("EMBER_DEFAULTS_SUITE suite");
    }
    domain(want)
}

/// The defaults of `name`: `standardUserDefaults` when `name` is the running bundle's own id
/// (Foundation refuses a suite named like the main bundle), else a suite. Used by helpers that
/// pick the flavor at run time (ember-mcp reads the app's domain from inside its bundle).
pub fn domain(name: &str) -> Defaults {
    let running = NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string());
    if running.as_deref() == Some(name) {
        return Defaults { inner: NSUserDefaults::standardUserDefaults(), domain: name.to_owned() };
    }
    Defaults::suite(name).unwrap_or_else(|| Defaults {
        inner: NSUserDefaults::standardUserDefaults(),
        domain: name.to_owned(),
    })
}

/// The app's defaults (`UserDefaults.standard` of the flavor).
pub fn standard() -> &'static Defaults {
    static STD: LazyLock<Defaults> = LazyLock::new(resolve_standard);
    &STD
}

pub fn contains(key: &str) -> bool {
    standard().contains(key)
}
pub fn remove(key: &str) {
    standard().remove(key)
}
pub fn bool(key: &str) -> Option<bool> {
    standard().bool(key)
}
pub fn set_bool(key: &str, v: bool) {
    standard().set_bool(key, v)
}
pub fn string(key: &str) -> Option<String> {
    standard().string(key)
}
pub fn set_string(key: &str, v: &str) {
    standard().set_string(key, v)
}
pub fn f64(key: &str) -> Option<f64> {
    standard().f64(key)
}
pub fn set_f64(key: &str, v: f64) {
    standard().set_f64(key, v)
}
pub fn i64(key: &str) -> Option<i64> {
    standard().i64(key)
}
pub fn set_i64(key: &str, v: i64) {
    standard().set_i64(key, v)
}
pub fn date(key: &str) -> Option<SystemTime> {
    standard().date(key)
}
pub fn set_date(key: &str, v: SystemTime) {
    standard().set_date(key, v)
}
pub fn data(key: &str) -> Option<Vec<u8>> {
    standard().data(key)
}
pub fn set_data(key: &str, v: &[u8]) {
    standard().set_data(key, v)
}
pub fn strings(key: &str) -> Option<Vec<String>> {
    standard().strings(key)
}
pub fn set_strings(key: &str, v: &[String]) {
    standard().set_strings(key, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUITE: &str = "com.kslff.ember.rs.platform-tests";

    #[test]
    fn types_roundtrip_and_missing_is_none() {
        let d = Defaults::suite(SUITE).unwrap();
        for k in ["b", "s", "f", "i", "t", "d", "a"] {
            d.remove(k);
        }
        assert_eq!(d.bool("b"), None);
        d.set_bool("b", false);
        assert_eq!(d.bool("b"), Some(false));
        d.set_string("s", "ru");
        assert_eq!(d.string("s").as_deref(), Some("ru"));
        assert_eq!(d.bool("s"), None, "a string is not a Bool for `as? Bool`");
        d.set_f64("f", 266.5);
        assert_eq!(d.f64("f"), Some(266.5));
        d.set_i64("i", 5);
        assert_eq!(d.i64("i"), Some(5));
        let t = UNIX_EPOCH + Duration::from_millis(1_765_000_000_250);
        d.set_date("t", t);
        let back = d.date("t").unwrap();
        assert!(unix_from_system_time(back) - unix_from_system_time(t) < 1e-3);
        assert_eq!(d.date("s"), None);
        d.set_data("d", &[1, 2, 3]);
        assert_eq!(d.data("d"), Some(vec![1, 2, 3]));
        d.set_strings("a", &["x".into(), "y".into()]);
        assert_eq!(d.strings("a"), Some(vec!["x".to_string(), "y".to_string()]));
        assert!(d.synchronize());
        for k in ["b", "s", "f", "i", "t", "d", "a"] {
            d.remove(k);
        }
        assert!(!d.contains("b"));
    }
}

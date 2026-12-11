//! Hardware facts: IOPlatformUUID (secret-key derivation), physical memory, thermal state, and
//! whether the Mac is Apple Silicon.

use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::sync::LazyLock;

use objc2_core_foundation::{CFRetained, CFString, CFType};
use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState};

type MachPort = u32;
type IoObject = u32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    static kIOMainPortDefault: MachPort;
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(main_port: MachPort, matching: *mut c_void) -> IoObject;
    fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: &CFString,
        allocator: *const c_void,
        options: u32,
    ) -> Option<std::ptr::NonNull<CFType>>;
    fn IOObjectRelease(object: IoObject) -> i32;
}

/// Fallback of `SecretStore.deviceUUID()` when the registry lookup fails.
pub const NO_IOREG: &str = "ember-no-ioreg";

/// `IOPlatformUUID` exactly as `SecretStore.deviceUUID()` reads it (SecretStore.swift:121-131):
/// `IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOPlatformExpertDevice"))`,
/// then `IORegistryEntryCreateCFProperty(entry, "IOPlatformUUID")` as String; on any failure the
/// literal `"ember-no-ioreg"`.
pub fn platform_uuid() -> String {
    // SAFETY: plain IOKit calls; IOServiceGetMatchingService consumes the matching dictionary,
    // the property is returned +1 and wrapped in CFRetained, the entry is released.
    unsafe {
        let matching = IOServiceMatching(c"IOPlatformExpertDevice".as_ptr());
        if matching.is_null() {
            return NO_IOREG.to_owned();
        }
        let entry = IOServiceGetMatchingService(kIOMainPortDefault, matching);
        if entry == 0 {
            return NO_IOREG.to_owned();
        }
        let key = CFString::from_static_str("IOPlatformUUID");
        let prop = IORegistryEntryCreateCFProperty(entry, &key, std::ptr::null(), 0);
        IOObjectRelease(entry);
        let Some(prop) = prop else { return NO_IOREG.to_owned() };
        let prop: CFRetained<CFType> = CFRetained::from_raw(prop);
        match prop.downcast_ref::<CFString>() {
            Some(s) => s.to_string(),
            None => NO_IOREG.to_owned(),
        }
    }
}

/// `ProcessInfo.processInfo.physicalMemory` (bytes).
pub fn physical_memory() -> u64 {
    NSProcessInfo::processInfo().physicalMemory()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThermalState {
    Nominal,
    Fair,
    Serious,
    Critical,
}

/// `ProcessInfo.processInfo.thermalState`.
pub fn thermal_state() -> ThermalState {
    match NSProcessInfo::processInfo().thermalState() {
        NSProcessInfoThermalState::Fair => ThermalState::Fair,
        NSProcessInfoThermalState::Serious => ThermalState::Serious,
        NSProcessInfoThermalState::Critical => ThermalState::Critical,
        _ => ThermalState::Nominal,
    }
}

thread_local! {
    static APPLE_SILICON_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// `sysctlbyname("hw.optional.arm64") == 1` (Intel Macs report 0 or lack the key).
static MACHINE_IS_APPLE_SILICON: LazyLock<bool> = LazyLock::new(|| {
    let mut value: i32 = 0;
    let mut size = std::mem::size_of::<i32>();
    // SAFETY: NUL-terminated name; `value`/`size` describe a valid 4-byte buffer; no new value is set.
    let rc = unsafe {
        libc::sysctlbyname(c"hw.optional.arm64".as_ptr(), (&raw mut value).cast(), &mut size, std::ptr::null_mut(), 0)
    };
    rc == 0 && value == 1
});

/// The MACHINE is Apple Silicon. Unlike the app's own architecture this is also true for the
/// x86_64 slice running under Rosetta, where arm64 helper binaries (TinyASR) still run natively.
/// The innermost [`with_apple_silicon`] on this thread wins (tests).
pub fn is_apple_silicon() -> bool {
    APPLE_SILICON_OVERRIDE.with(Cell::get).unwrap_or(*MACHINE_IS_APPLE_SILICON)
}

/// Runs `f` with [`is_apple_silicon`] pinned to `value` on this thread (tests of the Intel paths).
pub fn with_apple_silicon<R>(value: bool, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            APPLE_SILICON_OVERRIDE.with(|o| o.set(self.0));
        }
    }
    let _restore = Restore(APPLE_SILICON_OVERRIDE.with(|o| o.replace(Some(value))));
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_shape_matches_ioreg() {
        let u = platform_uuid();
        assert_eq!(u.len(), 36, "uppercase hyphenated UUID");
        assert_eq!(u, u.to_uppercase());
        let out = std::process::Command::new("/usr/sbin/ioreg").args(["-rd1", "-c", "IOPlatformExpertDevice"]).output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains(&format!("\"IOPlatformUUID\" = \"{u}\"")));
        assert!(physical_memory() > 1 << 30);
        let _ = thermal_state();
    }

    #[test]
    fn apple_silicon_matches_sysctl_and_override_nests() {
        let out = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.optional.arm64"]).output().unwrap();
        let machine = String::from_utf8_lossy(&out.stdout).trim() == "1";
        assert_eq!(is_apple_silicon(), machine);
        with_apple_silicon(false, || {
            assert!(!is_apple_silicon());
            with_apple_silicon(true, || assert!(is_apple_silicon()));
            assert!(!is_apple_silicon());
            let other_thread = std::thread::spawn(is_apple_silicon).join().unwrap();
            assert_eq!(other_thread, machine, "the override is per thread");
        });
        assert_eq!(is_apple_silicon(), machine);
    }
}

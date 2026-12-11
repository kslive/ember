//! swift-transformers `HubApi.NetworkMonitor` (Hub/HubApi.swift:761-810): a process-wide `NWPathMonitor`
//! whose latest path decides `shouldUseOfflineMode() = !isConnected || isExpensive || isConstrained`.
//! Like Swift, the state starts "not connected" until the first path update arrives.

use std::ffi::{c_char, c_void};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
    fn nw_path_monitor_set_update_handler(
        monitor: *mut c_void,
        handler: &block2::Block<dyn Fn(*mut c_void)>,
    );
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_get_status(path: *mut c_void) -> i32;
    fn nw_path_is_expensive(path: *mut c_void) -> bool;
    fn nw_path_is_constrained(path: *mut c_void) -> bool;
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
}

/// `nw_path_status_satisfied`.
const NW_PATH_STATUS_SATISFIED: i32 = 1;

static IS_CONNECTED: AtomicBool = AtomicBool::new(false);
static IS_EXPENSIVE: AtomicBool = AtomicBool::new(false);
static IS_CONSTRAINED: AtomicBool = AtomicBool::new(false);

/// `NetworkMonitor.shared` — created once and kept for the rest of the process (Swift static).
static MONITOR: LazyLock<()> = LazyLock::new(|| unsafe {
    let monitor = nw_path_monitor_create();
    let queue = dispatch_queue_create(c"HubApi.NetworkMonitor".as_ptr(), std::ptr::null());
    nw_path_monitor_set_queue(monitor, queue);
    let handler = RcBlock::new(|path: *mut c_void| {
        IS_CONNECTED.store(
            nw_path_get_status(path) == NW_PATH_STATUS_SATISFIED,
            Ordering::SeqCst,
        );
        IS_EXPENSIVE.store(nw_path_is_expensive(path), Ordering::SeqCst);
        IS_CONSTRAINED.store(nw_path_is_constrained(path), Ordering::SeqCst);
    });
    nw_path_monitor_set_update_handler(monitor, &handler);
    nw_path_monitor_start(monitor);
    // `monitor`, `queue` and the handler copy are intentionally never released (process lifetime).
});

/// `NetworkMonitor.shared.startMonitoring()` — called from every `HubApi.init`.
pub(crate) fn start_monitoring() {
    LazyLock::force(&MONITOR);
}

/// `NetworkStateActor.shouldUseOfflineMode()`.
pub(crate) fn should_use_offline_mode() -> bool {
    if std::env::var("CI_DISABLE_NETWORK_MONITOR").as_deref() == Ok("1") {
        return false;
    }
    !IS_CONNECTED.load(Ordering::SeqCst)
        || IS_EXPENSIVE.load(Ordering::SeqCst)
        || IS_CONSTRAINED.load(Ordering::SeqCst)
}

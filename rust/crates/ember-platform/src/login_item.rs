//! Port of `Core/Integrations/LaunchAtLogin.swift`: login item via `SMAppService.mainApp`.
//! The system is the single source of truth (no UserDefaults mirror besides the app's one-shot
//! `ember.launchAtLoginDefaulted`).

use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::log::Logger;

fn status() -> SMAppServiceStatus {
    // SAFETY: plain ServiceManagement calls.
    unsafe { SMAppService::mainAppService().status() }
}

/// `SMAppService.mainApp.status == .enabled`.
pub fn is_enabled() -> bool {
    status() == SMAppServiceStatus::Enabled
}

/// `status == .requiresApproval` (registration deferred until approved in System Settings).
pub fn needs_approval() -> bool {
    status() == SMAppServiceStatus::RequiresApproval
}

/// Registers/unregisters and returns the ACTUAL state afterwards. Failures are logged to the
/// `launch` category (`launch-at-login register|unregister failed: <error>`).
pub fn set_enabled(on: bool) -> bool {
    // SAFETY: plain ServiceManagement calls.
    let res = unsafe {
        let svc = SMAppService::mainAppService();
        if on { svc.registerAndReturnError() } else { svc.unregisterAndReturnError() }
    };
    if let Err(e) = res {
        let verb = if on { "register" } else { "unregister" };
        Logger::new("launch").error(&format!("launch-at-login {verb} failed: {}", e.localizedDescription()));
    }
    is_enabled()
}

/// `SMAppService.openSystemSettingsLoginItems()`.
pub fn open_system_settings() {
    // SAFETY: plain ServiceManagement call.
    unsafe { SMAppService::openSystemSettingsLoginItems() }
}

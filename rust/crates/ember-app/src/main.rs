//! Ember (Rust port of Ember 1.7.1). Entry point.

mod app;
#[cfg(not(feature = "prod"))]
mod bench;
#[cfg(not(feature = "prod"))]
mod dev;
#[cfg(not(feature = "prod"))]
mod qa;

use std::io::Write;

fn main() {
    install_panic_hook();
    app::run()
}

/// A panic must look like a Swift crash: logged (os_log `panic` category + `~/Library/Logs/<dir>/
/// panic.log`) and then `abort()`, so macOS writes a crash report instead of the process exiting
/// quietly with status 101. Panics inside an ember-ui AppKit entry point that contains them
/// (`ember_ui::guard::contain`) are only logged; the entry point recovers.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string panic payload>".into());
        let location = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("<unnamed>");
        let backtrace = std::backtrace::Backtrace::force_capture();
        let report = format!("panic on thread '{thread}' at {location}: {msg}\n{backtrace}");
        ember_platform::log::Logger::new("panic").log(ember_platform::log::Level::Fault, &report, true);
        eprintln!("{report}");
        if let Some(home) = std::env::var_os("HOME") {
            let dir = std::path::Path::new(&home).join("Library/Logs").join(ember_platform::flavor::identity().dir_name);
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("panic.log")) {
                let _ = writeln!(f, "--- {:?}\n{report}", std::time::SystemTime::now());
            }
        }
        if ember_ui::guard::is_containing() {
            return;
        }
        std::process::abort();
    }));
}

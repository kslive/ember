//! Directory watcher with the semantics the Swift app uses for the Templates folder
//! (TemplateStore.swift:50-67) and the export folder of the open summary
//! (SummaryEditorModel.swift:121-132): `open(dir, O_EVTONLY)` + a vnode source with event mask
//! `.write` (entries added / removed / renamed — incl. atomic rename-replace of a file inside);
//! every event cancels and re-arms a debounce work item (0.3 s in both users), whose expiry
//! calls the handler. Content-only writes to an existing file in place do not change the
//! directory and are not reported (same as Swift).
//!
//! Rust: `kqueue` `EVFILT_VNODE` / `NOTE_WRITE` on the directory fd, serviced by one thread per
//! watcher; dropping the watcher stops the thread and closes the fd (the Swift cancel handler).

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dispatch2::MainThreadBound;
use objc2::MainThreadMarker;

pub struct DirWatcher {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Main-bound handler kept here so its last reference drops with the watcher (on the main
    /// thread) after the worker joined — never on the worker while main waits in `join`.
    _keep: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

const POLL: Duration = Duration::from_millis(100);

fn kevent_wait(kq: i32, timeout: Duration) -> std::io::Result<bool> {
    let ts = libc::timespec { tv_sec: timeout.as_secs() as _, tv_nsec: timeout.subsec_nanos() as _ };
    // SAFETY: zeroed kevent is a valid out buffer.
    let mut ev: libc::kevent = unsafe { std::mem::zeroed() };
    // SAFETY: valid kqueue fd and buffers.
    let n = unsafe { libc::kevent(kq, std::ptr::null(), 0, &mut ev, 1, &ts) };
    if n < 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(e);
    }
    Ok(n > 0)
}

impl DirWatcher {
    /// Watches `dir`; `handler` runs on the watcher thread `debounce` after the last event.
    /// `None` when the directory can't be opened (Swift: `guard fd >= 0 else { return }`).
    pub fn new(dir: &Path, debounce: Duration, handler: impl Fn() + Send + 'static) -> Option<DirWatcher> {
        let path = CString::new(dir.as_os_str().as_bytes()).ok()?;
        // SAFETY: valid C string.
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_EVTONLY) };
        if fd < 0 {
            return None;
        }
        // SAFETY: plain syscall.
        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            // SAFETY: fd is ours.
            unsafe { libc::close(fd) };
            return None;
        }
        let change = libc::kevent {
            ident: fd as usize,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_WRITE,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: registering one change on our kqueue.
        let rc = unsafe { libc::kevent(kq, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if rc < 0 {
            // SAFETY: fds are ours.
            unsafe {
                libc::close(kq);
                libc::close(fd);
            }
            return None;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("ember-dirwatch".into())
            .spawn(move || {
                let mut deadline: Option<Instant> = None;
                while !stop2.load(Ordering::SeqCst) {
                    let wait = match deadline {
                        Some(d) => d.saturating_duration_since(Instant::now()).min(POLL),
                        None => POLL,
                    };
                    match kevent_wait(kq, wait) {
                        Ok(true) => deadline = Some(Instant::now() + debounce),
                        Ok(false) => {}
                        Err(_) => break,
                    }
                    if let Some(d) = deadline
                        && Instant::now() >= d
                    {
                        deadline = None;
                        if !stop2.load(Ordering::SeqCst) {
                            handler();
                        }
                    }
                }
                // SAFETY: fds are owned by this thread now.
                unsafe {
                    libc::close(kq);
                    libc::close(fd);
                }
            })
            .ok()?;
        Some(DirWatcher { stop, thread: Some(thread), _keep: None })
    }

    /// Like [`DirWatcher::new`] but `handler` runs on the main thread (the Swift sources use
    /// `queue: .main` + `DispatchQueue.main.asyncAfter`). Must be created on the main thread.
    pub fn on_main(dir: &Path, debounce: Duration, handler: impl Fn() + 'static, mtm: MainThreadMarker) -> Option<DirWatcher> {
        let bound = Arc::new(MainThreadBound::new(handler, mtm));
        let keep = bound.clone();
        let mut w = DirWatcher::new(dir, debounce, move || {
            let b = bound.clone();
            crate::main_thread::run_on_main(move || {
                if let Some(mtm) = MainThreadMarker::new() {
                    (b.get(mtm))();
                }
            });
        })?;
        w._keep = Some(keep);
        Some(w)
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            // Don't join from inside the handler (dropping the watcher from its own callback).
            if t.thread().id() != std::thread::current().id() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn debounced_events_for_add_and_atomic_replace() {
        let dir = std::env::temp_dir().join(format!("ember-fswatch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let w = DirWatcher::new(&dir, Duration::from_millis(300), move || {
            h.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        // A burst of changes → one debounced call.
        for i in 0..5 {
            std::fs::write(dir.join(format!("f{i}.md")), "x").unwrap();
            std::thread::sleep(Duration::from_millis(30));
        }
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        // Atomic replace (write temp + rename over) is a directory write.
        std::fs::write(dir.join(".tmp"), "y").unwrap();
        std::fs::rename(dir.join(".tmp"), dir.join("f0.md")).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

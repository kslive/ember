//! Port of `Services/CallDetect/Sources/CallDetectService.swift`: detects when another process
//! starts/stops using audio input (a call) by polling the CoreAudio process list every second.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use objc2_app_kit::NSRunningApplication;
use objc2_core_audio::{kAudioHardwarePropertyProcessObjectList, kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyPID};

use crate::devices::{SYSTEM_OBJECT, get_id_list, get_pod, global};

pub type Pid = libc::pid_t;

/// Production start debounce (ticks of sustained input with pid continuity).
pub const START_DEBOUNCE_SECONDS: u32 = 3;
/// Production stop debounce (ticks of sustained inactivity).
pub const STOP_DEBOUNCE_SECONDS: u32 = 8;
/// Poll period.
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);
/// App rule (AppModel.swift `phantomAutoSeconds`): a detector-ended auto session shorter than
/// this (engine `elapsed`) is discarded with `toast.autoDiscarded`.
pub const PHANTOM_AUTO_SECONDS: f64 = 25.0;

/// Debounce counters (`CallDetectState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallDetectState {
    pub active_seconds: u32,
    pub inactive_seconds: u32,
    pub auto_session: bool,
    /// True after the first observed inactive tick; no auto-start before that.
    pub armed: bool,
    /// Pids carrying the current active run (pid continuity).
    pub active_pids: BTreeSet<Pid>,
}

/// What a tick decided (`CallDetectEvent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallDetectEvent {
    None,
    Start,
    End,
}

/// Notifications for the app. Delivered on the detector thread — hop to main.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallEvent {
    /// `callActive` changed (published; UI only).
    CallActive(bool),
    /// `onCallStart` — app: if not recording-active → `startRecording(auto: true)`.
    CallStart,
    /// `onCallEnd` — app: only if recording-active AND autoStarted → stop with
    /// `discardIfPhantom` (elapsed < [`PHANTOM_AUTO_SECONDS`] → discard).
    CallEnd,
}

pub type OnCallEvent = Arc<dyn Fn(CallEvent) + Send + Sync>;

struct Inner {
    state: Mutex<CallDetectState>,
    call_active: AtomicBool,
    on_event: Mutex<Option<OnCallEvent>>,
    /// Timer generation; 0 bit pattern unused. `running` = a ticker owns the current gen.
    timer_gen: AtomicU64,
    running: AtomicBool,
}

/// Clone + Send + Sync handle (`CallDetectService`).
#[derive(Clone)]
pub struct CallDetectService {
    inner: Arc<Inner>,
}

impl Default for CallDetectService {
    fn default() -> Self {
        Self::new()
    }
}

impl CallDetectService {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(CallDetectState::default()),
                call_active: AtomicBool::new(false),
                on_event: Mutex::new(None),
                timer_gen: AtomicU64::new(0),
                running: AtomicBool::new(false),
            }),
        }
    }

    pub fn set_on_event(&self, f: Option<OnCallEvent>) {
        *self.inner.on_event.lock().unwrap() = f;
    }

    pub fn call_active(&self) -> bool {
        self.inner.call_active.load(Ordering::SeqCst)
    }

    /// Idempotent. Ticks every 1 s on a dedicated thread (Swift: `.common` run-loop mode timer,
    /// i.e. keeps ticking while menus are open).
    pub fn start(&self) {
        if self.inner.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let my_gen = self.inner.timer_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let weak = Arc::downgrade(&self.inner);
        std::thread::Builder::new()
            .name("calldetect".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(TICK_INTERVAL);
                    let Some(inner) = weak.upgrade() else { return };
                    if inner.timer_gen.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    objc2::rc::autoreleasepool(|_| CallDetectService { inner }.tick());
                }
            })
            .expect("spawn calldetect");
    }

    pub fn stop(&self) {
        self.inner.timer_gen.fetch_add(1, Ordering::SeqCst);
        self.inner.running.store(false, Ordering::SeqCst);
    }

    fn emit(&self, e: CallEvent) {
        let f = self.inner.on_event.lock().unwrap().clone();
        if let Some(f) = f {
            f(e);
        }
    }

    fn who(pids: &BTreeSet<Pid>) -> String {
        pids.iter().map(|&p| format!("{p}:{}", Self::process_name(p))).collect::<Vec<_>>().join(" ")
    }

    fn tick(&self) {
        let pids = Self::external_input_pids();
        let active = !pids.is_empty();
        if self.inner.call_active.swap(active, Ordering::SeqCst) != active {
            self.emit(CallEvent::CallActive(active));
        }
        let event = {
            let mut st = self.inner.state.lock().unwrap();
            if active && st.active_seconds == 0 {
                crate::logger("calldetect").info(&format!("input rising edge: {}", Self::who(&pids)));
            }
            let (next, event) = Self::step(&st, &pids, START_DEBOUNCE_SECONDS, STOP_DEBOUNCE_SECONDS);
            *st = next;
            event
        };
        match event {
            CallDetectEvent::Start => {
                crate::logger("calldetect").info(&format!("call START triggered by: {}", Self::who(&pids)));
                self.emit(CallEvent::CallStart);
            }
            CallDetectEvent::End => {
                crate::logger("calldetect").info("call END (sustained inactivity)");
                self.emit(CallEvent::CallEnd);
            }
            CallDetectEvent::None => {}
        }
    }

    /// Pure debounce state machine (CallDetectService.swift:99-123).
    pub fn step(
        s: &CallDetectState,
        active_pids: &BTreeSet<Pid>,
        start_debounce: u32,
        stop_debounce: u32,
    ) -> (CallDetectState, CallDetectEvent) {
        let mut st = s.clone();
        let mut event = CallDetectEvent::None;
        if !active_pids.is_empty() {
            let continues = st.active_seconds == 0 || !st.active_pids.is_disjoint(active_pids);
            st.active_seconds = if continues { st.active_seconds + 1 } else { 1 };
            st.active_pids = active_pids.clone();
            st.inactive_seconds = 0;
            if st.armed && st.active_seconds >= start_debounce && !st.auto_session {
                st.auto_session = true;
                event = CallDetectEvent::Start;
            }
        } else {
            st.armed = true;
            st.active_seconds = 0;
            st.active_pids.clear();
            st.inactive_seconds += 1;
            if st.auto_session && st.inactive_seconds >= stop_debounce {
                st.auto_session = false;
                event = CallDetectEvent::End;
            }
        }
        (st, event)
    }

    /// Pids of all other live processes currently capturing audio input
    /// (CallDetectService.swift:126-178).
    pub fn external_input_pids() -> BTreeSet<Pid> {
        let self_pid = std::process::id() as Pid;
        let mut pids = BTreeSet::new();
        for proc_obj in get_id_list(SYSTEM_OBJECT, &global(kAudioHardwarePropertyProcessObjectList)) {
            match get_pod(proc_obj, &global(kAudioProcessPropertyIsRunningInput), 0u32) {
                Some(r) if r != 0 => {}
                _ => continue,
            }
            let Some(pid) = get_pod(proc_obj, &global(kAudioProcessPropertyPID), 0 as Pid) else { continue };
            if pid == self_pid || pid <= 0 || !Self::is_process_alive(pid) {
                continue;
            }
            if Self::is_own_app(pid) || Self::is_speech_daemon(pid) || Self::is_helper(pid) {
                continue;
            }
            pids.insert(pid);
        }
        pids
    }

    fn bundle_id(pid: Pid) -> Option<String> {
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .and_then(|a| a.bundleIdentifier())
            .map(|s| s.to_string())
    }

    /// Other instance of this app. Prod: bundle id == `com.kslff.ember` (Swift
    /// `Bundle.main.bundleIdentifier`); dev: any bundle id starting with `com.kslff.ember`.
    fn is_own_app(pid: Pid) -> bool {
        let Some(bid) = Self::bundle_id(pid) else { return false };
        Self::ignores_bundle_id(&bid)
    }

    /// Flavor ignore rule (`ember_platform::flavor::identity()`).
    pub fn ignores_bundle_id(bundle_id: &str) -> bool {
        let id = ember_platform::flavor::identity();
        match id.call_detect_ignore_bundle_prefix {
            Some(prefix) => bundle_id.starts_with(prefix),
            None => bundle_id == id.bundle_id,
        }
    }

    /// Speech/accessibility daemons (Siri announce, dictation, Sound Recognition).
    pub const SPEECH_DAEMON_NAMES: [&str; 5] =
        ["corespeechd", "assistantd", "heard", "localspeechrecognitiond", "siriactationd"];

    fn is_speech_daemon(pid: Pid) -> bool {
        Self::is_speech_daemon_name(&Self::process_name(pid))
    }

    pub fn is_speech_daemon_name(name: &str) -> bool {
        Self::SPEECH_DAEMON_NAMES.contains(&name.to_lowercase().as_str())
    }

    /// Empty by design — never add "ember" (would suppress unrelated apps).
    const HELPER_FRAGMENTS: [&str; 0] = [];

    fn is_helper(pid: Pid) -> bool {
        if Self::HELPER_FRAGMENTS.is_empty() {
            return false;
        }
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return false };
        let name = app
            .bundleIdentifier()
            .or_else(|| app.localizedName())
            .map(|s| s.to_string())
            .unwrap_or_default()
            .to_lowercase();
        Self::HELPER_FRAGMENTS.iter().any(|f| name.contains(f))
    }

    /// `proc_name` (buffer 4·MAXCOMLEN), else `NSRunningApplication.localizedName`, else "pid<N>".
    pub fn process_name(pid: Pid) -> String {
        let mut buf = [0u8; 64];
        let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if n > 0 {
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            return String::from_utf8_lossy(&buf[..end]).into_owned();
        }
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .and_then(|a| a.localizedName())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("pid{pid}"))
    }

    /// `kill(pid, 0) == 0 || errno == EPERM`.
    pub fn is_process_alive(pid: Pid) -> bool {
        if unsafe { libc::kill(pid, 0) } == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

#[cfg(test)]
mod tests {
    //! Port of `Tests/CallDetectTests.swift` (start = 5, stop = 8).
    use super::*;
    use CallDetectEvent::{End, Start};

    fn run_pids(ticks: &[&[Pid]]) -> (CallDetectState, Vec<CallDetectEvent>) {
        let mut s = CallDetectState::default();
        let mut events = Vec::new();
        for pids in ticks {
            let set: BTreeSet<Pid> = pids.iter().copied().collect();
            let (ns, ev) = CallDetectService::step(&s, &set, 5, 8);
            s = ns;
            events.push(ev);
        }
        (s, events)
    }

    fn run(ticks: &[bool]) -> (CallDetectState, Vec<CallDetectEvent>) {
        let v: Vec<&[Pid]> = ticks.iter().map(|&a| if a { &[42][..] } else { &[][..] }).collect();
        run_pids(&v)
    }

    fn seq(parts: &[(bool, usize)]) -> Vec<bool> {
        parts.iter().flat_map(|&(v, n)| std::iter::repeat_n(v, n)).collect()
    }

    fn count(ev: &[CallDetectEvent], e: CallDetectEvent) -> usize {
        ev.iter().filter(|&&x| x == e).count()
    }

    #[test]
    fn test_start_fires_exactly_once_after_debounce() {
        let (s, ev) = run(&seq(&[(false, 1), (true, 5)]));
        assert_eq!(count(&ev, Start), 1);
        assert_eq!(ev.last(), Some(&Start));
        assert!(s.auto_session);
    }

    #[test]
    fn test_start_does_not_fire_early() {
        let (s, ev) = run(&seq(&[(false, 1), (true, 4)]));
        assert!(!ev.contains(&Start));
        assert!(!s.auto_session);
    }

    #[test]
    fn test_no_start_when_active_from_launch() {
        let (s, ev) = run(&seq(&[(true, 10)]));
        assert!(!ev.contains(&Start));
        assert!(!s.auto_session);
        assert!(!s.armed);
    }

    #[test]
    fn test_starts_only_after_rising_edge() {
        let (s, ev) = run(&seq(&[(true, 2), (false, 1), (true, 5)]));
        assert_eq!(count(&ev, Start), 1);
        assert!(s.auto_session);
        assert!(s.armed);
    }

    #[test]
    fn test_single_inactive_blip_arms_then_starts() {
        let (s, ev) = run(&seq(&[(false, 1), (true, 5)]));
        assert!(s.armed);
        assert_eq!(count(&ev, Start), 1);
    }

    #[test]
    fn test_is_process_alive() {
        assert!(CallDetectService::is_process_alive(std::process::id() as Pid));
        assert!(!CallDetectService::is_process_alive(999_999));
    }

    #[test]
    fn test_stop_needs_sustained_inactivity() {
        let (s, ev) = run(&seq(&[(false, 1), (true, 5), (false, 7)]));
        assert!(s.auto_session);
        assert!(!ev.contains(&End));
    }

    #[test]
    fn test_stop_fires_after_debounce() {
        let (s, ev) = run(&seq(&[(false, 1), (true, 5), (false, 8)]));
        assert!(!s.auto_session);
        assert_eq!(count(&ev, End), 1);
        assert_eq!(ev.last(), Some(&End));
    }

    #[test]
    fn test_brief_input_drop_does_not_end_session() {
        let (s, ev) = run(&seq(&[(false, 1), (true, 5), (false, 3), (true, 1), (false, 7)]));
        assert!(s.auto_session);
        assert!(!ev.contains(&End));
    }

    #[test]
    fn test_end_then_new_call_starts_again() {
        let (s, ev) = run(&seq(&[(false, 1), (true, 5), (false, 8), (true, 5)]));
        assert_eq!(count(&ev, Start), 2);
        assert_eq!(count(&ev, End), 1);
        assert!(s.auto_session);
    }

    #[test]
    fn test_flapping_never_starts() {
        let v: Vec<bool> = (0..20).map(|i| i % 2 == 0).collect();
        let (s, ev) = run(&v);
        assert!(!ev.contains(&Start));
        assert!(!s.auto_session);
    }

    #[test]
    fn test_disjoint_pid_blips_do_not_chain() {
        let (s, ev) = run_pids(&[&[], &[1], &[1], &[2], &[2], &[2], &[3], &[3]]);
        assert!(!ev.contains(&Start));
        assert!(!s.auto_session);
    }

    #[test]
    fn test_overlapping_pid_handoff_keeps_counting() {
        let (s, ev) = run_pids(&[&[], &[1], &[1, 2], &[2], &[2], &[2]]);
        assert_eq!(count(&ev, Start), 1);
        assert!(s.auto_session);
    }

    #[test]
    fn test_disjoint_switch_restarts_then_starts() {
        let (_, ev) = run_pids(&[&[], &[1], &[1], &[7], &[7], &[7], &[7], &[7]]);
        assert_eq!(count(&ev, Start), 1);
        assert_eq!(ev.last(), Some(&Start));
    }

    #[test]
    fn filters_and_live_poll() {
        assert!(CallDetectService::is_speech_daemon_name("CoreSpeechD"));
        assert!(!CallDetectService::is_speech_daemon_name("zoom.us"));
        assert!(CallDetectService::ignores_bundle_id(ember_platform::flavor::identity().bundle_id));
        assert!(!CallDetectService::ignores_bundle_id("us.zoom.xos"));
        assert!(!CallDetectService::process_name(std::process::id() as Pid).is_empty());
        // Read-only HAL query; never includes ourselves.
        let pids = CallDetectService::external_input_pids();
        assert!(!pids.contains(&(std::process::id() as Pid)));
    }
}

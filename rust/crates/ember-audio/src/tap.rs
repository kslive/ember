//! Port of `Services/Audio/Sources/SystemAudioTap.swift`: system audio output via the macOS
//! 14.4+ CoreAudio process-tap API (global stereo tap → private aggregate → IOProc block).
//! Buffers are converted to a fixed canonical format (Float32 48 kHz mono) and written to one
//! CAF, so the tap can be rebuilt mid-session (default output change) without breaking the file.

use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::AllocAnyThread;
use objc2_core_audio::{
    AudioDeviceCreateIOProcIDWithBlock, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap, AudioObjectAddPropertyListenerBlock,
    AudioObjectID, AudioObjectPropertyAddress, AudioObjectRemovePropertyListenerBlock, CATapDescription,
    CATapMuteBehavior, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectUnknown, kAudioTapPropertyFormat,
};
use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};

use crate::av::{AudioFile, Converter, Format, PcmBuffer};
use crate::devices::{SYSTEM_OBJECT, get_pod, global};
use crate::level::AudioLevel;
use crate::mic::capture_host_time;

/// Aggregate-device dictionary keys (`SystemAudioTap.Key`, literal `kAudioAggregateDevice*Key`
/// values). `MAIN` ("master") and `SUB_DEVICE_LIST` are declared but unused, as in Swift.
pub mod key {
    pub const NAME: &str = "name";
    pub const UID: &str = "uid";
    pub const IS_PRIVATE: &str = "private";
    pub const IS_STACKED: &str = "stacked";
    pub const TAP_AUTO_START: &str = "tapautostart";
    pub const MAIN: &str = "master";
    pub const SUB_DEVICE_LIST: &str = "subdevices";
    pub const SUB_DEVICE_UID: &str = "uid";
    pub const TAP_LIST: &str = "taps";
    pub const SUB_TAP_UID: &str = "uid";
    pub const DRIFT: &str = "drift";
}

/// Name of the private aggregate device.
pub const AGGREGATE_NAME: &str = "Ember System Tap";
/// Debounce of the default-output-change rebuild.
pub const REBUILD_DELAY: Duration = Duration::from_millis(400);

/// `SystemAudioTap.TapError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapError {
    Os(&'static str, i32),
    Message(String),
}

impl std::fmt::Display for TapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TapError::Os(what, st) => write!(f, "os(\"{what}\", {st})"),
            TapError::Message(m) => write!(f, "message(\"{m}\")"),
        }
    }
}

impl std::error::Error for TapError {}

/// Called on the HAL IO thread with the meter value of each converted 48 kHz cycle.
pub type OnLevel = Arc<dyn Fn(f64) + Send + Sync>;
/// Called on the HAL IO thread with 16 kHz mono samples + capture host time.
pub type OnLiveSamples = Arc<dyn Fn(Vec<f32>, u64) + Send + Sync>;

/// Per-build conversion state used by the IO block.
struct TapRt {
    tap_format: Format,
    canonical: Format,
    live16k: Format,
    /// `nil` when `AVAudioConverter(from:to:)` fails — Swift keeps the tap running and the IO
    /// block returns early (empty -sys.caf, systemURL still set).
    converter: Option<Converter>,
    live_converter: Option<Converter>,
}

type ListenerBlock = RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>;
type IoBlock = RcBlock<
    dyn Fn(
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
    ),
>;

struct CoreState {
    tap_id: AudioObjectID,
    aggregate_id: AudioObjectID,
    proc_id: AudioDeviceIOProcID,
    io_block: Option<IoBlock>,
    rt: Option<Arc<Mutex<TapRt>>>,
    is_building: bool,
}

// SAFETY: CoreAudio object ids / proc ids are plain handles; the block is only touched under
// the state lock.
unsafe impl Send for CoreState {}

struct Shared {
    /// `stateLock` + the CoreAudio objects it guards.
    state: Mutex<CoreState>,
    /// The canonical output file (kept open across rebuilds). `None` = stopped.
    file: Mutex<Option<AudioFile>>,
    on_level: Mutex<Option<OnLevel>>,
    on_live_samples: Mutex<Option<OnLiveSamples>>,
    /// Debounce generation of `rebuildWork` (cancel = bump).
    rebuild_gen: AtomicU64,
    /// The current build's IOProc has run at least once (the tap left "waiting for writers").
    io_started: AtomicBool,
    /// IO cycles since `start` (diagnostic logging of the first cycles).
    io_cycles: AtomicU64,
}

pub struct SystemAudioTap {
    shared: Arc<Shared>,
    rebuild_queue: DispatchRetained<DispatchQueue>,
    listener_block: Option<ListenerBlock>,
    url: Option<PathBuf>,
}

// SAFETY: the listener block is only added/removed by the owner.
unsafe impl Send for SystemAudioTap {}

impl Default for SystemAudioTap {
    fn default() -> Self {
        Self::new()
    }
}

/// Process taps need macOS 14.2+ (`CATapDescription`); Ember's floor is 14.4.
pub fn is_available() -> bool {
    AnyClass::get(c"CATapDescription").is_some()
}

impl SystemAudioTap {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(CoreState {
                    tap_id: kAudioObjectUnknown,
                    aggregate_id: kAudioObjectUnknown,
                    proc_id: None,
                    io_block: None,
                    rt: None,
                    is_building: false,
                }),
                file: Mutex::new(None),
                on_level: Mutex::new(None),
                on_live_samples: Mutex::new(None),
                rebuild_gen: AtomicU64::new(0),
                io_started: AtomicBool::new(false),
                io_cycles: AtomicU64::new(0),
            }),
            rebuild_queue: DispatchQueue::new("com.kslff.ember.systemtap", None),
            listener_block: None,
            url: None,
        }
    }

    pub fn set_on_level(&self, f: Option<OnLevel>) {
        *self.shared.on_level.lock().unwrap() = f;
    }

    pub fn set_on_live_samples(&self, f: Option<OnLiveSamples>) {
        *self.shared.on_live_samples.lock().unwrap() = f;
    }

    pub fn url(&self) -> Option<&Path> {
        self.url.as_deref()
    }

    pub fn is_running(&self) -> bool {
        self.shared.state.lock().unwrap().proc_id.is_some()
    }

    /// Open the canonical CAF and build tap → aggregate → IOProc (SystemAudioTap.swift:60-67).
    pub fn start(&mut self, url: &Path) -> Result<(), TapError> {
        let canonical = canonical_format()?;
        let file = AudioFile::create(url, &canonical).map_err(TapError::Message)?;
        *self.shared.file.lock().unwrap() = Some(file);
        self.shared.io_cycles.store(0, Ordering::SeqCst);
        self.url = Some(url.to_path_buf());
        {
            let mut st = self.shared.state.lock().unwrap();
            build_core_audio(&self.shared, &mut st)?;
        }
        self.install_output_listener();
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(block) = self.listener_block.take() {
            let a = global(kAudioHardwarePropertyDefaultOutputDevice);
            unsafe {
                AudioObjectRemovePropertyListenerBlock(
                    SYSTEM_OBJECT,
                    NonNull::from(&a),
                    Some(&self.rebuild_queue),
                    RcBlock::as_ptr(&block),
                );
            }
        }
        let shared = self.shared.clone();
        self.rebuild_queue.exec_sync(move || {
            shared.rebuild_gen.fetch_add(1, Ordering::SeqCst);
        });
        let mut st = self.shared.state.lock().unwrap();
        teardown_core_audio(&mut st);
        *self.shared.file.lock().unwrap() = None;
    }

    /// True while the tap is built but its IOProc has never run. A global tap aggregate with
    /// `tapautostart` stays pending in coreaudiod ("Starting tap after waiting for writers")
    /// until some process plays audio.
    pub fn is_waiting_for_writers(&self) -> bool {
        let st = self.shared.state.lock().unwrap();
        st.proc_id.is_some() && !self.shared.io_started.load(Ordering::SeqCst)
    }

    /// Runs `f` (an IO start elsewhere in this process — the AUHAL mic) with a pending tap
    /// temporarily torn down, then rebuilds it into the same file.
    ///
    /// Why (observed on macOS 26, not in the Swift code): while this process owns a pending
    /// tap, coreaudiod defers the start of any other IO context of the process until the tap
    /// starts or a ~30 s HAL timeout, so `AudioOutputUnitStart` blocks that long and the mic
    /// misses audio. A pending tap has delivered nothing, so tearing it down loses no data.
    /// A running tap is left untouched.
    pub fn while_not_waiting<R>(&self, f: impl FnOnce() -> R) -> R {
        let suspended = {
            let mut st = self.shared.state.lock().unwrap();
            let waiting =
                st.proc_id.is_some() && !st.is_building && !self.shared.io_started.load(Ordering::SeqCst);
            if waiting {
                // `is_building` also keeps a debounced output-change rebuild out meanwhile.
                st.is_building = true;
                teardown_core_audio(&mut st);
            }
            waiting
        };
        let r = f();
        if suspended {
            let mut st = self.shared.state.lock().unwrap();
            st.is_building = false;
            if self.shared.file.lock().unwrap().is_some() {
                let _ = build_core_audio(&self.shared, &mut st);
            }
        }
        r
    }

    fn install_output_listener(&mut self) {
        if self.listener_block.is_some() {
            return;
        }
        let weak = Arc::downgrade(&self.shared);
        let queue = self.rebuild_queue.clone();
        let block: ListenerBlock = RcBlock::new(move |_n: u32, _a: NonNull<AudioObjectPropertyAddress>| {
            // scheduleRebuild(): cancel the pending work item, schedule a new one at +0.4 s.
            let Some(shared) = weak.upgrade() else { return };
            let my_gen = shared.rebuild_gen.fetch_add(1, Ordering::SeqCst) + 1;
            let weak2 = Arc::downgrade(&shared);
            if let Ok(when) = DispatchTime::try_from(REBUILD_DELAY) {
                let _ = queue.after(when, move || {
                    if let Some(shared) = weak2.upgrade()
                        && shared.rebuild_gen.load(Ordering::SeqCst) == my_gen
                    {
                        perform_rebuild(&shared);
                    }
                });
            }
        });
        let a = global(kAudioHardwarePropertyDefaultOutputDevice);
        unsafe {
            AudioObjectAddPropertyListenerBlock(
                SYSTEM_OBJECT,
                NonNull::from(&a),
                Some(&self.rebuild_queue),
                RcBlock::as_ptr(&block),
            );
        }
        self.listener_block = Some(block);
    }
}

impl Drop for SystemAudioTap {
    /// No orphaned aggregates/taps (they could feed call-detection false positives).
    fn drop(&mut self) {
        self.stop();
    }
}

fn canonical_format() -> Result<Format, TapError> {
    Format::float32(48000.0, 1).ok_or_else(|| TapError::Message("format".into()))
}

/// Teardown + rebuild keeping the same file (SystemAudioTap.swift:100-111).
fn perform_rebuild(shared: &Arc<Shared>) {
    let mut st = shared.state.lock().unwrap();
    if shared.file.lock().unwrap().is_none() || st.is_building {
        return;
    }
    st.is_building = true;
    teardown_core_audio(&mut st);
    let _ = build_core_audio(shared, &mut st);
    st.is_building = false;
}

fn build_core_audio(shared: &Arc<Shared>, st: &mut CoreState) -> Result<(), TapError> {
    let r = build_core_audio_body(shared, st);
    if r.is_err() {
        teardown_core_audio(st);
    }
    r
}

fn check(status: i32, what: &'static str) -> Result<(), TapError> {
    if status == 0 { Ok(()) } else { Err(TapError::Os(what, status)) }
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn obj<T: objc2::Message>(r: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an AnyObject.
    unsafe { Retained::cast_unchecked(r) }
}

/// The aggregate description exactly as SystemAudioTap.swift:139-146.
fn aggregate_dict(agg_uid: &str, tap_uid: &str) -> Retained<NSDictionary<NSString, AnyObject>> {
    let tap_entry: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_retained_objects(
        &[&*ns(key::SUB_TAP_UID), &*ns(key::DRIFT)],
        &[obj(ns(tap_uid)), obj(NSNumber::new_bool(true))],
    );
    let taps = NSArray::from_retained_slice(&[tap_entry]);
    NSDictionary::from_retained_objects(
        &[
            &*ns(key::NAME),
            &*ns(key::UID),
            &*ns(key::IS_PRIVATE),
            &*ns(key::IS_STACKED),
            &*ns(key::TAP_AUTO_START),
            &*ns(key::TAP_LIST),
        ],
        &[
            obj(ns(AGGREGATE_NAME)),
            obj(ns(agg_uid)),
            obj(NSNumber::new_bool(true)),
            obj(NSNumber::new_bool(false)),
            obj(NSNumber::new_bool(true)),
            obj(taps),
        ],
    )
}

fn build_core_audio_body(shared: &Arc<Shared>, st: &mut CoreState) -> Result<(), TapError> {
    if !is_available() {
        return Err(TapError::Message("process taps require macOS 14.4".into()));
    }
    let empty: Retained<NSArray<NSNumber>> = NSArray::new();
    let desc = unsafe { CATapDescription::initStereoGlobalTapButExcludeProcesses(CATapDescription::alloc(), &empty) };
    unsafe {
        desc.setPrivate(true);
        desc.setMuteBehavior(CATapMuteBehavior::Unmuted);
    }

    let mut tap: AudioObjectID = kAudioObjectUnknown;
    check(unsafe { AudioHardwareCreateProcessTap(Some(&desc), &mut tap) }, "create process tap")?;
    st.tap_id = tap;

    let zero = AudioStreamBasicDescription {
        mSampleRate: 0.0,
        mFormatID: 0,
        mFormatFlags: 0,
        mBytesPerPacket: 0,
        mFramesPerPacket: 0,
        mBytesPerFrame: 0,
        mChannelsPerFrame: 0,
        mBitsPerChannel: 0,
        mReserved: 0,
    };
    let asbd = get_pod(st.tap_id, &global(kAudioTapPropertyFormat), zero);
    let Some(asbd) = asbd else {
        return Err(TapError::Os("tap format", -1));
    };
    let tf = Format::from_asbd(&asbd).ok_or_else(|| TapError::Message("unsupported tap format".into()))?;
    let canonical = canonical_format()?;
    let live16k = Format::float32(16000.0, 1).ok_or_else(|| TapError::Message("format".into()))?;
    let converter = Converter::new(&tf, &canonical);
    let live_converter = Converter::new(&tf, &live16k);
    let rt = Arc::new(Mutex::new(TapRt { tap_format: tf, canonical, live16k, converter, live_converter }));
    st.rt = Some(rt.clone());

    let agg_uid = NSUUID::new().UUIDString().to_string();
    let tap_uid = unsafe { desc.UUID() }.UUIDString().to_string();
    let dict = aggregate_dict(&agg_uid, &tap_uid);
    let cf: &CFDictionary = unsafe { &*(Retained::as_ptr(&dict) as *const CFDictionary) };
    let mut agg: AudioObjectID = kAudioObjectUnknown;
    check(unsafe { AudioHardwareCreateAggregateDevice(cf, NonNull::from(&mut agg)) }, "create aggregate")?;
    st.aggregate_id = agg;

    let weak = Arc::downgrade(shared);
    let block: IoBlock = RcBlock::new(
        move |_now: NonNull<AudioTimeStamp>,
              input: NonNull<AudioBufferList>,
              input_time: NonNull<AudioTimeStamp>,
              _out: NonNull<AudioBufferList>,
              _out_time: NonNull<AudioTimeStamp>| {
            let Some(shared) = weak.upgrade() else { return };
            io_cycle(&shared, &rt, input, unsafe { input_time.as_ref() });
        },
    );
    let mut pid: AudioDeviceIOProcID = None;
    check(
        unsafe { AudioDeviceCreateIOProcIDWithBlock(NonNull::from(&mut pid), st.aggregate_id, None, RcBlock::as_ptr(&block)) },
        "create io proc",
    )?;
    st.proc_id = pid;
    st.io_block = Some(block);
    shared.io_started.store(false, Ordering::SeqCst);
    check(unsafe { AudioDeviceStart(st.aggregate_id, pid) }, "device start")?;
    Ok(())
}

/// One HAL IO cycle (SystemAudioTap.swift:153-189).
fn io_cycle(shared: &Shared, rt: &Mutex<TapRt>, input: NonNull<AudioBufferList>, ts: &AudioTimeStamp) {
    shared.io_started.store(true, Ordering::Relaxed);
    let cycle = shared.io_cycles.fetch_add(1, Ordering::Relaxed);
    let Ok(rt) = rt.lock() else { return };
    let Some(converter) = rt.converter.as_ref() else { return };
    let Some(in_buf) = (unsafe { PcmBuffer::no_copy(&rt.tap_format, input) }) else { return };
    let host = capture_host_time(ts);
    let frames = in_buf.frame_length() as f64;
    let ratio = rt.canonical.sample_rate() / rt.tap_format.sample_rate();
    let cap = (frames * ratio + 32.0) as u32;
    if cap == 0 {
        return;
    }
    let Some(out) = PcmBuffer::new(&rt.canonical, cap) else { return };
    if !converter.convert_streaming(&out, &in_buf) {
        return;
    }
    if let Some(file) = shared.file.lock().unwrap().as_ref() {
        let _ = file.write(&out);
    }
    if let Some(ch) = out.channel(0)
        && !ch.is_empty()
        && let Some(f) = shared.on_level.lock().unwrap().clone()
    {
        f(AudioLevel::meter(AudioLevel::rms(ch)));
    }
    let emit = shared.on_live_samples.lock().unwrap().clone();
    let diag = crate::should_log_cycle(cycle);
    let mut live_n = None;
    if let (Some(lc), Some(emit)) = (rt.live_converter.as_ref(), emit) {
        let r2 = rt.live16k.sample_rate() / rt.tap_format.sample_rate();
        let cap2 = (frames * r2 + 16.0) as u32;
        if cap2 > 0
            && let Some(out16) = PcmBuffer::new(&rt.live16k, cap2)
            && lc.convert_streaming(&out16, &in_buf)
            && let Some(ch2) = out16.channel(0)
            && !ch2.is_empty()
        {
            if diag {
                live_n = Some(crate::level_summary(ch2));
            }
            emit(ch2.to_vec(), host);
        }
    }
    if diag {
        crate::logger("audio").notice(&format!(
            "system cycle #{cycle}: tap {}ch {}Hz frames={} | 48k {} | 16k {}",
            rt.tap_format.channel_count(),
            rt.tap_format.sample_rate(),
            frames,
            out.channel(0).map(crate::level_summary).unwrap_or_default(),
            live_n.unwrap_or_default(),
        ));
    }
}

/// Stop IOProc → destroy IOProc → aggregate → tap; drop converters (SystemAudioTap.swift:196-212).
fn teardown_core_audio(st: &mut CoreState) {
    if st.proc_id.is_some() {
        unsafe {
            AudioDeviceStop(st.aggregate_id, st.proc_id);
            AudioDeviceDestroyIOProcID(st.aggregate_id, st.proc_id);
        }
        st.proc_id = None;
    }
    st.io_block = None;
    if st.aggregate_id != kAudioObjectUnknown {
        unsafe { AudioHardwareDestroyAggregateDevice(st.aggregate_id) };
        st.aggregate_id = kAudioObjectUnknown;
    }
    if st.tap_id != kAudioObjectUnknown {
        unsafe { AudioHardwareDestroyProcessTap(st.tap_id) };
        st.tap_id = kAudioObjectUnknown;
    }
    st.rt = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The aggregate dictionary must carry exactly the Swift keys/values (no "master"/"subdevices").
    #[test]
    fn aggregate_dict_keys() {
        let d = aggregate_dict("AGG", "TAP");
        let mut keys: Vec<String> = d.allKeys().iter().map(|k| k.to_string()).collect();
        keys.sort();
        assert_eq!(keys, ["name", "private", "stacked", "tapautostart", "taps", "uid"]);
        let get = |k: &str| d.objectForKey(&ns(k)).unwrap();
        let name: Retained<NSString> = get("name").downcast().unwrap();
        assert_eq!(name.to_string(), "Ember System Tap");
        let private: Retained<NSNumber> = get("private").downcast().unwrap();
        assert!(private.as_bool());
        let stacked: Retained<NSNumber> = get("stacked").downcast().unwrap();
        assert!(!stacked.as_bool());
        let taps: Retained<NSArray> = get("taps").downcast().unwrap();
        assert_eq!(taps.count(), 1);
        let entry: Retained<NSDictionary> = taps.objectAtIndex(0).downcast().unwrap();
        assert_eq!(entry.count(), 2);
        assert!(is_available());
    }

    /// Without a built tap `while_not_waiting` just runs the closure (no CoreAudio calls).
    #[test]
    fn while_not_waiting_without_tap() {
        let tap = SystemAudioTap::new();
        assert!(!tap.is_waiting_for_writers());
        assert_eq!(tap.while_not_waiting(|| 7), 7);
        assert!(!tap.is_running());
    }
}

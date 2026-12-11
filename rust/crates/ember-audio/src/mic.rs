//! Port of `Services/Audio/Sources/MicCapture.swift`: output-independent microphone capture
//! via a raw AUHAL input unit (`kAudioUnitSubType_HALOutput`, input enabled / output disabled,
//! bound to one input device).
//!
//! PASSIVE / NON-HIJACKING invariant (MicCapture.swift:14-21) — do NOT break: never
//! VoiceProcessingIO, never hog mode, never change the device's nominal sample rate, client
//! format ONLY on the output scope of bus 1, output bus disabled.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2_audio_toolbox::{
    AURenderCallbackStruct, AudioComponentDescription, AudioComponentFindNext, AudioComponentInstanceDispose,
    AudioComponentInstanceNew, AudioOutputUnitStart, AudioOutputUnitStop, AudioUnit, AudioUnitGetProperty,
    AudioUnitInitialize, AudioUnitRender, AudioUnitRenderActionFlags, AudioUnitSetProperty, AudioUnitUninitialize,
    kAudioOutputUnitProperty_CurrentDevice, kAudioOutputUnitProperty_EnableIO,
    kAudioOutputUnitProperty_SetInputCallback, kAudioUnitManufacturer_Apple, kAudioUnitProperty_StreamFormat,
    kAudioUnitScope_Global, kAudioUnitScope_Input, kAudioUnitScope_Output, kAudioUnitSubType_HALOutput,
    kAudioUnitType_Output,
};
use objc2_core_audio::{
    AudioObjectAddPropertyListenerBlock, AudioObjectPropertyAddress, AudioObjectRemovePropertyListenerBlock,
    kAudioDevicePropertyDeviceIsAlive,
};
use objc2_core_audio_types::{AudioStreamBasicDescription, AudioTimeStamp, AudioTimeStampFlags};

use crate::av::{Format, PcmBuffer};
use crate::devices::{AudioDeviceID, AudioDevices, get_pod, global};

/// `MicCapture.Err`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicError {
    NoComponent,
    Format,
    /// `(step name, OSStatus)` — names as Swift: new, enableInput, disableOutput, setDevice,
    /// getHWFormat, setClientFormat, setInputCallback, initialize, start.
    Os(&'static str, i32),
}

impl std::fmt::Display for MicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MicError::NoComponent => write!(f, "noComponent"),
            MicError::Format => write!(f, "format"),
            MicError::Os(what, st) => write!(f, "os(\"{what}\", {st})"),
        }
    }
}

impl std::error::Error for MicError {}

/// Called on the realtime thread with each captured buffer (Float32 non-interleaved, device
/// rate/channels) and its capture host time (mach units).
pub type OnMicBuffer = Arc<dyn Fn(&PcmBuffer, u64) + Send + Sync>;
/// Called on the main queue when the bound device dies/unplugs.
pub type OnDeviceLost = Arc<dyn Fn() + Send + Sync>;

/// Realtime-side state; boxed and handed to the render callback as `refCon`.
struct MicRt {
    unit: AudioUnit,
    format: Format,
    /// Preallocated render target (Swift allocates one per callback); grown if a cycle
    /// asks for more frames than its capacity.
    buffer: Mutex<PcmBuffer>,
    did_log_first_buffer: AtomicBool,
    on_buffer: Option<OnMicBuffer>,
}

type AliveBlock = RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>;

pub struct MicCapture {
    /// Owned via `Box::into_raw`; it is the render callback's `refCon`, so it is freed with
    /// `Box::from_raw` only after `AudioComponentInstanceDispose`.
    rt: Option<NonNull<MicRt>>,
    pub on_buffer: Option<OnMicBuffer>,
    pub on_device_lost: Option<OnDeviceLost>,
    bound_device_id: AudioDeviceID,
    alive_block: Option<AliveBlock>,
}

// SAFETY: the AudioUnit handle is only driven from the owner (engine, under its lock);
// the RT callback reads the boxed `MicRt` which outlives the unit.
unsafe impl Send for MicCapture {}

impl Default for MicCapture {
    fn default() -> Self {
        Self::new()
    }
}

fn check(st: i32, what: &'static str) -> Result<(), MicError> {
    if st != 0 { Err(MicError::Os(what, st)) } else { Ok(()) }
}

fn set_prop<T>(au: AudioUnit, id: u32, scope: u32, element: u32, v: &T, what: &'static str) -> Result<(), MicError> {
    check(
        unsafe { AudioUnitSetProperty(au, id, scope, element, (v as *const T).cast(), size_of::<T>() as u32) },
        what,
    )
}

impl MicCapture {
    pub fn new() -> Self {
        Self { rt: None, on_buffer: None, on_device_lost: None, bound_device_id: 0, alive_block: None }
    }

    pub fn is_running(&self) -> bool {
        self.rt.is_some()
    }

    /// Format of the delivered buffers (nil until started).
    pub fn format(&self) -> Option<Format> {
        self.rt.map(|r| unsafe { r.as_ref() }.format.clone())
    }

    /// Start capturing from `device_id` (or the current default input if `None`)
    /// (MicCapture.swift:49-106).
    pub fn start(&mut self, device_id: Option<AudioDeviceID>) -> Result<(), MicError> {
        if self.rt.is_some() {
            self.stop();
        }
        let mut desc = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: kAudioUnitSubType_HALOutput,
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        let comp = unsafe { AudioComponentFindNext(std::ptr::null_mut(), NonNull::from(&mut desc)) };
        if comp.is_null() {
            return Err(MicError::NoComponent);
        }
        let mut au: AudioUnit = std::ptr::null_mut();
        check(unsafe { AudioComponentInstanceNew(comp, NonNull::from(&mut au)) }, "new")?;
        if au.is_null() {
            return Err(MicError::NoComponent);
        }
        let mut rt_alloc: Option<NonNull<MicRt>> = None;
        match self.configure(au, device_id, &mut rt_alloc) {
            Ok(dev) => {
                self.rt = rt_alloc;
                self.install_alive_listener(dev);
                Ok(())
            }
            Err(e) => {
                unsafe {
                    AudioUnitUninitialize(au);
                    AudioComponentInstanceDispose(au);
                    if let Some(p) = rt_alloc {
                        drop(Box::from_raw(p.as_ptr()));
                    }
                }
                Err(e)
            }
        }
    }

    /// Steps 4–9 of `start`. The `MicRt` allocation (if reached) is reported through
    /// `rt_alloc` so the caller frees it after disposing the unit, on success or failure.
    fn configure(
        &self,
        au: AudioUnit,
        device_id: Option<AudioDeviceID>,
        rt_alloc: &mut Option<NonNull<MicRt>>,
    ) -> Result<AudioDeviceID, MicError> {
        let one: u32 = 1;
        let zero: u32 = 0;
        set_prop(au, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, 1, &one, "enableInput")?;
        set_prop(au, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, 0, &zero, "disableOutput")?;

        let dev: AudioDeviceID = device_id.or_else(AudioDevices::default_input_id).unwrap_or(0);
        if dev != 0 {
            set_prop(au, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &dev, "setDevice")?;
        }
        crate::logger("mic").info(&format!("start on device id {dev}"));

        let mut hw = AudioStreamBasicDescription {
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
        let mut sz = size_of::<AudioStreamBasicDescription>() as u32;
        check(
            unsafe {
                AudioUnitGetProperty(
                    au,
                    kAudioUnitProperty_StreamFormat,
                    kAudioUnitScope_Input,
                    1,
                    NonNull::from(&mut hw).cast(),
                    NonNull::from(&mut sz),
                )
            },
            "getHWFormat",
        )?;
        let rate = if hw.mSampleRate > 0.0 { hw.mSampleRate } else { 48000.0 };
        let ch = hw.mChannelsPerFrame.max(1);
        let format = Format::float32(rate, ch).ok_or(MicError::Format)?;
        let client = format.asbd();
        set_prop(au, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, 1, &client, "setClientFormat")?;

        let buffer = PcmBuffer::new(&format, 4096).ok_or(MicError::Format)?;
        // Ownership is reclaimed with `Box::from_raw` after the unit is disposed.
        let rt = NonNull::new(Box::into_raw(Box::new(MicRt {
            unit: au,
            format,
            buffer: Mutex::new(buffer),
            did_log_first_buffer: AtomicBool::new(false),
            on_buffer: self.on_buffer.clone(),
        })))
        .expect("Box::into_raw is non-null");
        *rt_alloc = Some(rt);
        let cb = AURenderCallbackStruct { inputProc: Some(mic_render_callback), inputProcRefCon: rt.as_ptr().cast() };
        set_prop(au, kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, 0, &cb, "setInputCallback")?;
        check(unsafe { AudioUnitInitialize(au) }, "initialize")?;
        check(unsafe { AudioOutputUnitStart(au) }, "start")?;
        Ok(dev)
    }

    pub fn stop(&mut self) {
        self.remove_alive_listener();
        let Some(rt) = self.rt.take() else { return };
        unsafe {
            let unit = rt.as_ref().unit;
            AudioOutputUnitStop(unit);
            AudioUnitUninitialize(unit);
            AudioComponentInstanceDispose(unit);
            drop(Box::from_raw(rt.as_ptr()));
        }
    }

    fn install_alive_listener(&mut self, dev: AudioDeviceID) {
        if dev == 0 || self.alive_block.is_some() {
            return;
        }
        self.bound_device_id = dev;
        let lost = self.on_device_lost.clone();
        let block: AliveBlock = RcBlock::new(move |_n: u32, _a: NonNull<AudioObjectPropertyAddress>| {
            let alive = get_pod(dev, &global(kAudioDevicePropertyDeviceIsAlive), 1u32);
            if (alive.is_none() || alive == Some(0))
                && let Some(f) = &lost
            {
                f();
            }
        });
        let a = global(kAudioDevicePropertyDeviceIsAlive);
        unsafe {
            AudioObjectAddPropertyListenerBlock(dev, NonNull::from(&a), Some(DispatchQueue::main()), RcBlock::as_ptr(&block));
        }
        self.alive_block = Some(block);
    }

    fn remove_alive_listener(&mut self) {
        if let Some(block) = self.alive_block.take()
            && self.bound_device_id != 0
        {
            let a = global(kAudioDevicePropertyDeviceIsAlive);
            unsafe {
                AudioObjectRemovePropertyListenerBlock(
                    self.bound_device_id,
                    NonNull::from(&a),
                    Some(DispatchQueue::main()),
                    RcBlock::as_ptr(&block),
                );
            }
        }
        self.bound_device_id = 0;
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `host` = the stamp's host time if valid and non-zero, else `mach_absolute_time()`.
pub(crate) fn capture_host_time(ts: &AudioTimeStamp) -> u64 {
    if ts.mFlags.contains(AudioTimeStampFlags::HostTimeValid) && ts.mHostTime != 0 {
        ts.mHostTime
    } else {
        #[allow(deprecated)]
        unsafe {
            libc::mach_absolute_time()
        }
    }
}

/// Pulls the rendered input and forwards it (realtime thread, MicCapture.swift:141-170).
/// Always returns noErr; render errors drop the cycle.
unsafe extern "C-unwind" fn mic_render_callback(
    ref_con: NonNull<c_void>,
    flags: NonNull<AudioUnitRenderActionFlags>,
    ts: NonNull<AudioTimeStamp>,
    _bus: u32,
    frames: u32,
    _data: *mut objc2_core_audio_types::AudioBufferList,
) -> i32 {
    let rt = unsafe { ref_con.cast::<MicRt>().as_ref() };
    if frames == 0 {
        return 0;
    }
    let Ok(mut guard) = rt.buffer.lock() else { return 0 };
    if guard.frame_capacity() < frames {
        match PcmBuffer::new(&rt.format, frames) {
            Some(b) => *guard = b,
            None => return 0,
        }
    }
    let buf = &*guard;
    buf.set_frame_length(frames);
    let status = unsafe { AudioUnitRender(rt.unit, flags.as_ptr(), ts, 1, frames, buf.mutable_abl()) };
    if status == 0 {
        if !rt.did_log_first_buffer.swap(true, Ordering::Relaxed) {
            crate::logger("mic").info(&format!("first mic buffer frames={frames}"));
        }
        let host = capture_host_time(unsafe { ts.as_ref() });
        if let Some(f) = &rt.on_buffer {
            f(buf, host);
        }
    }
    0
}

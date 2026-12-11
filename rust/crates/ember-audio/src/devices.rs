//! Port of `Core/Sources/Audio/AudioDevices.swift` and `AudioDeviceMonitor.swift`.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2_core_audio::{
    AudioObjectAddPropertyListenerBlock, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize,
    AudioObjectID, AudioObjectPropertyAddress, AudioObjectPropertyScope, AudioObjectPropertySelector,
    AudioObjectRemovePropertyListenerBlock, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyStreamConfiguration, kAudioDevicePropertyTransportType,
    kAudioDeviceTransportTypeAggregate, kAudioHardwarePropertyDefaultInputDevice,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeInput,
    kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, kAudioObjectUnknown,
};
use objc2_core_audio_types::AudioBufferList;
use objc2_foundation::NSString;

pub type AudioDeviceID = AudioObjectID;

pub(crate) const SYSTEM_OBJECT: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

pub(crate) fn addr(selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

pub(crate) fn global(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    addr(selector, kAudioObjectPropertyScopeGlobal)
}

/// `AudioObjectGetPropertyData` for a plain-old-data value; `None` on error.
pub(crate) fn get_pod<T: Copy>(id: AudioObjectID, a: &AudioObjectPropertyAddress, init: T) -> Option<T> {
    let mut v = init;
    let mut size = size_of::<T>() as u32;
    let st = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(a),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut v).cast(),
        )
    };
    (st == 0).then_some(v)
}

/// Array property of `AudioObjectID`s (device list, process object list).
pub(crate) fn get_id_list(id: AudioObjectID, a: &AudioObjectPropertyAddress) -> Vec<AudioObjectID> {
    let mut size: u32 = 0;
    let st = unsafe { AudioObjectGetPropertyDataSize(id, NonNull::from(a), 0, std::ptr::null(), NonNull::from(&mut size)) };
    if st != 0 || size == 0 {
        return Vec::new();
    }
    let count = size as usize / size_of::<AudioObjectID>();
    let mut ids = vec![0 as AudioObjectID; count];
    let st = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(a),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::new(ids.as_mut_ptr()).unwrap().cast(),
        )
    };
    if st != 0 {
        return Vec::new();
    }
    ids.truncate(size as usize / size_of::<AudioObjectID>());
    ids
}

/// A CoreAudio input/output device (`AudioDeviceInfo`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioDeviceInfo {
    pub id: AudioDeviceID,
    pub uid: String,
    pub name: String,
    pub has_input: bool,
    pub has_output: bool,
}

/// Enumerates system audio devices via CoreAudio (`enum AudioDevices`).
pub struct AudioDevices;

impl AudioDevices {
    pub fn all() -> Vec<AudioDeviceInfo> {
        get_id_list(SYSTEM_OBJECT, &global(kAudioHardwarePropertyDevices))
            .into_iter()
            .filter_map(Self::info)
            .collect()
    }

    pub fn inputs() -> Vec<AudioDeviceInfo> {
        Self::all().into_iter().filter(|d| d.has_input).collect()
    }

    pub fn outputs() -> Vec<AudioDeviceInfo> {
        Self::all().into_iter().filter(|d| d.has_output).collect()
    }

    pub fn device_id_for_uid(uid: &str) -> Option<AudioDeviceID> {
        Self::all().into_iter().find(|d| d.uid == uid).map(|d| d.id)
    }

    /// `kAudioDevicePropertyTransportType`, 0 on error.
    fn transport_type(id: AudioDeviceID) -> u32 {
        get_pod(id, &global(kAudioDevicePropertyTransportType), 0u32).unwrap_or(0)
    }

    /// Not an aggregate (excludes Ember's private tap aggregate — and every user aggregate).
    pub fn is_real_hardware_input(id: AudioDeviceID) -> bool {
        Self::transport_type(id) != kAudioDeviceTransportTypeAggregate
    }

    /// Mic device to pin: preferred UID if a real input, else the default input if real,
    /// else the first real input (AudioDevices.swift:65-70).
    pub fn hardware_input_id(prefer_uid: Option<&str>) -> Option<AudioDeviceID> {
        let real: Vec<AudioDeviceInfo> =
            Self::inputs().into_iter().filter(|d| Self::is_real_hardware_input(d.id)).collect();
        Self::resolve_pin(&real, prefer_uid, Self::default_input_id())
    }

    /// Pure resolution rule of [`Self::hardware_input_id`] (`real` = non-aggregate inputs, HAL order).
    pub fn resolve_pin(
        real: &[AudioDeviceInfo],
        prefer_uid: Option<&str>,
        default_input: Option<AudioDeviceID>,
    ) -> Option<AudioDeviceID> {
        if let Some(uid) = prefer_uid.filter(|u| !u.is_empty())
            && let Some(d) = real.iter().find(|d| d.uid == uid)
        {
            return Some(d.id);
        }
        if let Some(def) = default_input
            && real.iter().any(|d| d.id == def)
        {
            return Some(def);
        }
        real.first().map(|d| d.id)
    }

    fn default_device_id(selector: AudioObjectPropertySelector) -> Option<AudioDeviceID> {
        get_pod(SYSTEM_OBJECT, &global(selector), 0 as AudioDeviceID).filter(|&d| d != kAudioObjectUnknown)
    }

    pub fn default_input_id() -> Option<AudioDeviceID> {
        Self::default_device_id(kAudioHardwarePropertyDefaultInputDevice)
    }

    /// Unused in 1.7.1 (kept for API parity).
    pub fn default_input_uid() -> Option<String> {
        Self::default_input_id().and_then(|id| Self::string_prop(id, kAudioDevicePropertyDeviceUID))
    }

    pub fn default_output_id() -> Option<AudioDeviceID> {
        Self::default_device_id(kAudioHardwarePropertyDefaultOutputDevice)
    }

    /// Unused in 1.7.1 (the tap aggregate does not set a main sub-device).
    pub fn default_output_uid() -> Option<String> {
        Self::default_output_id().and_then(|id| Self::string_prop(id, kAudioDevicePropertyDeviceUID))
    }

    fn info(id: AudioDeviceID) -> Option<AudioDeviceInfo> {
        let name = Self::string_prop(id, kAudioObjectPropertyName)?;
        let uid = Self::string_prop(id, kAudioDevicePropertyDeviceUID)?;
        let in_ch = Self::channel_count(id, kAudioObjectPropertyScopeInput);
        let out_ch = Self::channel_count(id, kAudioObjectPropertyScopeOutput);
        if in_ch == 0 && out_ch == 0 {
            return None;
        }
        Some(AudioDeviceInfo { id, uid, name, has_input: in_ch > 0, has_output: out_ch > 0 })
    }

    /// CFString property (returned +1 retained; toll-free bridged to NSString).
    fn string_prop(id: AudioDeviceID, selector: AudioObjectPropertySelector) -> Option<String> {
        let raw = get_pod(id, &global(selector), std::ptr::null_mut::<c_void>())?;
        let s: Retained<NSString> = unsafe { Retained::from_raw(raw.cast())? };
        Some(s.to_string())
    }

    fn channel_count(id: AudioDeviceID, scope: AudioObjectPropertyScope) -> usize {
        let a = addr(kAudioDevicePropertyStreamConfiguration, scope);
        let mut size: u32 = 0;
        let st = unsafe { AudioObjectGetPropertyDataSize(id, NonNull::from(&a), 0, std::ptr::null(), NonNull::from(&mut size)) };
        if st != 0 || size == 0 {
            return 0;
        }
        // u64 storage → 8-byte alignment (≥ AudioBufferList's).
        let mut storage = vec![0u64; (size as usize).div_ceil(8)];
        let st = unsafe {
            AudioObjectGetPropertyData(
                id,
                NonNull::from(&a),
                0,
                std::ptr::null(),
                NonNull::from(&mut size),
                NonNull::new(storage.as_mut_ptr()).unwrap().cast(),
            )
        };
        if st != 0 {
            return 0;
        }
        let abl = storage.as_ptr() as *const AudioBufferList;
        unsafe {
            let n = (*abl).mNumberBuffers as usize;
            let bufs = std::ptr::addr_of!((*abl).mBuffers) as *const objc2_core_audio_types::AudioBuffer;
            (0..n).map(|i| (*bufs.add(i)).mNumberChannels as usize).sum()
        }
    }
}

/// `AudioDeviceMonitor.onChange`.
pub type OnDevicesChanged = Arc<dyn Fn() + Send + Sync>;

type ListenerBlock = RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>;

/// Fires `on_change` (on the main queue) whenever the device list or the default
/// input/output device changes (`AudioDeviceMonitor`). Listeners are registered on the
/// main dispatch queue, so the app's main run loop must be running.
pub struct AudioDeviceMonitor {
    on_change: Arc<Mutex<Option<OnDevicesChanged>>>,
    entries: Vec<(AudioObjectPropertyAddress, ListenerBlock)>,
}

impl Default for AudioDeviceMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioDeviceMonitor {
    pub fn new() -> Self {
        Self { on_change: Arc::new(Mutex::new(None)), entries: Vec::new() }
    }

    pub fn set_on_change(&self, f: Option<OnDevicesChanged>) {
        *self.on_change.lock().unwrap() = f;
    }

    pub fn start(&mut self) {
        if !self.entries.is_empty() {
            return;
        }
        for sel in [
            kAudioHardwarePropertyDevices,
            kAudioHardwarePropertyDefaultInputDevice,
            kAudioHardwarePropertyDefaultOutputDevice,
        ] {
            let a = global(sel);
            let cb = Arc::downgrade(&self.on_change);
            let block: ListenerBlock = RcBlock::new(move |_n: u32, _a: NonNull<AudioObjectPropertyAddress>| {
                // `DispatchQueue.main.async { self?.onChange?() }`
                let cb = cb.clone();
                DispatchQueue::main().exec_async(move || {
                    if let Some(m) = cb.upgrade()
                        && let Some(f) = m.lock().unwrap().clone()
                    {
                        f();
                    }
                });
            });
            let st = unsafe {
                AudioObjectAddPropertyListenerBlock(
                    SYSTEM_OBJECT,
                    NonNull::from(&a),
                    Some(DispatchQueue::main()),
                    RcBlock::as_ptr(&block),
                )
            };
            if st == 0 {
                self.entries.push((a, block));
            }
        }
    }

    pub fn stop(&mut self) {
        for (a, block) in self.entries.drain(..) {
            unsafe {
                AudioObjectRemovePropertyListenerBlock(
                    SYSTEM_OBJECT,
                    NonNull::from(&a),
                    Some(DispatchQueue::main()),
                    RcBlock::as_ptr(&block),
                );
            }
        }
    }
}

impl Drop for AudioDeviceMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: u32, uid: &str) -> AudioDeviceInfo {
        AudioDeviceInfo { id, uid: uid.into(), name: uid.into(), has_input: true, has_output: false }
    }

    #[test]
    fn pin_rule() {
        let real = [dev(10, "usb"), dev(20, "builtin")];
        assert_eq!(AudioDevices::resolve_pin(&real, Some("builtin"), Some(10)), Some(20));
        assert_eq!(AudioDevices::resolve_pin(&real, Some(""), Some(20)), Some(20));
        assert_eq!(AudioDevices::resolve_pin(&real, Some("gone"), Some(99)), Some(10));
        assert_eq!(AudioDevices::resolve_pin(&[], Some("x"), Some(1)), None);
    }

    #[test]
    fn enumeration_runs() {
        let all = AudioDevices::all();
        for d in &all {
            assert!(!d.uid.is_empty());
            assert!(d.has_input || d.has_output);
        }
        let ins = AudioDevices::inputs();
        assert!(ins.iter().all(|d| d.has_input));
        if let Some(pin) = AudioDevices::hardware_input_id(None) {
            assert!(AudioDevices::is_real_hardware_input(pin));
        }
        eprintln!("devices: {} total, {} inputs, {} outputs", all.len(), ins.len(), AudioDevices::outputs().len());
    }
}

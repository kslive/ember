//! Thin safe wrappers over the AVFAudio classes the Swift code uses (`AVAudioFormat`,
//! `AVAudioPCMBuffer`, `AVAudioConverter`, `AVAudioFile`). Resampling MUST go through
//! `AVAudioConverter` for sample-exact parity with Ember 1.7.1 (research/ml-stack.md §6).

use std::cell::Cell;
use std::path::Path;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioCommonFormat, AVAudioConverter, AVAudioConverterInputStatus,
    AVAudioConverterOutputStatus, AVAudioFile, AVAudioFormat, AVAudioPCMBuffer,
};
use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

/// `AVAudioFormat` (always Float32 non-interleaved where created by Ember).
#[derive(Clone, Debug)]
pub struct Format(pub(crate) Retained<AVAudioFormat>);

// SAFETY: AVAudioFormat is immutable after creation (documented thread-safe value object).
unsafe impl Send for Format {}
unsafe impl Sync for Format {}

impl Format {
    /// `AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate:, channels:, interleaved: false)`.
    pub fn float32(sample_rate: f64, channels: u32) -> Option<Format> {
        unsafe {
            AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
                AVAudioFormat::alloc(),
                AVAudioCommonFormat::PCMFormatFloat32,
                sample_rate,
                channels,
                false,
            )
        }
        .map(Format)
    }

    /// `AVAudioFormat(streamDescription:)`.
    pub fn from_asbd(asbd: &AudioStreamBasicDescription) -> Option<Format> {
        unsafe { AVAudioFormat::initWithStreamDescription(AVAudioFormat::alloc(), NonNull::from(asbd)) }
            .map(Format)
    }

    pub fn sample_rate(&self) -> f64 {
        unsafe { self.0.sampleRate() }
    }

    pub fn channel_count(&self) -> u32 {
        unsafe { self.0.channelCount() }
    }

    /// `format.streamDescription.pointee`.
    pub fn asbd(&self) -> AudioStreamBasicDescription {
        unsafe { *self.0.streamDescription().as_ptr() }
    }

    /// `format.settings` (used for `AVAudioFile(forWriting:settings:)`).
    pub(crate) fn settings(&self) -> Retained<NSDictionary<NSString, AnyObject>> {
        unsafe { self.0.settings() }
    }
}

/// `AVAudioPCMBuffer`.
pub struct PcmBuffer(pub(crate) Retained<AVAudioPCMBuffer>);

// SAFETY: a buffer is only ever used by one thread at a time (owned / under a lock).
unsafe impl Send for PcmBuffer {}

impl PcmBuffer {
    /// `AVAudioPCMBuffer(pcmFormat:frameCapacity:)`.
    pub fn new(format: &Format, capacity: u32) -> Option<PcmBuffer> {
        unsafe {
            AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &format.0, capacity)
        }
        .map(PcmBuffer)
    }

    /// `AVAudioPCMBuffer(pcmFormat:bufferListNoCopy:)` — zero-copy view over a HAL buffer list.
    ///
    /// # Safety
    /// `abl` must stay valid (and match `format`) for the lifetime of the returned buffer.
    pub unsafe fn no_copy(format: &Format, abl: NonNull<AudioBufferList>) -> Option<PcmBuffer> {
        unsafe {
            AVAudioPCMBuffer::initWithPCMFormat_bufferListNoCopy_deallocator(
                AVAudioPCMBuffer::alloc(),
                &format.0,
                abl,
                None,
            )
        }
        .map(PcmBuffer)
    }

    /// Mono/multi-channel buffer filled from `channels` (all the same length).
    pub fn from_channels(format: &Format, channels: &[&[f32]]) -> Option<PcmBuffer> {
        let n = channels.first().map_or(0, |c| c.len());
        let buf = PcmBuffer::new(format, n as u32)?;
        buf.set_frame_length(n as u32);
        for (c, src) in channels.iter().enumerate() {
            if let Some(dst) = buf.channel_ptr(c) {
                unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst.as_ptr(), n) };
            }
        }
        Some(buf)
    }

    pub fn format(&self) -> Format {
        Format(unsafe { self.0.format() })
    }

    pub fn frame_length(&self) -> u32 {
        unsafe { self.0.frameLength() }
    }

    pub fn frame_capacity(&self) -> u32 {
        unsafe { self.0.frameCapacity() }
    }

    pub fn set_frame_length(&self, n: u32) {
        unsafe { self.0.setFrameLength(n) }
    }

    pub(crate) fn mutable_abl(&self) -> NonNull<AudioBufferList> {
        unsafe { self.0.mutableAudioBufferList() }
    }

    fn channel_ptr(&self, c: usize) -> Option<NonNull<f32>> {
        let data = unsafe { self.0.floatChannelData() };
        if data.is_null() || c >= self.format().channel_count() as usize {
            return None;
        }
        Some(unsafe { *data.add(c) })
    }

    /// `floatChannelData?[c]` over `frameLength` frames.
    pub fn channel(&self, c: usize) -> Option<&[f32]> {
        let p = self.channel_ptr(c)?;
        Some(unsafe { std::slice::from_raw_parts(p.as_ptr(), self.frame_length() as usize) })
    }

    fn as_audio_buffer(&self) -> &AVAudioBuffer {
        &self.0
    }
}

/// `AVAudioConverter` (stateful streaming sample-rate / channel converter).
pub struct Converter {
    conv: Retained<AVAudioConverter>,
    out_format: Format,
}

// SAFETY: used from one thread at a time (owned by a capture callback or under a lock).
unsafe impl Send for Converter {}

/// Result of [`Converter::convert_eos`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertStatus {
    HaveData,
    InputRanDry,
    EndOfStream,
    Error,
}

impl Converter {
    /// `AVAudioConverter(from:to:)`.
    pub fn new(from: &Format, to: &Format) -> Option<Converter> {
        unsafe { AVAudioConverter::initFromFormat_toFormat(AVAudioConverter::alloc(), &from.0, &to.0) }
            .map(|conv| Converter { conv, out_format: to.clone() })
    }

    pub fn output_format(&self) -> &Format {
        &self.out_format
    }

    fn run(
        &self,
        out: &PcmBuffer,
        input: &PcmBuffer,
        after: AVAudioConverterInputStatus,
    ) -> (ConvertStatus, bool) {
        let fed = Cell::new(false);
        let in_ptr = Retained::as_ptr(&input.0) as *mut AVAudioBuffer;
        let block = RcBlock::new(
            move |_n: u32, status: NonNull<AVAudioConverterInputStatus>| -> *mut AVAudioBuffer {
                if fed.get() {
                    unsafe { status.write(after) };
                    return std::ptr::null_mut();
                }
                fed.set(true);
                unsafe { status.write(AVAudioConverterInputStatus::HaveData) };
                in_ptr
            },
        );
        let mut err = None;
        let st = unsafe {
            self.conv.convertToBuffer_error_withInputFromBlock(
                out.as_audio_buffer(),
                Some(&mut err),
                RcBlock::as_ptr(&block),
            )
        };
        let status = match st {
            AVAudioConverterOutputStatus::HaveData => ConvertStatus::HaveData,
            AVAudioConverterOutputStatus::InputRanDry => ConvertStatus::InputRanDry,
            AVAudioConverterOutputStatus::EndOfStream => ConvertStatus::EndOfStream,
            _ => ConvertStatus::Error,
        };
        (status, err.is_none())
    }

    /// The Swift streaming pattern: the input block hands `input` once (`.haveData`), then
    /// answers `.noDataNow` — the converter keeps its filter state across calls
    /// (RecordingEngine.swift:288-296, SystemAudioTap.swift:162-166). Returns `false` when
    /// `convert` reported an `NSError` (Swift `err != nil`).
    pub fn convert_streaming(&self, out: &PcmBuffer, input: &PcmBuffer) -> bool {
        self.run(out, input, AVAudioConverterInputStatus::NoDataNow).1
    }

    /// Same, but the block answers `.endOfStream` after the first call (AudioMixer.swift:125-128).
    /// Returns `(status, ok)`.
    pub fn convert_eos(&self, out: &PcmBuffer, input: &PcmBuffer) -> (ConvertStatus, bool) {
        self.run(out, input, AVAudioConverterInputStatus::EndOfStream)
    }
}

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

/// `AVAudioFile` (writing via `forWriting:settings:`, reading via `forReading:`).
pub struct AudioFile(Retained<AVAudioFile>);

// SAFETY: guarded by a lock wherever shared (`micFileLock` / tap `stateLock` in Swift).
unsafe impl Send for AudioFile {}

impl AudioFile {
    /// `AVAudioFile(forWriting: url, settings: format.settings)` → standard (Float32
    /// non-interleaved) processing format.
    pub fn create(path: &Path, format: &Format) -> Result<AudioFile, String> {
        Self::create_with_settings(path, &format.settings())
    }

    pub(crate) fn create_with_settings(
        path: &Path,
        settings: &NSDictionary<NSString, AnyObject>,
    ) -> Result<AudioFile, String> {
        let url = file_url(path);
        unsafe { AVAudioFile::initForWriting_settings_error(AVAudioFile::alloc(), &url, settings) }
            .map(AudioFile)
            .map_err(|e| e.localizedDescription().to_string())
    }

    /// `AVAudioFile(forWriting:settings:commonFormat: .pcmFormatFloat32, interleaved: false)`.
    pub fn create_float32(path: &Path, format: &Format) -> Result<AudioFile, String> {
        let url = file_url(path);
        unsafe {
            AVAudioFile::initForWriting_settings_commonFormat_interleaved_error(
                AVAudioFile::alloc(),
                &url,
                &format.settings(),
                AVAudioCommonFormat::PCMFormatFloat32,
                false,
            )
        }
        .map(AudioFile)
        .map_err(|e| e.localizedDescription().to_string())
    }

    /// `AVAudioFile(forReading:)`.
    pub fn open(path: &Path) -> Result<AudioFile, String> {
        let url = file_url(path);
        unsafe { AVAudioFile::initForReading_error(AVAudioFile::alloc(), &url) }
            .map(AudioFile)
            .map_err(|e| e.localizedDescription().to_string())
    }

    pub fn write(&self, buf: &PcmBuffer) -> Result<(), String> {
        unsafe { self.0.writeFromBuffer_error(&buf.0) }.map_err(|e| e.localizedDescription().to_string())
    }

    pub fn read(&self, buf: &PcmBuffer) -> Result<(), String> {
        unsafe { self.0.readIntoBuffer_error(&buf.0) }.map_err(|e| e.localizedDescription().to_string())
    }

    pub fn processing_format(&self) -> Format {
        Format(unsafe { self.0.processingFormat() })
    }

    pub fn file_format(&self) -> Format {
        Format(unsafe { self.0.fileFormat() })
    }

    pub fn length(&self) -> i64 {
        unsafe { self.0.length() }
    }

    pub fn frame_position(&self) -> i64 {
        unsafe { self.0.framePosition() }
    }
}

/// Build an `NSDictionary<NSString, AnyObject>` of numeric settings (AVFormatIDKey …).
pub(crate) fn number_settings(pairs: &[(&NSString, Retained<NSNumber>)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<&NSString> = pairs.iter().map(|(k, _)| *k).collect();
    let vals: Vec<Retained<AnyObject>> = pairs.iter().map(|(_, v)| Retained::into_super(Retained::into_super(Retained::into_super(v.clone())))).collect();
    NSDictionary::from_retained_objects(&keys, &vals)
}

/// `AVAudioTime.seconds(forHostTime:)`.
pub fn seconds_for_host_time(host: u64) -> f64 {
    unsafe { objc2_avf_audio::AVAudioTime::secondsForHostTime(host) }
}

/// `AVAudioTime.hostTime(forSeconds:)`.
pub fn host_time_for_seconds(sec: f64) -> u64 {
    unsafe { objc2_avf_audio::AVAudioTime::hostTimeForSeconds(sec) }
}

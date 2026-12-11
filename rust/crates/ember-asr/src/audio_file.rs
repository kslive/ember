//! AVFoundation audio I/O for the recognizers, through the same Apple APIs Swift Ember uses so the
//! samples are bit-identical: `loadSamples16k` (`TranscriptionService.swift:524-546`) and TinyASR's
//! PCM16 temp WAV (`TinyASR.swift:224-242`).

use std::cell::Cell;
use std::path::Path;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioCommonFormat, AVAudioConverter, AVAudioConverterInputStatus, AVAudioFile,
    AVAudioFormat, AVAudioPCMBuffer, AVFormatIDKey, AVLinearPCMBitDepthKey, AVLinearPCMIsBigEndianKey,
    AVLinearPCMIsFloatKey, AVNumberOfChannelsKey, AVSampleRateKey,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

/// `kAudioFormatLinearPCM` ('lpcm').
const K_AUDIO_FORMAT_LINEAR_PCM: u32 = 0x6C70_636D;

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

fn mono_16k_float() -> Option<Retained<AVAudioFormat>> {
    // SAFETY: plain initializer of a Foundation value object.
    unsafe {
        AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
            AVAudioFormat::alloc(),
            AVAudioCommonFormat::PCMFormatFloat32,
            16000.0,
            1,
            false,
        )
    }
}

/// Reads an audio file into 16 kHz mono Float samples with one shared `AVAudioConverter`,
/// 48,000-frame input blocks, one buffer per `convert` call (`.haveData` then `.noDataNow`) and an
/// output capacity of `frames * 16000 / sr + 32`. Stops at the first error; returns `[]` when the
/// file or converter cannot be opened. Never sends end-of-stream (the converter's tail stays
/// buffered — same as Swift).
pub fn load_samples_16k(path: &Path) -> Vec<f32> {
    autoreleasepool(|_| load_samples_16k_inner(path)).unwrap_or_default()
}

fn load_samples_16k_inner(path: &Path) -> Option<Vec<f32>> {
    // SAFETY: AVFAudio calls on objects owned by this function; buffers outlive every use, the
    // input block only hands out a +0 pointer to `in_buf`, which stays alive across `convert`.
    unsafe {
        let file = AVAudioFile::initForReading_error(AVAudioFile::alloc(), &file_url(path)).ok()?;
        let target = mono_16k_float()?;
        let source = file.processingFormat();
        let converter = AVAudioConverter::initFromFormat_toFormat(AVAudioConverter::alloc(), &source, &target)?;
        let mut out: Vec<f32> = Vec::new();
        let in_cap: u32 = 48000;
        loop {
            let Some(in_buf) = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &source, in_cap)
            else {
                break;
            };
            if file.readIntoBuffer_error(&in_buf).is_err() || in_buf.frameLength() == 0 {
                break;
            }
            let ratio = 16000.0 / source.sampleRate();
            // `AVAudioFrameCount(Double(...))` truncates toward zero.
            let cap = (in_buf.frameLength() as f64 * ratio + 32.0) as u32;
            let Some(out_buf) = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &target, cap)
            else {
                break;
            };
            let fed = Cell::new(false);
            let feed = in_buf.clone();
            let block = RcBlock::new(move |_count: u32, status: NonNull<AVAudioConverterInputStatus>| -> *mut AVAudioBuffer {
                if fed.get() {
                    status.write(AVAudioConverterInputStatus::NoDataNow);
                    return std::ptr::null_mut();
                }
                fed.set(true);
                status.write(AVAudioConverterInputStatus::HaveData);
                Retained::as_ptr(&feed) as *mut AVAudioPCMBuffer as *mut AVAudioBuffer
            });
            let mut err = None;
            converter.convertToBuffer_error_withInputFromBlock(&out_buf, Some(&mut err), RcBlock::as_ptr(&block));
            if err.is_some() {
                break;
            }
            let channels = out_buf.floatChannelData();
            if channels.is_null() {
                break;
            }
            let ch = (*channels).as_ptr();
            out.extend_from_slice(std::slice::from_raw_parts(ch, out_buf.frameLength() as usize));
        }
        Some(out)
    }
}

/// Error of [`write_wav_pcm16`].
#[derive(Debug)]
pub(crate) enum WavError {
    /// `stopped()` became true between blocks (Swift throws `CancellationError`).
    Cancelled,
    /// AVAudioFile failure (localized description).
    Failed(String),
}

/// Writes 16 kHz mono PCM16 LE WAV from Float32 through `AVAudioFile(forWriting:settings:
/// commonFormat: .pcmFormatFloat32, interleaved: false)` in 16,000-frame blocks, checking `stopped`
/// before each block (`TinyASR.swift:224-242`).
pub(crate) fn write_wav_pcm16(samples: &[f32], path: &Path, stopped: &dyn Fn() -> bool) -> Result<(), WavError> {
    autoreleasepool(|_| {
        // SAFETY: AVFAudio calls on objects owned by this closure; the buffer's channel pointer is
        // written within its 16,000-frame capacity.
        unsafe {
            let keys: [&NSString; 6] = [
                AVFormatIDKey.expect("AVFormatIDKey"),
                AVSampleRateKey.expect("AVSampleRateKey"),
                AVNumberOfChannelsKey.expect("AVNumberOfChannelsKey"),
                AVLinearPCMBitDepthKey.expect("AVLinearPCMBitDepthKey"),
                AVLinearPCMIsFloatKey.expect("AVLinearPCMIsFloatKey"),
                AVLinearPCMIsBigEndianKey.expect("AVLinearPCMIsBigEndianKey"),
            ];
            let values: [Retained<AnyObject>; 6] = [
                Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_u32(K_AUDIO_FORMAT_LINEAR_PCM)))),
                Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_isize(16000)))),
                Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_isize(1)))),
                Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_isize(16)))),
                Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_bool(false)))),
                Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_bool(false)))),
            ];
            let value_refs: [&AnyObject; 6] = std::array::from_fn(|i| &*values[i]);
            let settings = NSDictionary::from_slices(&keys, &value_refs);
            let file = AVAudioFile::initForWriting_settings_commonFormat_interleaved_error(
                AVAudioFile::alloc(),
                &file_url(path),
                &settings,
                AVAudioCommonFormat::PCMFormatFloat32,
                false,
            )
            .map_err(|e| WavError::Failed(e.localizedDescription().to_string()))?;
            let buffer = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
                AVAudioPCMBuffer::alloc(),
                &file.processingFormat(),
                16000,
            )
            .ok_or_else(|| WavError::Failed(FILE_WRITE_UNKNOWN.into()))?;
            let channels = buffer.floatChannelData();
            if channels.is_null() {
                return Err(WavError::Failed(FILE_WRITE_UNKNOWN.into()));
            }
            let dest = (*channels).as_ptr();
            for chunk in samples.chunks(16000) {
                if stopped() {
                    return Err(WavError::Cancelled);
                }
                std::ptr::copy_nonoverlapping(chunk.as_ptr(), dest, chunk.len());
                buffer.setFrameLength(chunk.len() as u32);
                file.writeFromBuffer_error(&buffer)
                    .map_err(|e| WavError::Failed(e.localizedDescription().to_string()))?;
            }
            Ok(())
        }
    })
}

/// `CocoaError(.fileWriteUnknown).localizedDescription`.
pub(crate) const FILE_WRITE_UNKNOWN: &str = "The file couldn’t be saved.";

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// Byte parity with the verbatim Swift `TinyASR.writeWAV` on the same probe signal
    /// (lab `swiftref/writewav.swift` → sha256 below).
    #[test]
    fn pcm16_wav_matches_swift_avaudiofile_bytes() {
        let mut s: Vec<f32> = (0..40000).map(|i| ((i as f64 * 0.013).sin() as f32) * 1.2 + (i % 7) as f32 / 65536.0).collect();
        s.extend([0.5 / 32767.0, 1.5 / 32767.0, -0.5 / 32767.0, -1.5 / 32767.0, 1.0, -1.0, 2.0, -2.0]);
        let path = std::env::temp_dir().join(format!("ember-asr-wav-{}.wav", crate::segment::uuid_string()));
        write_wav_pcm16(&s, &path, &|| false).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let hex: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(bytes.len(), 84112);
        assert_eq!(hex, "34a7f8ee6543af0c91cb08d5a01cec7d2449049b984e3ae384e32bce429d67ab");
    }
}

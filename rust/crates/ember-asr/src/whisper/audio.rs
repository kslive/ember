//! `AudioProcessor.loadAudioAsFloatArray(fromPath:channelMode: .sumChannels(nil))`
//! (Core/Audio/AudioProcessor.swift:211-433, 497-606, 726-750) over AVFAudio, so the samples are the ones
//! AVAudioFile/AVAudioConverter produce for WhisperKit (a Rust resampler would change tokens).

use std::path::Path;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::{AnyThread, Message};
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioCommonFormat, AVAudioConverter, AVAudioConverterInputStatus,
    AVAudioConverterOutputStatus, AVAudioFile, AVAudioFormat, AVAudioPCMBuffer, AVAudioPacketCount,
};
use objc2_foundation::{NSError, NSURL};

use super::error::WhisperError;

/// `Constants.defaultAudioReadFrameSize` (Models.swift:1559): 30 s at 44.1 kHz.
const DEFAULT_AUDIO_READ_FRAME_SIZE: u32 = 1_323_000;
/// `loadAudioAsFloatArray` converts 10 minutes at a time.
const CHUNK_DURATION: f64 = 60.0 * 10.0;
const TARGET_SAMPLE_RATE: f64 = 16_000.0;

fn native(e: Retained<NSError>) -> WhisperError {
    WhisperError::Native(e.localizedDescription().to_string())
}

/// `AudioProcessor.loadAudioAsFloatArray(fromPath:channelMode:startTime:endTime:)`.
pub(crate) fn load_audio_as_float_array(path: &Path) -> Result<Vec<f32>, WhisperError> {
    if !path.exists() {
        return Err(WhisperError::LoadAudioFailed(format!(
            "Resource path does not exist {}",
            path.display()
        )));
    }
    autoreleasepool(|_| {
        let url = NSURL::from_file_path(path).ok_or_else(|| {
            WhisperError::LoadAudioFailed(format!(
                "Resource path does not exist {}",
                path.display()
            ))
        })?;
        let file = unsafe {
            AVAudioFile::initForReading_commonFormat_interleaved_error(
                AVAudioFile::alloc(),
                &url,
                AVAudioCommonFormat::PCMFormatFloat32,
                false,
            )
        }
        .map_err(native)?;
        let input_sample_rate = unsafe { file.fileFormat().sampleRate() };
        let input_frame_count = unsafe { file.length() } as u32; // AVAudioFrameCount(audioFile.length)
        let input_duration = input_frame_count as f64 / input_sample_rate;
        let end = input_duration;
        let mut current = 0.0f64;
        let mut result: Vec<f32> = Vec::new();
        while current < end {
            let chunk_end = (current + CHUNK_DURATION).min(end);
            autoreleasepool(|_| -> Result<(), WhisperError> {
                let buffer = load_audio(&file, current, Some(chunk_end))?;
                result.extend_from_slice(buffer_samples(&buffer));
                Ok(())
            })?;
            current = chunk_end;
        }
        Ok(result)
    })
}

/// `convertBufferToArray`: channel 0, `frameLength` samples.
fn buffer_samples(buffer: &AVAudioPCMBuffer) -> &[f32] {
    unsafe {
        let data = buffer.floatChannelData();
        if data.is_null() {
            return &[];
        }
        std::slice::from_raw_parts((*data).as_ptr(), buffer.frameLength() as usize)
    }
}

/// `AudioProcessor.loadAudio(fromFile:channelMode:startTime:endTime:maxReadFrameSize:)` (AudioProcessor.swift:227-289).
fn load_audio(
    file: &AVAudioFile,
    start_time: f64,
    end_time: Option<f64>,
) -> Result<Retained<AVAudioPCMBuffer>, WhisperError> {
    unsafe {
        let sample_rate = file.fileFormat().sampleRate();
        let channel_count = file.fileFormat().channelCount();
        let length = file.length();
        let start_frame = (start_time * sample_rate) as i64;
        let end_frame = match end_time {
            Some(end) => ((end * sample_rate) as i64).min(length),
            None => length,
        };
        let frame_count = (end_frame - start_frame) as u32;
        file.setFramePosition(start_frame);

        let output = if sample_rate == 16000.0 && channel_count == 1 {
            let buffer = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
                AVAudioPCMBuffer::alloc(),
                &file.processingFormat(),
                frame_count,
            )
            .ok_or_else(|| WhisperError::LoadAudioFailed("Unable to create audio buffer".into()))?;
            file.readIntoBuffer_frameCount_error(&buffer, frame_count)
                .map_err(|e| {
                    WhisperError::LoadAudioFailed(format!(
                        "Failed to read audio file: {}",
                        e.localizedDescription()
                    ))
                })?;
            Some(buffer)
        } else {
            resample_audio_from_file(file, frame_count, DEFAULT_AUDIO_READ_FRAME_SIZE)
        };
        output.ok_or_else(|| WhisperError::LoadAudioFailed("Failed to process audio buffer".into()))
    }
}

/// `AudioProcessor.resampleAudio(fromFile:toSampleRate:16000 channelCount:1 ...)` (AudioProcessor.swift:364-433).
unsafe fn resample_audio_from_file(
    file: &AVAudioFile,
    frame_count: u32,
    max_read: u32,
) -> Option<Retained<AVAudioPCMBuffer>> {
    unsafe {
        let input_sample_rate = file.fileFormat().sampleRate();
        let input_start = file.framePosition();
        let input_duration = frame_count as f64 / input_sample_rate;
        let end_position = (input_start + frame_count as i64).min(file.length() + 1);
        let output_format = AVAudioFormat::initStandardFormatWithSampleRate_channels(
            AVAudioFormat::alloc(),
            TARGET_SAMPLE_RATE,
            1,
        )?;
        let output = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
            AVAudioPCMBuffer::alloc(),
            &output_format,
            (input_duration * TARGET_SAMPLE_RATE) as u32,
        )?;
        let input = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
            AVAudioPCMBuffer::alloc(),
            &file.processingFormat(),
            max_read,
        )?;
        let mut next = input_start;
        while next < end_position {
            let position = file.framePosition();
            let remaining = (end_position - position) as u32;
            let to_read = remaining.min(max_read);
            next = position + to_read as i64;
            if file
                .readIntoBuffer_frameCount_error(&input, to_read)
                .is_err()
            {
                return None;
            }
            let mono = convert_to_mono(&input)?;
            let resampled = resample_buffer_to(&mono, TARGET_SAMPLE_RATE, 1)?;
            if !append_contents(&output, &resampled) {
                return None;
            }
        }
        Some(output)
    }
}

/// `AudioProcessor.convertToMono(_:mode: .sumChannels(nil))` (AudioProcessor.swift:497-606): sum all
/// channels, then rescale so the mono peak equals the loudest input channel's peak.
unsafe fn convert_to_mono(buffer: &AVAudioPCMBuffer) -> Option<Retained<AVAudioPCMBuffer>> {
    unsafe {
        let channel_count = buffer.format().channelCount() as usize;
        let frame_length = buffer.frameLength() as usize;
        if channel_count <= 1 {
            return Some(buffer.retain());
        }
        let data = buffer.floatChannelData();
        if data.is_null() {
            return None;
        }
        let mono_format = AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
            AVAudioFormat::alloc(),
            AVAudioCommonFormat::PCMFormatFloat32,
            buffer.format().sampleRate(),
            1,
            false,
        )?;
        let mono = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
            AVAudioPCMBuffer::alloc(),
            &mono_format,
            buffer.frameCapacity(),
        )?;
        mono.setFrameLength(buffer.frameLength());
        let mono_data = mono.floatChannelData();
        if mono_data.is_null() {
            return Some(buffer.retain());
        }
        let out = std::slice::from_raw_parts_mut((*mono_data).as_ptr(), frame_length);
        out.fill(0.0);
        let channels: Vec<&[f32]> = (0..channel_count)
            .map(|c| std::slice::from_raw_parts((*data.add(c)).as_ptr(), frame_length))
            .collect();
        // vDSP_maxmgv over each channel.
        let mut max_original_peak = 0f32;
        for ch in &channels {
            let peak = ch.iter().fold(0f32, |m, &x| m.max(x.abs()));
            max_original_peak = max_original_peak.max(peak);
        }
        // vDSP_vadd, channel by channel.
        for ch in &channels {
            for (o, &x) in out.iter_mut().zip(ch.iter()) {
                *o += x;
            }
        }
        let mono_peak = out.iter().fold(0f32, |m, &x| m.max(x.abs()));
        let scale = max_original_peak / mono_peak.max(0.0001);
        // vDSP_vsmul
        for o in out.iter_mut() {
            *o *= scale;
        }
        Some(mono)
    }
}

/// `resampleAudio(fromBuffer:toSampleRate:channelCount:)` + `resampleBuffer(_:with:)`
/// (AudioProcessor.swift:441-495): a fresh converter per read chunk; the input block hands out the same
/// buffer on every pull (`.haveData`) unless it is empty.
unsafe fn resample_buffer_to(
    buffer: &AVAudioPCMBuffer,
    sample_rate: f64,
    channels: u32,
) -> Option<Retained<AVAudioPCMBuffer>> {
    unsafe {
        let output_format = AVAudioFormat::initStandardFormatWithSampleRate_channels(
            AVAudioFormat::alloc(),
            sample_rate,
            channels,
        )?;
        let converter = AVAudioConverter::initFromFormat_toFormat(
            AVAudioConverter::alloc(),
            &buffer.format(),
            &output_format,
        )?;
        let mut capacity = converter.outputFormat().sampleRate() * buffer.frameLength() as f64
            / converter.inputFormat().sampleRate();
        if capacity.fract() != 0.0 {
            capacity = capacity.round_ties_even().max(1.0);
        }
        let converted = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
            AVAudioPCMBuffer::alloc(),
            &converter.outputFormat(),
            capacity as u32,
        )?;
        let input: Retained<AVAudioPCMBuffer> = buffer.retain();
        let block = RcBlock::new(
            move |_count: AVAudioPacketCount,
                  status: NonNull<AVAudioConverterInputStatus>|
                  -> *mut AVAudioBuffer {
                if input.frameLength() == 0 {
                    *status.as_ptr() = AVAudioConverterInputStatus::EndOfStream;
                    std::ptr::null_mut()
                } else {
                    *status.as_ptr() = AVAudioConverterInputStatus::HaveData;
                    Retained::as_ptr(&input) as *mut AVAudioBuffer
                }
            },
        );
        let mut error: Option<Retained<NSError>> = None;
        let status = converter.convertToBuffer_error_withInputFromBlock(
            &converted,
            Some(&mut error),
            RcBlock::as_ptr(&block),
        );
        if status == AVAudioConverterOutputStatus::Error && error.is_some() {
            return None;
        }
        Some(converted)
    }
}

/// WhisperKit's `AVAudioPCMBuffer.appendContents(of:)` (Utilities/Extensions+Internal.swift:86-121).
unsafe fn append_contents(dst: &AVAudioPCMBuffer, src: &AVAudioPCMBuffer) -> bool {
    unsafe {
        let src_format = src.format();
        if !dst.format().isEqual(src_format.as_ref()) {
            return false;
        }
        let dst_data = dst.floatChannelData();
        let src_data = src.floatChannelData();
        if dst_data.is_null() || src_data.is_null() {
            return false;
        }
        let mut count = src.frameLength();
        if dst.frameLength() + count > dst.frameCapacity() {
            count = dst.frameCapacity() - dst.frameLength();
        }
        let stride = dst.stride();
        std::ptr::copy_nonoverlapping(
            (*src_data).as_ptr(),
            (*dst_data)
                .as_ptr()
                .add(stride * dst.frameLength() as usize),
            count as usize * stride,
        );
        dst.setFrameLength(dst.frameLength() + count);
        true
    }
}

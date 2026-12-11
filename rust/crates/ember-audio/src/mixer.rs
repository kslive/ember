//! Port of `Services/Audio/Sources/AudioMixer.swift`.

use std::path::{Path, PathBuf};

use objc2_avf_audio::{AVEncoderAudioQualityKey, AVFormatIDKey, AVNumberOfChannelsKey, AVSampleRateKey};
use objc2_foundation::NSNumber;

use crate::av::{AudioFile, ConvertStatus, Converter, Format, PcmBuffer, number_settings};

const SR: f64 = 16000.0;
const DUCK_THRESHOLD: f32 = 0.01;
const DUCK_GAIN: f32 = 0.6;
/// `kAudioFormatMPEG4AAC` ('aac ').
const K_AUDIO_FORMAT_MPEG4_AAC: u32 = 0x6161_6320;
/// `AVAudioQuality.medium.rawValue`.
const AV_AUDIO_QUALITY_MEDIUM: isize = 0x40;

pub struct AudioMixer;

impl AudioMixer {
    /// Decode both files to 16 kHz mono, ducking-mix, encode AAC m4a at `output`
    /// (AudioMixer.swift:13-20). Blocking — call off the main thread.
    pub fn mix(mic: Option<&Path>, system: Option<&Path>, output: &Path) -> Option<PathBuf> {
        let mic_s = mic.and_then(Self::decode_16k_mono);
        let sys_s = system.and_then(Self::decode_16k_mono);
        if mic_s.is_none() && sys_s.is_none() {
            return None;
        }
        let out = Self::mix_samples(mic_s.as_deref().unwrap_or(&[]), sys_s.as_deref().unwrap_or(&[]));
        let fallback = || mic.or(system).map(Path::to_path_buf);
        if out.is_empty() {
            return fallback();
        }
        if Self::encode_m4a(&out, output) { Some(output.to_path_buf()) } else { fallback() }
    }

    /// Index-aligned mix with adaptive ducking per 1600-sample window and ±1 clipping
    /// (AudioMixer.swift:28-56). Shorter stream padded with silence.
    pub fn mix_samples(mic: &[f32], system: &[f32]) -> Vec<f32> {
        let n = mic.len().max(system.len());
        if n == 0 {
            return Vec::new();
        }
        let mut out = vec![0.0f32; n];
        let win = 1600;
        let mut i = 0;
        while i < n {
            let end = (i + win).min(n);
            let mut sum: f32 = 0.0;
            let mut cnt = 0usize;
            for &v in &mic[i.min(mic.len())..end.min(mic.len())] {
                sum += v * v;
                cnt += 1;
            }
            let mic_rms = if cnt > 0 { (sum / cnt as f32).sqrt() } else { 0.0 };
            let gain: f32 = if mic_rms > DUCK_THRESHOLD { DUCK_GAIN } else { 1.0 };
            for (j, o) in out.iter_mut().enumerate().take(end).skip(i) {
                let a = mic.get(j).copied().unwrap_or(0.0);
                let b = system.get(j).copied().unwrap_or(0.0);
                *o = (a + b * gain).clamp(-1.0, 1.0);
            }
            i = end;
        }
        out
    }

    /// Spill 16 kHz mono Float32 samples to a CAF (65536-frame chunks). `None` on empty
    /// input or any failure (AudioMixer.swift:63-89).
    pub fn write_samples_16k(samples: &[f32], url: &Path) -> Option<PathBuf> {
        if samples.is_empty() {
            return None;
        }
        let _ = std::fs::remove_file(url);
        let fmt = Format::float32(SR, 1)?;
        let file = AudioFile::create_float32(url, &fmt).ok()?;
        for chunk in samples.chunks(65536) {
            let buf = PcmBuffer::from_channels(&fmt, &[chunk])?;
            file.write(&buf).ok()?;
        }
        Some(url.to_path_buf())
    }

    /// Decode any audio file to 16 kHz mono Float32 via AVAudioFile + AVAudioConverter,
    /// reading in 65536-frame chunks and flushing the resampler tail (AudioMixer.swift:92-139).
    pub fn decode_16k_mono(url: &Path) -> Option<Vec<f32>> {
        if !url.exists() {
            return None;
        }
        let file = AudioFile::open(url).ok()?;
        let in_fmt = file.processing_format();
        let out_fmt = Format::float32(SR, 1)?;
        let conv = Converter::new(&in_fmt, &out_fmt)?;
        let frames = u32::try_from(file.length()).ok()?;
        if frames == 0 {
            return None;
        }
        let in_buf = PcmBuffer::new(&in_fmt, frames)?;
        in_buf.set_frame_length(0);
        let ch = in_fmt.channel_count() as usize;
        while file.frame_position() < file.length() {
            let tmp = PcmBuffer::new(&in_fmt, 65536)?;
            file.read(&tmp).ok()?;
            let got = tmp.frame_length();
            if got == 0 {
                break;
            }
            let dst = in_buf.frame_length();
            // Swift memcpy's into raw channel pointers; bound to capacity defensively.
            let take = got.min(in_buf.frame_capacity() - dst);
            in_buf.set_frame_length(dst + take);
            for c in 0..ch {
                if let (Some(src), Some(out)) = (tmp.channel(c), in_buf.channel(c)) {
                    let out_ptr = out.as_ptr() as *mut f32;
                    unsafe {
                        std::ptr::copy_nonoverlapping(src.as_ptr(), out_ptr.add(dst as usize), take as usize)
                    };
                }
            }
        }
        if in_buf.frame_length() == 0 {
            return None;
        }
        let cap = (frames as f64 * SR / in_fmt.sample_rate() + 1024.0) as u32;
        let out_buf = PcmBuffer::new(&out_fmt, cap)?;
        let mut out = Vec::with_capacity(cap as usize);
        loop {
            out_buf.set_frame_length(0);
            let (st, ok) = conv.convert_eos(&out_buf, &in_buf);
            if !ok {
                return None;
            }
            if let Some(s) = out_buf.channel(0) {
                out.extend_from_slice(s);
            }
            if st == ConvertStatus::EndOfStream || st == ConvertStatus::Error || out_buf.frame_length() == 0 {
                break;
            }
        }
        Some(out)
    }

    /// AAC 16 kHz mono, quality medium, 16000-frame chunks (AudioMixer.swift:141-170).
    pub fn encode_m4a(samples: &[f32], url: &Path) -> bool {
        let _ = std::fs::remove_file(url);
        let settings = unsafe {
            match (AVFormatIDKey, AVSampleRateKey, AVNumberOfChannelsKey, AVEncoderAudioQualityKey) {
                (Some(f), Some(r), Some(c), Some(q)) => number_settings(&[
                    (f, NSNumber::new_u32(K_AUDIO_FORMAT_MPEG4_AAC)),
                    (r, NSNumber::new_f64(SR)),
                    (c, NSNumber::new_isize(1)),
                    (q, NSNumber::new_isize(AV_AUDIO_QUALITY_MEDIUM)),
                ]),
                _ => return false,
            }
        };
        let Ok(file) = AudioFile::create_with_settings(url, &settings) else { return false };
        let Some(fmt) = Format::float32(SR, 1) else { return false };
        for chunk in samples.chunks(16000) {
            let Some(buf) = PcmBuffer::from_channels(&fmt, &[chunk]) else { return false };
            if file.write(&buf).is_err() {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    //! Port of `Tests/AudioMixerTests.swift`.
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    #[test]
    fn test_empty_inputs() {
        assert!(AudioMixer::mix_samples(&[], &[]).is_empty());
    }

    #[test]
    fn test_mic_only_passthrough() {
        let out = AudioMixer::mix_samples(&[0.5, 0.5, 0.5], &[]);
        assert_eq!(out.len(), 3);
        assert!((out[0] - 0.5).abs() < 0.0001);
    }

    #[test]
    fn test_pads_shorter_stream_to_max() {
        assert_eq!(AudioMixer::mix_samples(&[0.1; 10], &[0.1; 25]).len(), 25);
    }

    #[test]
    fn test_clipping_clamps() {
        assert!((AudioMixer::mix_samples(&[0.9], &[0.9])[0] - 1.0).abs() < 0.0001);
    }

    #[test]
    fn test_no_duck_when_mic_silent() {
        assert!((AudioMixer::mix_samples(&[0.0, 0.0], &[0.5, 0.5])[0] - 0.5).abs() < 0.0001);
    }

    #[test]
    fn test_ducks_system_when_mic_loud() {
        let out = AudioMixer::mix_samples(&[0.2, 0.2], &[0.5, 0.5]);
        assert!((out[0] - (0.2 + 0.5 * 0.6)).abs() < 0.0001);
    }

    #[test]
    fn test_write_samples_16k_round_trip() {
        let url = tmp(&format!("ember-spill-{}.caf", std::process::id()));
        let samples: Vec<f32> = (0..16000).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        assert!(AudioMixer::write_samples_16k(&samples, &url).is_some());
        let back = AudioMixer::decode_16k_mono(&url).expect("decode");
        let _ = std::fs::remove_file(&url);
        assert_eq!(back.len(), samples.len());
        for i in (0..back.len().min(samples.len())).step_by(997) {
            assert!((back[i] - samples[i]).abs() < 0.001, "i={i}");
        }
    }

    #[test]
    fn test_write_samples_16k_empty_returns_nil() {
        assert!(AudioMixer::write_samples_16k(&[], &tmp("ember-spill-empty.caf")).is_none());
    }

    #[test]
    fn mix_encodes_m4a() {
        let a = tmp(&format!("ember-mix-a-{}.caf", std::process::id()));
        let out = tmp(&format!("ember-mix-{}.m4a", std::process::id()));
        let samples: Vec<f32> = (0..32000).map(|i| (i as f32 * 0.02).sin() * 0.3).collect();
        AudioMixer::write_samples_16k(&samples, &a).unwrap();
        assert_eq!(AudioMixer::mix(Some(&a), None, &out).as_deref(), Some(out.as_path()));
        let back = AudioMixer::decode_16k_mono(&out).unwrap();
        assert!(back.len() >= 32000);
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&out);
        assert!(AudioMixer::mix(None, None, &out).is_none());
    }
}

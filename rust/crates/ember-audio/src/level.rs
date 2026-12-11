//! Port of `Core/Sources/Audio/AudioLevel.swift`: shared RMS / peak / meter math.

/// Number of equalizer bars (`RecordingEngine.levels`, 15 slots).
pub const LEVEL_BARS: usize = 15;

pub struct AudioLevel;

impl AudioLevel {
    /// Root-mean-square (Float32 accumulation, like Swift); 0 for an empty slice.
    pub fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let mut sum: f32 = 0.0;
        for &s in samples {
            sum += s * s;
        }
        (sum / samples.len() as f32).sqrt()
    }

    /// Max |sample|; 0 for an empty slice.
    pub fn peak(samples: &[f32]) -> f32 {
        let mut m: f32 = 0.0;
        for &s in samples {
            let a = s.abs();
            if a > m {
                m = a;
            }
        }
        m
    }

    /// RMS → 0…1 meter value: `min(1, sqrt(rms) * 3)` in Double (CGFloat).
    pub fn meter(rms: f32) -> f64 {
        f64::min(1.0, (rms as f64).sqrt() * 3.0)
    }

    /// Leading samples to drop as silence: index of the first |s| > threshold minus
    /// `lead_in`, floored at 0 (`samples.len() - lead_in` when all silent).
    pub fn leading_silence(samples: &[f32], threshold: f32, lead_in: usize) -> usize {
        let mut i = 0;
        while i < samples.len() && samples[i].abs() <= threshold {
            i += 1;
        }
        i.saturating_sub(lead_in)
    }

    /// Default `leadIn` of `leadingSilence` (1600 samples = 100 ms @ 16 kHz).
    pub const DEFAULT_LEAD_IN: usize = 1600;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_peak_meter() {
        assert_eq!(AudioLevel::rms(&[]), 0.0);
        assert!((AudioLevel::rms(&[0.5, -0.5]) - 0.5).abs() < 1e-7);
        assert_eq!(AudioLevel::peak(&[0.1, -0.7, 0.3]), 0.7);
        assert_eq!(AudioLevel::meter(0.0), 0.0);
        assert!((AudioLevel::meter(0.01) - 0.3).abs() < 1e-6);
        assert_eq!(AudioLevel::meter(0.5), 1.0);
    }

    #[test]
    fn leading_silence() {
        let mut s = vec![0.0f32; 5000];
        s[4000] = 0.5;
        assert_eq!(AudioLevel::leading_silence(&s, 0.02, 1600), 2400);
        assert_eq!(AudioLevel::leading_silence(&[0.0; 10], 0.02, 1600), 0);
        assert_eq!(AudioLevel::leading_silence(&vec![0.0; 3000], 0.02, 1600), 1400);
    }
}

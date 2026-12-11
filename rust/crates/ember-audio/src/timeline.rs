//! Shared 16 kHz timeline of the live mic/system accumulators (RecordingEngine.swift:265-310).
//! Both channels are positioned by capture host time on the shared mach clock: the FIRST
//! buffer of either channel anchors t = 0; gaps are zero-filled (capped below 1 h); early
//! buffers are simply appended (never trimmed/overwritten).

use crate::av::seconds_for_host_time;

/// Live sample rate.
pub const LIVE_RATE: f64 = 16000.0;
/// Max zero-fill per gap (exclusive): 16000 · 3600.
pub const MAX_GAP_SAMPLES: usize = 16000 * 3600;
/// Initial reservation of each accumulator (30 min).
pub const RESERVE_SAMPLES: usize = 16000 * 60 * 30;

#[derive(Default)]
pub struct LiveTimeline {
    pub mic: Vec<f32>,
    pub system: Vec<f32>,
    /// 0 = not yet anchored.
    pub anchor_host: u64,
    logged_mic_start: bool,
    logged_sys_start: bool,
}

/// `Int(max(0, sec * 16000))` — truncation toward zero.
pub fn samples_for_seconds(sec: f64) -> usize {
    f64::max(0.0, sec * LIVE_RATE) as usize
}

impl LiveTimeline {
    /// Clear + reserve 30 min each, un-anchor (`startThrowing`); also resets the log flags.
    pub fn begin(&mut self) {
        self.mic = Vec::with_capacity(RESERVE_SAMPLES);
        self.system = Vec::with_capacity(RESERVE_SAMPLES);
        self.anchor_host = 0;
        self.logged_mic_start = false;
        self.logged_sys_start = false;
    }

    /// `reset()`: empty accumulators, un-anchor.
    pub fn clear(&mut self) {
        self.mic = Vec::new();
        self.system = Vec::new();
        self.anchor_host = 0;
    }

    /// `offsetSamples(forHost:)`.
    pub fn offset_samples(&mut self, host: u64) -> usize {
        if self.anchor_host == 0 {
            self.anchor_host = host;
            return 0;
        }
        let sec = seconds_for_host_time(host) - seconds_for_host_time(self.anchor_host);
        samples_for_seconds(sec)
    }

    /// `padSilence(_:toOffset:)`.
    pub fn pad_silence(acc: &mut Vec<f32>, offset: usize) {
        if offset > acc.len() {
            let gap = offset - acc.len();
            if gap < MAX_GAP_SAMPLES {
                acc.resize(offset, 0.0);
            }
        }
    }

    /// Mic samples (already 16 kHz mono) captured at `host` (`accumulateLive`).
    pub fn append_mic(&mut self, samples: &[f32], host: u64) {
        let offset = self.offset_samples(host);
        Self::pad_silence(&mut self.mic, offset);
        self.mic.extend_from_slice(samples);
        if !self.logged_mic_start {
            self.logged_mic_start = true;
            crate::logger("audio").info(&format!("mic first samples @ {:.2}s", offset as f64 / LIVE_RATE));
        }
    }

    /// System samples captured at `host` (`appendSystemLive`).
    pub fn append_system(&mut self, samples: &[f32], host: u64) {
        let offset = self.offset_samples(host);
        Self::pad_silence(&mut self.system, offset);
        self.system.extend_from_slice(samples);
        if !self.logged_sys_start {
            self.logged_sys_start = true;
            crate::logger("audio").info(&format!("system first samples @ {:.2}s", offset as f64 / LIVE_RATE));
        }
    }
}

/// `Array(acc[index...])`, empty when `index` is out of range.
pub fn slice_from(acc: &[f32], index: isize) -> Vec<f32> {
    if index < 0 || index as usize >= acc.len() { Vec::new() } else { acc[index as usize..].to_vec() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::av::host_time_for_seconds;

    fn host(sec: f64) -> u64 {
        host_time_for_seconds(1000.0 + sec)
    }

    #[test]
    fn first_buffer_of_either_channel_anchors() {
        let mut t = LiveTimeline::default();
        t.begin();
        // System arrives first at t=0, mic 0.5 s later.
        t.append_system(&[0.1; 160], host(0.0));
        t.append_mic(&[0.2; 160], host(0.5));
        assert_eq!(t.system.len(), 160);
        assert_eq!(t.mic.len(), 8000 + 160);
        assert!(t.mic[..8000].iter().all(|&s| s == 0.0));
        assert_eq!(t.mic[8000], 0.2);
    }

    #[test]
    fn gap_fill_and_no_trim() {
        let mut t = LiveTimeline::default();
        t.begin();
        t.append_mic(&[1.0; 1600], host(0.0));
        // Early buffer (offset 0.05 s < count) → appended, never trimmed.
        t.append_mic(&[2.0; 1600], host(0.05));
        assert_eq!(t.mic.len(), 3200);
        // Gap: buffer at 1.0 s → zero-fill to 16000.
        t.append_mic(&[3.0; 10], host(1.0));
        assert_eq!(t.mic.len(), 16000 + 10);
        assert_eq!(t.mic[15999], 0.0);
        assert_eq!(t.mic[16000], 3.0);
    }

    #[test]
    fn gaps_of_an_hour_or_more_are_ignored() {
        let mut t = LiveTimeline::default();
        t.begin();
        t.append_system(&[1.0; 10], host(0.0));
        t.append_system(&[1.0; 10], host(3601.0));
        assert_eq!(t.system.len(), 20);
        let mut acc = vec![0.0; 5];
        LiveTimeline::pad_silence(&mut acc, 5 + MAX_GAP_SAMPLES - 1);
        assert_eq!(acc.len(), 5 + MAX_GAP_SAMPLES - 1);
    }

    #[test]
    fn truncation_and_slices() {
        assert_eq!(samples_for_seconds(-1.0), 0);
        assert_eq!(samples_for_seconds(0.99999 / 16000.0), 0);
        assert_eq!(samples_for_seconds(1.5), 24000);
        assert_eq!(slice_from(&[1.0, 2.0, 3.0], 1), vec![2.0, 3.0]);
        assert!(slice_from(&[1.0], 1).is_empty());
        assert!(slice_from(&[1.0], -1).is_empty());
    }
}

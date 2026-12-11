//! `EnergyVAD` (Core/Audio/EnergyVAD.swift) + `VADAudioChunker` (Core/Audio/AudioChunker.swift:40-106).

use super::{SAMPLE_RATE, accel};

/// EnergyVAD defaults (EnergyVAD.swift:16-28): frameLength 0.1 s, overlap 0, energyThreshold 0.02.
const FRAME_LENGTH_SAMPLES: usize = SAMPLE_RATE / 10;
const FRAME_OVERLAP_SAMPLES: usize = 0;
const ENERGY_THRESHOLD: f32 = 0.02;
/// `VADAudioChunker(windowPadding: 16000)`: "stop up to 1.0 s early" to prevent end-of-clip hallucinations.
const WINDOW_PADDING: usize = 16_000;

/// `EnergyVAD.voiceActivity(in:)` → `AudioProcessor.calculateVoiceActivityInChunks`
/// (AudioProcessor.swift:657-676): per-frame RMS (`vDSP_rmsqv`) `> threshold`.
pub(crate) fn voice_activity(waveform: &[f32]) -> Vec<bool> {
    let count = waveform.len().div_ceil(FRAME_LENGTH_SAMPLES);
    (0..count)
        .map(|i| {
            let start = i * FRAME_LENGTH_SAMPLES;
            let end = (start + FRAME_LENGTH_SAMPLES + FRAME_OVERLAP_SAMPLES).min(waveform.len());
            accel::rms(&waveform[start..end]) > ENERGY_THRESHOLD
        })
        .collect()
}

/// `VoiceActivityDetector.findLongestSilence(in:)` (VoiceActivityDetector.swift:95-125).
pub(crate) fn find_longest_silence(vad: &[bool]) -> Option<(usize, usize)> {
    let mut best = None;
    let mut longest = 0;
    let mut i = 0;
    while i < vad.len() {
        if vad[i] {
            i += 1;
        } else {
            let mut end = i;
            while end < vad.len() && !vad[end] {
                end += 1;
            }
            if end - i > longest {
                longest = end - i;
                best = Some((i, end));
            }
            i = end;
        }
    }
    best
}

/// `splitOnMiddleOfLongestSilence` (AudioChunker.swift:51-61): only the 2nd half is searched.
fn split_on_middle_of_longest_silence(audio: &[f32], start: usize, end: usize) -> usize {
    let mid = start + (end - start) / 2;
    let vad = voice_activity(&audio[mid..end]);
    match find_longest_silence(&vad) {
        Some((s, e)) => mid + (s + (e - s) / 2) * FRAME_LENGTH_SAMPLES,
        None => end,
    }
}

/// `VADAudioChunker.chunkAll` with `clipTimestamps = []` (one seek clip `[0, count)`).
/// Returns `(seekOffsetIndex, samples range)` pairs; chunks are contiguous.
pub(crate) fn chunk_all(
    audio: &[f32],
    max_chunk_length: usize,
) -> Vec<(usize, std::ops::Range<usize>)> {
    if audio.len() <= max_chunk_length {
        return vec![(0, 0..audio.len())];
    }
    let (clip_start, clip_end) = (0usize, audio.len());
    let mut chunks = Vec::new();
    let mut start = clip_start;
    while (start as isize) < clip_end as isize - WINDOW_PADDING as isize {
        let mut end = clip_end;
        if start + max_chunk_length < end {
            end = split_on_middle_of_longest_silence(
                audio,
                start,
                audio.len().min(start + max_chunk_length),
            );
        }
        if end <= start {
            break;
        }
        chunks.push((start, start..end));
        start = end;
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_audio_is_one_chunk() {
        let a = vec![0.0; 1000];
        assert_eq!(chunk_all(&a, 480_000), vec![(0, 0..1000)]);
    }

    #[test]
    fn splits_in_middle_of_longest_silence_in_second_half() {
        // 40 s: loud everywhere except a 2 s gap at 20..22 s.
        let mut a = vec![0.5f32; 40 * SAMPLE_RATE];
        for s in &mut a[20 * SAMPLE_RATE..22 * SAMPLE_RATE] {
            *s = 0.0;
        }
        let chunks = chunk_all(&a, 480_000);
        assert_eq!(chunks.len(), 2);
        // silence frames 50..70 of the 2nd half (which starts at 15 s) → mid frame 60 → 15 s + 6 s = 21 s.
        assert_eq!(chunks[0], (0, 0..21 * SAMPLE_RATE));
        assert_eq!(chunks[1].0, 21 * SAMPLE_RATE);
        assert_eq!(chunks[1].1.end, 40 * SAMPLE_RATE);
    }

    #[test]
    fn trailing_second_is_not_chunked() {
        // 30.5 s of speech: first chunk ends at 30 s (no silence); the last 0.5 s < windowPadding → dropped.
        let a = vec![0.5f32; 30 * SAMPLE_RATE + SAMPLE_RATE / 2];
        let chunks = chunk_all(&a, 480_000);
        assert_eq!(chunks, vec![(0, 0..480_000)]);
    }

    #[test]
    fn longest_silence_first_wins_ties() {
        assert_eq!(
            find_longest_silence(&[true, false, false, true, false, false]),
            Some((1, 3))
        );
        assert_eq!(find_longest_silence(&[true, true]), None);
    }
}

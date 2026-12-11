//! Live transcription loops while recording (`App/Sources/AppModel.swift:236-445`): the
//! growing-window loop for Whisper / GigaAM and the per-channel streaming loop for TinyASR.
//!
//! The app supplies capture access and UI sinks through [`LiveHost`]; the loops run on the caller's
//! thread (spawn one) until the [`Cancel`] token fires or recording ends.

use std::cell::Cell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ember_core::{
    AppLanguage, LiveMerge, SettingsStore, TranscriptMerge, TranscriptSegment, TranscriptSource, TranscriptionCatalog,
    TranscriptionEngine,
};

use crate::cancel::Cancel;
use crate::service::{TranscriptionService, TranscriptionStatus};
use crate::tinyasr::TinyASRError;

/// Peak gate: skip transcription only when a window is TRULY silent (`AppModel.silencePeak`).
pub const SILENCE_PEAK: f32 = 0.02;

/// `AudioLevel.peak` — max |sample| (`Core/Audio/AudioLevel.swift:26-42`).
pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, &x| if x.abs() > m { x.abs() } else { m })
}

/// `AudioLevel.leadingSilence(_:threshold:leadIn:)`: leading samples to drop (first sample above
/// `threshold` minus `lead_in` of context); `samples.len()`-ish when all silent.
pub fn leading_silence(samples: &[f32], threshold: f32, lead_in: usize) -> usize {
    let i = samples.iter().position(|x| x.abs() > threshold).unwrap_or(samples.len());
    i.saturating_sub(lead_in)
}

/// What the live loops need from the app (`AppModel` + `RecordingEngine`). Called from the loop
/// thread; UI sinks should hop to the main thread themselves.
pub trait LiveHost: Send + Sync {
    /// `isRecordingActive`.
    fn is_recording_active(&self) -> bool;
    /// `engine.status == .recording` (false while paused).
    fn is_capturing(&self) -> bool;
    /// `recordingId == meetingId`.
    fn is_current_recording(&self, meeting_id: &str) -> bool;
    /// `liveMicCount()` / `liveSystemCount()` (16 kHz accumulator length on the capture clock).
    fn live_count(&self, source: TranscriptSource) -> usize;
    /// `liveMicSlice(from:)` / `liveSystemSlice(from:)`; out of range → empty.
    fn live_slice(&self, source: TranscriptSource, from: usize) -> Vec<f32>;
    /// `liveSegments = …`. Must not block (post FIFO to the main thread); may be called while a
    /// loop-internal lock is held.
    fn set_live_segments(&self, segments: Vec<TranscriptSegment>);
    /// `updateLiveOverlay()`.
    fn update_live_overlay(&self);
    /// `reportTinyASRLiveFailure` side effects (private log + `toast.tinyASRLiveFailed` error
    /// toast). Called at most once per session.
    fn report_tinyasr_live_failure(&self, message: &str);
}

/// Growing-window state of one channel (`AppModel.LiveState`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveState {
    pub confirmed: Vec<TranscriptSegment>,
    pub confirmed_samples: usize,
    pub live: Vec<TranscriptSegment>,
    /// Accumulator size at the last decode.
    pub last_total: usize,
    /// True once the tail was decoded after speech stopped (one settling pass).
    pub settled: bool,
}

/// `whisperLang()` — the UI language always drives Whisper (never auto-detect).
pub fn whisper_lang() -> String {
    AppLanguage::current().raw_value().to_string()
}

/// Folds a freshly transcribed tail of ONE source into its growing-window state
/// (`advanceLive`, `AppModel.swift:404-445`). `tail_from` is evaluated lazily.
pub fn advance_live(
    service: &TranscriptionService,
    state: LiveState,
    meeting_id: &str,
    source: TranscriptSource,
    total: usize,
    tail_from: &dyn Fn(usize) -> Vec<f32>,
) -> LiveState {
    let mut s = state;
    if total.saturating_sub(s.confirmed_samples) <= 16000 {
        return s;
    }
    let delta_loud = total > s.last_total && peak(&tail_from(s.confirmed_samples.max(s.last_total))) > SILENCE_PEAK;
    if !delta_loud && s.settled {
        s.last_total = total;
        return s;
    }
    let raw_tail = tail_from(s.confirmed_samples);
    if peak(&raw_tail) <= SILENCE_PEAK {
        s.last_total = total;
        s.settled = true;
        return s;
    }
    let lead = leading_silence(&raw_tail, SILENCE_PEAK, 1600);
    let tail = &raw_tail[lead..];
    let base = (s.confirmed_samples + lead) as f64 / 16000.0;
    let lang = whisper_lang();
    let segs = service.transcribe_samples(tail, meeting_id, Some(&lang), false, false);
    s.last_total = total;
    s.settled = !delta_loud;
    if segs.is_empty() {
        return s;
    }
    let adjusted: Vec<TranscriptSegment> = segs
        .iter()
        .map(|seg| TranscriptSegment::new(meeting_id, seg.text.clone(), seg.start_seconds + base, seg.end_seconds + base, source))
        .collect();
    let merged = LiveMerge::apply(&s.confirmed, &adjusted, s.confirmed_samples as i64, total as i64);
    if total - s.confirmed_samples > 480_000 {
        s.confirmed = merged.live.clone();
        s.confirmed_samples = total;
        s.live = merged.live;
    } else {
        s.confirmed = merged.confirmed;
        s.confirmed_samples = merged.confirmed_samples.max(0) as usize;
        s.live = merged.live;
    }
    s
}

/// `startLiveLoop` body: loads the selected model, then runs the engine's live loop until
/// `cancel` fires or recording stops. The caller resets `liveSegments` beforehand.
pub fn run_live_loop(service: &TranscriptionService, host: &Arc<dyn LiveHost>, meeting_id: &str, cancel: &Cancel) {
    let model = SettingsStore::current_whisper_model_id();
    service.ensure_loaded(&model);
    if cancel.is_cancelled() || !host.is_recording_active() {
        return;
    }
    if TranscriptionCatalog::engine(&model) == TranscriptionEngine::TinyASR {
        run_tinyasr_live_loop(service, host, meeting_id, cancel);
        return;
    }
    let (mut mic, mut sys) = (LiveState::default(), LiveState::default());
    let mut sleep = Duration::from_millis(1800);
    while !cancel.is_cancelled() && host.is_recording_active() {
        cancel.sleep(sleep);
        if cancel.is_cancelled() || !host.is_capturing() || !service.is_ready() {
            continue;
        }
        let t0 = Instant::now();
        mic = advance_live(service, mic, meeting_id, TranscriptSource::Mic, host.live_count(TranscriptSource::Mic), &|from| {
            host.live_slice(TranscriptSource::Mic, from)
        });
        sys = advance_live(service, sys, meeting_id, TranscriptSource::System, host.live_count(TranscriptSource::System), &|from| {
            host.live_slice(TranscriptSource::System, from)
        });
        if cancel.is_cancelled() {
            break;
        }
        host.set_live_segments(TranscriptMerge::merge(&mic.live, &sys.live));
        host.update_live_overlay();
        // Adaptive pacing: never stack decode cycles (1.8–4.0 s).
        sleep = Duration::from_secs_f64(t0.elapsed().as_secs_f64().clamp(1.8, 4.0));
    }
}

/// `TinyLiveTranscript`: per-channel rows + the once-per-session failure flag.
#[derive(Default)]
struct TinyLiveTranscript {
    mic: Vec<TranscriptSegment>,
    system: Vec<TranscriptSegment>,
    reported_error: bool,
}

fn report_failure(host: &Arc<dyn LiveHost>, output: &Mutex<TinyLiveTranscript>, message: &str) {
    {
        let mut o = output.lock().unwrap_or_else(|e| e.into_inner());
        if o.reported_error {
            return;
        }
        o.reported_error = true;
    }
    crate::diag::log().error(&format!("tinyasr live failed: {message}"));
    host.report_tinyasr_live_failure(message);
}

/// `runTinyASRLiveLoop`: one recognizer process per channel in parallel, plus the overlay
/// refresh every 1.8 s while recording.
fn run_tinyasr_live_loop(service: &TranscriptionService, host: &Arc<dyn LiveHost>, meeting_id: &str, cancel: &Cancel) {
    let output = Mutex::new(TinyLiveTranscript::default());
    let group = Cancel::new();
    let _link = {
        let g = group.clone();
        cancel.on_cancel(move || g.cancel())
    };
    std::thread::scope(|scope| {
        for source in [TranscriptSource::Mic, TranscriptSource::System] {
            let (group, output) = (&group, &output);
            scope.spawn(move || consume_tinyasr_audio(service, host, meeting_id, source, output, group));
        }
        while !group.is_cancelled() && host.is_recording_active() {
            if !group.sleep(Duration::from_millis(1800)) {
                break;
            }
            if host.is_capturing() {
                host.update_live_overlay();
            }
        }
        group.cancel();
    });
}

/// `consumeTinyASRAudio`: feeds every captured sample once in 3200-sample (0.2 s) blocks every
/// 100 ms and folds commits/partials into the channel's rows (`AppModel.swift:326-383`).
fn consume_tinyasr_audio(
    service: &TranscriptionService,
    host: &Arc<dyn LiveHost>,
    meeting_id: &str,
    source: TranscriptSource,
    output: &Mutex<TinyLiveTranscript>,
    cancel: &Cancel,
) {
    let stream = match service.make_tinyasr_live_stream(meeting_id) {
        Ok(Some(stream)) => Arc::new(stream),
        Ok(None) => {
            let message = match service.status() {
                TranscriptionStatus::Error(e) => e,
                _ => "The live recognizer was not loaded.".to_string(),
            };
            report_failure(host, output, &message);
            return;
        }
        Err(e) => {
            if !cancel.is_cancelled() && host.is_current_recording(meeting_id) {
                report_failure(host, output, &e.to_string());
            }
            return;
        }
    };
    let _on_cancel = {
        let s = stream.clone();
        cancel.on_cancel(move || s.stop())
    };
    let (fed, max_peak, commits, partials) = (Cell::new(0usize), Cell::new(0f32), Cell::new(0usize), Cell::new(0usize));
    crate::diag::log().notice(&format!("tinyasr live {source:?}: stream started"));
    let result = (|| -> Result<(), TinyASRError> {
        let mut cursor = 0usize;
        let mut committed: Vec<TranscriptSegment> = Vec::new();
        let mut partial: Option<TranscriptSegment> = None;
        while !cancel.is_cancelled() && host.is_recording_active() {
            if !cancel.sleep(Duration::from_millis(100)) {
                return Err(TinyASRError::Cancelled);
            }
            if !host.is_capturing() || !host.is_current_recording(meeting_id) {
                continue;
            }
            // Accumulator indices use the shared capture clock and include silence.
            let samples = host.live_slice(source, cursor);
            for block in samples.chunks(3200) {
                if cancel.is_cancelled() {
                    return Err(TinyASRError::Cancelled);
                }
                let updates = stream.push(block)?;
                fed.set(fed.get() + block.len());
                max_peak.set(max_peak.get().max(crate::diag::peak(block)));
                commits.set(commits.get() + updates.iter().map(|u| u.committed.len()).sum::<usize>());
                partials.set(partials.get() + updates.iter().filter(|u| u.partial.is_some()).count());
                if cancel.is_cancelled() {
                    return Err(TinyASRError::Cancelled);
                }
                if !host.is_current_recording(meeting_id) || !host.is_recording_active() {
                    return Ok(());
                }
                cursor += block.len();
                let previous_count = committed.len();
                let previous_partial = partial.clone();
                for update in updates {
                    let had_commits = !update.committed.is_empty();
                    for mut segment in update.committed {
                        segment.source = source;
                        committed.push(segment);
                    }
                    let mut next_partial = update.partial;
                    if let Some(p) = next_partial.as_mut() {
                        p.source = source;
                        if !had_commits && let Some(old) = &partial {
                            p.id = old.id.clone();
                        }
                    }
                    partial = next_partial;
                }
                if committed.len() != previous_count || partial != previous_partial {
                    let mut rows = committed.clone();
                    rows.extend(partial.clone());
                    // Post while holding `output` so mic/system merges reach the host in order
                    // (Swift assigns on the main actor, AppModel.swift:368-372).
                    let mut o = output.lock().unwrap_or_else(|e| e.into_inner());
                    if source == TranscriptSource::Mic {
                        o.mic = rows;
                    } else {
                        o.system = rows;
                    }
                    host.set_live_segments(TranscriptMerge::merge(&o.mic, &o.system));
                }
            }
        }
        Ok(())
    })();
    stream.stop();
    crate::diag::log().notice(&format!(
        "tinyasr live {source:?}: fed {:.1}s peak={:.4} commits={} partials={} end={:?}",
        fed.get() as f64 / 16000.0,
        max_peak.get(),
        commits.get(),
        partials.get(),
        result.as_ref().err()
    ));
    match result {
        Ok(()) | Err(TinyASRError::Cancelled) => {}
        Err(e) => {
            if !cancel.is_cancelled() && host.is_current_recording(meeting_id) {
                report_failure(host, output, &e.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_silence_keeps_lead_in() {
        let mut x = vec![0.0f32; 5000];
        x[4000] = 0.5;
        assert_eq!(leading_silence(&x, SILENCE_PEAK, 1600), 2400);
        assert_eq!(leading_silence(&[0.5], SILENCE_PEAK, 1600), 0);
        assert_eq!(leading_silence(&vec![0.0; 100], SILENCE_PEAK, 1600), 0);
        assert_eq!(leading_silence(&vec![0.0; 2000], SILENCE_PEAK, 1600), 400);
        assert_eq!(peak(&[0.1, -0.3, 0.2]), 0.3);
        assert_eq!(peak(&[]), 0.0);
    }
}

//! Final-pass rules after a recording stops (`App/Sources/AppModel.swift:696-765, 918-939`).
//!
//! The app's `process(...)` keeps its persistence / queue / summary steps and calls these pieces
//! in Swift's order: [`transcribe_channels`] → [`choose_final`] → (empty) mixed-file fallback via
//! [`TranscriptionService::transcribe_url`] → [`tinyasr_error_toast`].

use ember_core::{SettingsStore, TranscriptMerge, TranscriptSegment, TranscriptSource, TranscriptionCatalog, TranscriptionEngine};

use crate::filters::grapheme_count;
use crate::live::{SILENCE_PEAK, leading_silence, peak};
use crate::service::{TranscriptionService, TranscriptionStatus};

/// Transcribes one capture channel and tags its source (`transcribeChannel`, `:918-939`).
/// GigaAM trims leading silence (peak gate 0.02, 1600-sample lead-in) and shift the result
/// back onto the capture clock; TinyASR gets the full track. Always interruptible.
pub fn transcribe_channel(
    service: &TranscriptionService,
    samples: &[f32],
    meeting_id: &str,
    source: TranscriptSource,
    engine: TranscriptionEngine,
) -> Vec<TranscriptSegment> {
    if samples.is_empty() {
        return Vec::new();
    }
    let lead = if engine == TranscriptionEngine::TinyASR {
        0
    } else {
        if peak(samples) <= SILENCE_PEAK {
            return Vec::new();
        }
        leading_silence(samples, SILENCE_PEAK, 1600)
    };
    let base = lead as f64 / 16000.0;
    crate::diag::log().notice(&format!(
        "final pass {source:?}: {:.1}s peak={:.4} lead={lead} engine={engine:?}",
        samples.len() as f64 / 16000.0,
        peak(samples)
    ));
    service
        .transcribe_samples(&samples[lead..], meeting_id, true)
        .into_iter()
        .map(|mut s| {
            s.start_seconds += base;
            s.end_seconds += base;
            s.source = source;
            s
        })
        .collect()
}

/// `ensureLoaded(model)` + `clearAbort()` + mic and system passes run CONCURRENTLY
/// (`async let micRaw / sysRaw`, `:713-720`). Returns `(micSegs, sysSegs)`.
pub fn transcribe_channels(
    service: &TranscriptionService,
    mic_samples: &[f32],
    system_samples: &[f32],
    meeting_id: &str,
) -> (Vec<TranscriptSegment>, Vec<TranscriptSegment>) {
    let model_id = SettingsStore::current_whisper_model_id();
    service.ensure_loaded(&model_id);
    // `currentWhisperModelId()` only yields catalog ids.
    let Some(engine) = TranscriptionCatalog::engine(&model_id) else { return (Vec::new(), Vec::new()) };
    service.clear_abort();
    std::thread::scope(|scope| {
        let mic = scope.spawn(|| transcribe_channel(service, mic_samples, meeting_id, TranscriptSource::Mic, engine));
        let sys = transcribe_channel(service, system_samples, meeting_id, TranscriptSource::System, engine);
        (mic.join().unwrap_or_default(), sys)
    })
}

/// Outcome of [`choose_final`].
#[derive(Clone, Debug, PartialEq)]
pub struct FinalChoice {
    pub segments: Vec<TranscriptSegment>,
    /// `"repass"`, `"repass+live"` or `"live"` (logged by the app).
    pub final_source: &'static str,
    /// Σ grapheme counts of the live / re-pass texts (logged).
    pub live_len: usize,
    pub repass_len: usize,
}

/// Chooses re-pass vs live text (`:725-750`). `live` is `liveFinal.filter(hasSpeech)`.
/// TinyASR: a non-empty re-pass wins, channels without final segments keep their live rows.
/// Other engines: the re-pass wins only when non-empty and at least as long as the live text.
pub fn choose_final(
    engine: TranscriptionEngine,
    live: Vec<TranscriptSegment>,
    mic_segs: &[TranscriptSegment],
    sys_segs: &[TranscriptSegment],
) -> FinalChoice {
    let re_pass = TranscriptMerge::merge(mic_segs, sys_segs);
    let live_len: usize = live.iter().map(|s| grapheme_count(&s.text)).sum();
    let repass_len: usize = re_pass.iter().map(|s| grapheme_count(&s.text)).sum();
    let (segments, final_source) = if engine == TranscriptionEngine::TinyASR && !re_pass.is_empty() {
        let by_source = |src: TranscriptSource| live.iter().filter(|s| s.source == src).cloned().collect::<Vec<_>>();
        let fallback_mic = if mic_segs.is_empty() { by_source(TranscriptSource::Mic) } else { Vec::new() };
        let fallback_system = if sys_segs.is_empty() { by_source(TranscriptSource::System) } else { Vec::new() };
        if fallback_mic.is_empty() && fallback_system.is_empty() {
            (re_pass, "repass")
        } else {
            let mic: Vec<_> = mic_segs.iter().cloned().chain(fallback_mic).collect();
            let sys: Vec<_> = sys_segs.iter().cloned().chain(fallback_system).collect();
            (TranscriptMerge::merge(&mic, &sys), "repass+live")
        }
    } else if !re_pass.is_empty() && repass_len >= live_len {
        (re_pass, "repass")
    } else {
        (live, "live")
    };
    FinalChoice { segments, final_source, live_len, repass_len }
}

/// `if modelId == tinyASRId, case let .error(message) = status` → the raw message for an error toast.
pub fn tinyasr_error_toast(service: &TranscriptionService) -> Option<String> {
    if SettingsStore::current_whisper_model_id() != TranscriptionCatalog::TINY_ASR_ID {
        return None;
    }
    match service.status() {
        TranscriptionStatus::Error(message) => Some(message),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str, start: f64, end: f64, source: TranscriptSource) -> TranscriptSegment {
        TranscriptSegment::new("m", text, start, end, source)
    }

    #[test]
    fn non_tiny_prefers_longer_text() {
        let live = vec![seg("длинный живой текст встречи", 0.0, 3.0, TranscriptSource::Mic)];
        let short = vec![seg("коротко", 0.0, 1.0, TranscriptSource::Mic)];
        let c = choose_final(TranscriptionEngine::GigaAM, live.clone(), &short, &[]);
        assert_eq!(c.final_source, "live");
        assert_eq!(c.segments, live);
        let long = vec![seg("гораздо более длинный текст повторного прохода", 0.0, 3.0, TranscriptSource::Mic)];
        let c = choose_final(TranscriptionEngine::GigaAM, live, &long, &[]);
        assert_eq!(c.final_source, "repass");
    }

    #[test]
    fn tiny_falls_back_to_live_per_channel() {
        let live = vec![
            seg("живой микрофон", 0.0, 1.0, TranscriptSource::Mic),
            seg("живой собеседник", 2.0, 3.0, TranscriptSource::System),
        ];
        let sys = vec![seg("финальный собеседник", 2.0, 3.0, TranscriptSource::System)];
        let c = choose_final(TranscriptionEngine::TinyASR, live.clone(), &[], &sys);
        assert_eq!(c.final_source, "repass+live");
        assert_eq!(c.segments.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["живой микрофон", "финальный собеседник"]);
        let c = choose_final(TranscriptionEngine::TinyASR, live.clone(), &[], &[]);
        assert_eq!(c.final_source, "live");
        assert_eq!(c.segments, live);
    }
}

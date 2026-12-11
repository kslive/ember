//! Integration tests on lab copies of the user's GigaAM / TinyASR models and `say`-generated WAVs.
//!
//! Fixtures: `$EMBER_ASR_LAB` (default `/Users/kslff/ember-rs-lab/Transcription`) with
//! `appsupport/models/{gigaam/gigaam-v3-rnnt,tinyasr/tinyasr-en-ru-uk}` and `audio/*.wav`.
//! Outputs are compared with `tests/golden/*.txt`; `EMBER_ASR_BLESS=1` (re)writes them.
//! Missing fixtures → the test prints "skipped" and passes.

use std::path::{Path, PathBuf};

use ember_asr::{ModelLocations, TinyASRLiveStream, TranscriptionService, TranscriptionStatus, load_samples_16k, tinyasr};
use std::sync::Arc;

use ember_asr::final_pass;
use ember_core::{MemoryPrefs, PrefsBackend, SettingsStore, TranscriptSegment, TranscriptSource, TranscriptionEngine, prefs};

fn lab() -> PathBuf {
    std::env::var_os("EMBER_ASR_LAB").map(PathBuf::from).unwrap_or_else(|| "/Users/kslff/ember-rs-lab/Transcription".into())
}

fn audio(name: &str) -> PathBuf {
    lab().join("audio").join(name)
}

fn render(segs: &[TranscriptSegment]) -> String {
    segs.iter().map(|s| format!("[{:.3}-{:.3}] {}\n", s.start_seconds, s.end_seconds, s.text)).collect()
}

fn golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(format!("{name}.txt"));
    if std::env::var_os("EMBER_ASR_BLESS").is_some() || !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    assert_eq!(actual, std::fs::read_to_string(&path).unwrap(), "golden {name} differs");
}

fn tiny_dir() -> Option<PathBuf> {
    let d = lab().join("appsupport/models/tinyasr/tinyasr-en-ru-uk");
    if tinyasr::installed(&d) { Some(d) } else { eprintln!("skipped: no TinyASR fixture"); None }
}

#[test]
fn load_samples_16k_matches_wav_and_resamples() {
    let ru = load_samples_16k(&audio("ru16.wav"));
    if ru.is_empty() {
        eprintln!("skipped: no audio fixture");
        return;
    }
    let r22 = load_samples_16k(&audio("ru22.wav"));
    let digest = |x: &[f32]| x.iter().fold(0u64, |h, v| h.wrapping_mul(1_000_003).wrapping_add(v.to_bits() as u64));
    // Golden = output of the verbatim Swift loadSamples16k (lab swiftref/load16k.swift).
    golden("load16k", &format!("ru16 {} {:016x}\nru22 {} {:016x}\n", ru.len(), digest(&ru), r22.len(), digest(&r22)));
}

#[test]
fn tinyasr_file_mode_golden() {
    let Some(dir) = tiny_dir() else { return };
    let mut out = String::new();
    for (wav, lang) in [("ru16.wav", "ru"), ("en16.wav", "en"), ("long_ru.wav", "ru")] {
        let samples = load_samples_16k(&audio(wav));
        let segs = tinyasr::transcribe(&samples, "m", Some(lang), &dir, 4, &|| false).unwrap();
        assert!(!segs.is_empty(), "{wav}");
        out += &format!("# {wav} {lang} beam4\n{}", render(&segs));
    }
    golden("tinyasr_file", &out);
}

#[test]
fn tinyasr_abort_returns_empty() {
    let Some(dir) = tiny_dir() else { return };
    let samples = load_samples_16k(&audio("long_ru.wav"));
    let start = std::time::Instant::now();
    let segs = tinyasr::transcribe(&samples, "m", Some("ru"), &dir, 4, &|| start.elapsed().as_millis() > 100).unwrap();
    assert!(segs.is_empty());
}

#[test]
fn tinyasr_stream_mode_golden() {
    let Some(dir) = tiny_dir() else { return };
    let samples = load_samples_16k(&audio("ru16.wav"));
    let stream: TinyASRLiveStream = tinyasr::live_stream(&dir, "m", Some("ru"), "ru").unwrap();
    let mut committed = Vec::new();
    let mut partials = 0;
    for block in samples.chunks(3200) {
        for u in stream.push(block).unwrap() {
            committed.extend(u.committed);
            partials += u.partial.is_some() as usize;
        }
    }
    // Trailing silence lets the recognizer commit the last utterance.
    for block in vec![0.0f32; 16000 * 2].chunks(3200) {
        for u in stream.push(block).unwrap() {
            committed.extend(u.committed);
        }
    }
    stream.stop();
    assert!(partials > 0);
    assert!(!committed.is_empty());
    golden("tinyasr_stream", &render(&committed));
}

#[test]
fn gigaam_service_golden() {
    let root = lab().join("appsupport");
    if !root.join("models/gigaam/gigaam-v3-rnnt/encoder.int8.onnx").exists() {
        eprintln!("skipped: no GigaAM fixture");
        return;
    }
    let service = TranscriptionService::with_locations(ModelLocations::rooted(&root));
    assert!(service.is_downloaded("gigaam-v3-rnnt"));
    service.ensure_loaded("gigaam-v3-rnnt");
    assert_eq!(service.status(), TranscriptionStatus::Ready);
    let mut out = String::new();
    for wav in ["ru16.wav", "en16.wav", "long_ru.wav", "ru22.wav"] {
        let samples = load_samples_16k(&audio(wav));
        let segs = service.transcribe_samples(&samples, "m", true);
        out += &format!("# {wav}\n{}", render(&segs));
    }
    // Mixed-file path goes through the same loader.
    let via_url = service.transcribe_url(&audio("ru16.wav"), "m");
    assert_eq!(render(&via_url), render(&service.transcribe_samples(&load_samples_16k(&audio("ru16.wav")), "m", false)));
    // Abort is honored only by interruptible calls.
    service.request_abort();
    assert!(service.transcribe_samples(&load_samples_16k(&audio("ru16.wav")), "m", true).is_empty());
    assert!(!service.transcribe_samples(&load_samples_16k(&audio("ru16.wav")), "m", false).is_empty());
    service.clear_abort();
    assert!(!TranscriptionService::has_in_flight_work());
    service.unload();
    assert_eq!(service.status(), TranscriptionStatus::Idle);
    golden("gigaam", &out);
}

/// 2.0 pipeline on TinyASR: load through the service (rooted lab locations), final per-channel
/// passes (beam 4, interruptible) with the language from `ember.tinyASRLanguage`, file fallback.
#[test]
fn tinyasr_service_final_pass() {
    if tiny_dir().is_none() {
        return;
    }
    let p = Arc::new(MemoryPrefs::new());
    p.set_string(SettingsStore::WHISPER_KEY, "tinyasr-en-ru-uk");
    p.set_string(SettingsStore::TINY_ASR_LANGUAGE_KEY, "ru");
    prefs::with_backend(p, |_| {
        let service = TranscriptionService::with_locations(ModelLocations::rooted(lab().join("appsupport")));
        service.ensure_loaded("tinyasr-en-ru-uk");
        assert_eq!(service.status(), TranscriptionStatus::Ready);
        service.clear_abort();
        let ru = load_samples_16k(&audio("ru16.wav"));
        let mic = final_pass::transcribe_channel(&service, &ru, "m", TranscriptSource::Mic, TranscriptionEngine::TinyASR);
        let sys = final_pass::transcribe_channel(&service, &[], "m", TranscriptSource::System, TranscriptionEngine::TinyASR);
        assert!(sys.is_empty());
        assert!(mic.iter().all(|s| s.source == TranscriptSource::Mic));
        let choice = final_pass::choose_final(TranscriptionEngine::TinyASR, Vec::new(), &mic, &sys);
        assert_eq!(choice.final_source, "repass");
        let golden_file = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tinyasr_file.txt")).unwrap();
        let first = golden_file.lines().nth(1).unwrap();
        assert_eq!(render(&choice.segments).lines().next().unwrap(), first);
        assert!(!service.transcribe_url(&audio("ru16.m4a"), "m").is_empty());
        service.unload();
        assert_eq!(service.status(), TranscriptionStatus::Idle);
    });
}

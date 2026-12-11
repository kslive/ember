//! Token-level parity against real WhisperKit 0.14.1 outputs recorded by the spike harness
//! (`ember-rs-lab/EvalMLStack/whisper-coreml/parity-swift`, Ember's `DecodingOptions`, `transcribe(audioPath:)`).
//!
//! Fixtures live outside the repo (models are 0.5–3 GB) in `$EMBER_WHISPER_LAB` (default
//! `/Users/kslff/ember-rs-lab/Whisper`):
//! - `base/models/argmaxinc/whisperkit-coreml/<variant>/` — WhisperKit CoreML models
//! - `base/models/openai/whisper-<size>/` — tokenizer files (as swift-transformers stores them)
//! - `audio/*.wav`, `parity-out/<variant>-<case>.swift.txt`
//!
//! Each test skips (passes with a note) when its fixtures are absent. Results whose WhisperKit segments
//! used a fallback temperature > 0 are compared on structure only: WhisperKit samples them with an
//! unseeded RNG, so they differ run to run in Swift too.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::{
    ChunkingStrategy, DecodingOptions, ModelComputeOptions, TranscriptionResult, WhisperKit,
};

fn lab() -> PathBuf {
    std::env::var_os("EMBER_WHISPER_LAB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/Users/kslff/ember-rs-lab/Whisper"))
}

/// Ember `TranscriptionService.decodeOptions(language:strict:)` (TranscriptionService.swift:508-520).
fn ember_options(language: Option<&str>, strict: bool) -> DecodingOptions {
    let mut o = DecodingOptions {
        skip_special_tokens: true,
        ..Default::default()
    };
    if strict {
        o.no_speech_threshold = Some(0.6);
        o.log_prob_threshold = Some(-1.0);
        o.compression_ratio_threshold = Some(2.4);
        o.chunking_strategy = Some(ChunkingStrategy::Vad);
        o.temperature_fallback_count = 2;
    }
    if let Some(l) = language {
        o.language = Some(l.to_owned());
    }
    o
}

#[derive(Debug, Default, PartialEq)]
struct RecordedResult {
    language: String,
    text: String,
    /// (formatted header line without timing noise, tokens)
    segments: Vec<(String, String, f32)>,
}

/// Formats a segment like the Swift harness:
/// `  [%6.2f --> %6.2f] T=%g avgLogProb=%.3f cr=%.2f |<text>` + `    tokens=[..]`.
fn format_result(r: &TranscriptionResult) -> RecordedResult {
    RecordedResult {
        language: r.language.clone(),
        text: r.text.clone(),
        segments: r
            .segments
            .iter()
            .map(|s| {
                let t = if s.temperature == 0.0 {
                    "0".to_owned()
                } else {
                    format!("{}", s.temperature)
                };
                (
                    format!(
                        "  [{:6.2} --> {:6.2}] T={t} avgLogProb={:.3} cr={:.2} |{}",
                        s.start, s.end, s.avg_logprob, s.compression_ratio, s.text
                    ),
                    format!("    tokens={:?}", s.tokens),
                    s.temperature,
                )
            })
            .collect(),
    }
}

fn parse_recorded(path: &Path) -> Vec<RecordedResult> {
    let text = std::fs::read_to_string(path).expect("read recorded output");
    let mut out: Vec<RecordedResult> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(lang) = line.strip_prefix("detected/used language: ") {
            out.push(RecordedResult {
                language: lang.to_owned(),
                ..Default::default()
            });
        } else if let Some(t) = line.strip_prefix("text: ") {
            out.last_mut().expect("result").text = t.to_owned();
        } else if line.starts_with("  [") {
            let tokens = lines.next().expect("tokens line").to_owned();
            let temp: f32 = line
                .split(" T=")
                .nth(1)
                .and_then(|r| r.split(' ').next())
                .and_then(|t| t.parse().ok())
                .unwrap_or(0.0);
            out.last_mut()
                .expect("result")
                .segments
                .push((line.to_owned(), tokens, temp));
        }
    }
    out
}

/// Runs one recorded case; returns false (skip) when fixtures are missing.
fn run_case(variant: &str, case: &str, wav: &str, language: Option<&str>, strict: bool) -> bool {
    let lab = lab();
    let base = lab.join("base");
    let model = base
        .join("models/argmaxinc/whisperkit-coreml")
        .join(variant);
    let audio = lab.join("audio").join(wav);
    let recorded = lab
        .join("parity-out")
        .join(format!("{variant}-{case}.swift.txt"));
    if !model.join("TextDecoder.mlmodelc").exists() || !audio.exists() || !recorded.exists() {
        eprintln!(
            "skip {variant}/{case}: fixtures absent under {}",
            lab.display()
        );
        return false;
    }
    let kit = WhisperKit::with_model_folder(model, base, ModelComputeOptions::default());
    let t0 = Instant::now();
    kit.load_models().expect("load models");
    let load = t0.elapsed();
    let opts = ember_options(language, strict);
    let results = kit
        .transcribe_audio_path(&audio, &opts, None)
        .expect("transcribe");
    let expected = parse_recorded(&recorded);
    let got: Vec<RecordedResult> = results.iter().map(format_result).collect();

    // Measurements (printed with --nocapture).
    let audio_s: f64 = results
        .first()
        .map(|r| r.timings.input_audio_seconds)
        .unwrap_or(0.0);
    let pipeline_s: f64 = results.iter().map(|r| r.timings.full_pipeline).sum();
    let steps: usize = results.iter().map(|r| r.timings.total_decoding_loops).sum();
    let dec_s: f64 = results.iter().map(|r| r.timings.decoding_predictions).sum();
    eprintln!(
        "{variant}/{case}: load={:.0}ms pipeline={:.0}ms audio(first result)={:.2}s decoder_steps={steps} per_token={:.2}ms",
        load.as_secs_f64() * 1000.0,
        pipeline_s * 1000.0,
        audio_s,
        if steps > 0 {
            dec_s * 1000.0 / steps as f64
        } else {
            0.0
        },
    );

    assert_eq!(
        got.len(),
        expected.len(),
        "{variant}/{case}: number of results"
    );
    for (i, (g, e)) in got.iter().zip(&expected).enumerate() {
        let stochastic =
            e.segments.iter().any(|s| s.2 > 0.0) || g.segments.iter().any(|s| s.2 > 0.0);
        if stochastic {
            eprintln!(
                "{variant}/{case}: result {i} used a fallback temperature > 0 (unseeded sampling) — not compared"
            );
            continue;
        }
        assert_eq!(
            g.language, e.language,
            "{variant}/{case}: result {i} language"
        );
        assert_eq!(g.text, e.text, "{variant}/{case}: result {i} text");
        assert_eq!(
            g.segments.len(),
            e.segments.len(),
            "{variant}/{case}: result {i} segment count"
        );
        for (j, (gs, es)) in g.segments.iter().zip(&e.segments).enumerate() {
            assert_eq!(
                gs.1, es.1,
                "{variant}/{case}: result {i} segment {j} tokens"
            );
            assert_eq!(
                gs.0, es.0,
                "{variant}/{case}: result {i} segment {j} header"
            );
        }
    }
    true
}

const SMALL: &str = "openai_whisper-small";
const TURBO: &str = "openai_whisper-large-v3_turbo";

#[test]
fn parity_small_ru_ru() {
    run_case(SMALL, "ru_ru", "test_ru.wav", Some("ru"), false);
}

#[test]
fn parity_small_ru_nil_translates_to_english() {
    run_case(SMALL, "ru_nil", "test_ru.wav", None, false);
}

#[test]
fn parity_small_en_en() {
    run_case(SMALL, "en_en", "test_en.wav", Some("en"), false);
}

#[test]
fn parity_small_en_nil_strict() {
    run_case(SMALL, "en_nil_strict", "test_en.wav", None, true);
}

#[test]
fn parity_small_long_ru_strict_vad() {
    run_case(
        SMALL,
        "long_ru_strict",
        "long_mix_ru_en.wav",
        Some("ru"),
        true,
    );
}

#[test]
fn parity_small_long_ru_lenient_seek_windows() {
    run_case(
        SMALL,
        "long_ru_lenient",
        "long_mix_ru_en.wav",
        Some("ru"),
        false,
    );
}

#[test]
fn parity_small_long_en_strict() {
    run_case(
        SMALL,
        "long_en_strict",
        "long_mix_ru_en.wav",
        Some("en"),
        true,
    );
}

#[test]
fn parity_small_live_1p8s() {
    run_case(SMALL, "live1p8_ru", "live_ru_1p8s.wav", Some("ru"), false);
}

#[test]
fn parity_small_live_0p9s_last_second_not_transcribed() {
    run_case(SMALL, "live0p9_ru", "live_ru_0p9s.wav", Some("ru"), false);
}

#[test]
fn parity_turbo_ru_ru() {
    run_case(TURBO, "ru_ru", "test_ru.wav", Some("ru"), false);
}

#[test]
fn parity_turbo_ru_nil() {
    run_case(TURBO, "ru_nil", "test_ru.wav", None, false);
}

#[test]
fn parity_turbo_en_en() {
    run_case(TURBO, "en_en", "test_en.wav", Some("en"), false);
}

#[test]
fn parity_turbo_long_ru_lenient() {
    run_case(
        TURBO,
        "long_ru_lenient",
        "long_mix_ru_en.wav",
        Some("ru"),
        false,
    );
}

#[test]
fn parity_turbo_long_ru_strict_deterministic_windows() {
    run_case(
        TURBO,
        "long_ru_strict",
        "long_mix_ru_en.wav",
        Some("ru"),
        true,
    );
}

#[test]
fn parity_turbo_live_1p8s() {
    run_case(TURBO, "live1p8_ru", "live_ru_1p8s.wav", Some("ru"), false);
}

/// Gaussian noise: turbo emits the token `Ġ.` alone, so the raw decode is `" ."` and swift-transformers'
/// `clean_up_tokenization_spaces` turns it into `"."` (segment and result text).
#[test]
fn parity_turbo_noise_clean_up_tokenization_spaces() {
    run_case(TURBO, "noise05_en", "noise_gauss05.wav", Some("en"), false);
}

#[test]
fn parity_turbo_quiet_noise_clean_up_tokenization_spaces() {
    run_case(
        TURBO,
        "noise005_en",
        "noise_gauss005.wav",
        Some("en"),
        false,
    );
}

#[test]
fn early_stop_callback_stops_window() {
    let lab = lab();
    let base = lab.join("base");
    let model = base.join("models/argmaxinc/whisperkit-coreml").join(SMALL);
    let audio = lab.join("audio/test_ru.wav");
    if !model.join("TextDecoder.mlmodelc").exists() || !audio.exists() {
        eprintln!("skip early_stop: fixtures absent");
        return;
    }
    let kit = WhisperKit::with_model_folder(model, base, ModelComputeOptions::default());
    let abort = std::sync::atomic::AtomicBool::new(true);
    let cb = |_: &super::TranscriptionProgress| {
        if abort.load(std::sync::atomic::Ordering::SeqCst) {
            Some(false)
        } else {
            None
        }
    };
    let opts = ember_options(Some("ru"), false);
    let results = kit
        .transcribe_audio_path(&audio, &opts, Some(&cb))
        .expect("transcribe");
    let tokens: usize = results
        .iter()
        .flat_map(|r| &r.segments)
        .map(|s| s.tokens.len())
        .sum();
    // Stopped right after the first sampled text token: SOT, ru, transcribe, <|0.00|>, 1 token, EOT.
    assert!(
        tokens <= 8,
        "early stop should cut the window, got {tokens} tokens"
    );
}

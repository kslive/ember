//! GigaAM v3 (RNN-T, Russian) through the sherpa-onnx C API (`TranscriptionService.swift:8-31,
//! 322-371, 548-654`).

use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::sync::Mutex;

use ember_core::TranscriptSegment;
use sherpa_onnx_sys as sys;

use crate::native_work::NativeWork;
use crate::segment::new_segment;
use crate::service::TranscriptionService;

/// Leading fields of the C `SherpaOnnxOfflineRecognizerResult` (sherpa-onnx 1.13.2 `c-api.h`). Only
/// read through the pointer the library returns, so the trailing fields need not be declared.
#[repr(C)]
struct OfflineRecognizerResultPrefix {
    text: *const c_char,
    timestamps: *mut f32,
    count: i32,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
}

unsafe extern "C" {
    // Present in the linked sherpa-onnx C API but not declared by sherpa-onnx-sys 1.13.2 (which only
    // exposes the JSON accessor). Swift reads this struct directly (`SherpaOnnxAPI.swift`).
    fn SherpaOnnxGetOfflineStreamResult(stream: *const sys::OfflineStream) -> *const OfflineRecognizerResultPrefix;
    fn SherpaOnnxDestroyOfflineRecognizerResult(r: *const OfflineRecognizerResultPrefix);
}

/// Every string the C config points at; kept alive until `SherpaOnnxCreateOfflineRecognizer` returns.
struct CStrings(Vec<CString>);

impl CStrings {
    /// Swift `toCPointer(s)`: always a valid (possibly empty) C string, never NULL.
    fn ptr(&mut self, s: &str) -> *const c_char {
        let c = CString::new(s).unwrap_or_default();
        let p = c.as_ptr();
        self.0.push(c);
        p
    }
}

/// `sherpaOnnxOfflineRecognizerConfig(featConfig:modelConfig:)` exactly as
/// `TranscriptionService.swift:341-353` builds it, with every Swift wrapper default spelled out
/// (`Vendor/SherpaOnnxAPI.swift:142-666`). Field-by-field table: PORTING_NOTES.md.
fn recognizer_config(dir: &Path, s: &mut CStrings) -> sys::OfflineRecognizerConfig {
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let (tokens, encoder, decoder, joiner) =
        (path("tokens.txt"), path("encoder.int8.onnx"), path("decoder.onnx"), path("joiner.onnx"));
    sys::OfflineRecognizerConfig {
        feat_config: sys::FeatureConfig { sample_rate: 16000, feature_dim: 64 },
        model_config: sys::OfflineModelConfig {
            transducer: sys::OfflineTransducerModelConfig {
                encoder: s.ptr(&encoder),
                decoder: s.ptr(&decoder),
                joiner: s.ptr(&joiner),
            },
            paraformer: sys::OfflineParaformerModelConfig { model: s.ptr("") },
            nemo_ctc: sys::OfflineNemoEncDecCtcModelConfig { model: s.ptr("") },
            whisper: sys::OfflineWhisperModelConfig {
                encoder: s.ptr(""),
                decoder: s.ptr(""),
                language: s.ptr(""),
                task: s.ptr("transcribe"),
                tail_paddings: -1,
                enable_token_timestamps: 0,
                enable_segment_timestamps: 0,
            },
            tdnn: sys::OfflineTdnnModelConfig { model: s.ptr("") },
            tokens: s.ptr(&tokens),
            num_threads: 4,
            debug: 0,
            provider: s.ptr("cpu"),
            model_type: s.ptr("nemo_transducer"),
            modeling_unit: s.ptr("cjkchar"),
            bpe_vocab: s.ptr(""),
            telespeech_ctc: s.ptr(""),
            sense_voice: sys::OfflineSenseVoiceModelConfig { model: s.ptr(""), language: s.ptr(""), use_itn: 0 },
            moonshine: sys::OfflineMoonshineModelConfig {
                preprocessor: s.ptr(""),
                encoder: s.ptr(""),
                uncached_decoder: s.ptr(""),
                cached_decoder: s.ptr(""),
                merged_decoder: s.ptr(""),
            },
            fire_red_asr: sys::OfflineFireRedAsrModelConfig { encoder: s.ptr(""), decoder: s.ptr("") },
            dolphin: sys::OfflineDolphinModelConfig { model: s.ptr("") },
            zipformer_ctc: sys::OfflineZipformerCtcModelConfig { model: s.ptr("") },
            canary: sys::OfflineCanaryModelConfig {
                encoder: s.ptr(""),
                decoder: s.ptr(""),
                src_lang: s.ptr("en"),
                tgt_lang: s.ptr("en"),
                use_pnc: 1,
            },
            wenet_ctc: sys::OfflineWenetCtcModelConfig { model: s.ptr("") },
            omnilingual: sys::OfflineOmnilingualAsrCtcModelConfig { model: s.ptr("") },
            medasr: sys::OfflineMedAsrCtcModelConfig { model: s.ptr("") },
            funasr_nano: sys::OfflineFunASRNanoModelConfig {
                encoder_adaptor: s.ptr(""),
                llm: s.ptr(""),
                embedding: s.ptr(""),
                tokenizer: s.ptr(""),
                system_prompt: s.ptr("You are a helpful assistant."),
                user_prompt: s.ptr("语音转写："),
                max_new_tokens: 512,
                temperature: 1e-6,
                top_p: 0.8,
                seed: 42,
                language: s.ptr(""),
                itn: 1,
                hotwords: s.ptr(""),
            },
            fire_red_asr_ctc: sys::OfflineFireRedAsrCtcModelConfig { model: s.ptr("") },
            qwen3_asr: sys::OfflineQwen3ASRModelConfig {
                conv_frontend: s.ptr(""),
                encoder: s.ptr(""),
                decoder: s.ptr(""),
                tokenizer: s.ptr(""),
                max_total_len: 512,
                max_new_tokens: 128,
                temperature: 1e-6,
                top_p: 0.8,
                seed: 42,
                hotwords: s.ptr(""),
            },
            cohere_transcribe: sys::OfflineCohereTranscribeModelConfig {
                encoder: s.ptr(""),
                decoder: s.ptr(""),
                language: s.ptr(""),
                use_punct: 1,
                use_itn: 1,
            },
        },
        lm_config: sys::OfflineLMConfig { model: s.ptr(""), scale: 1.0 },
        decoding_method: s.ptr("greedy_search"),
        max_active_paths: 4,
        hotwords_file: s.ptr(""),
        hotwords_score: 1.5,
        rule_fsts: s.ptr(""),
        rule_fars: s.ptr(""),
        blank_penalty: 0.0,
        hr: sys::HomophoneReplacerConfig { dict_dir: s.ptr(""), lexicon: s.ptr(""), rule_fsts: s.ptr("") },
    }
}

struct Recognizer(*const sys::OfflineRecognizer);

// SAFETY: the recognizer is only used behind `GigaBox::lock` (one decode at a time), exactly like
// Swift's `GigaBox` + `NSLock`.
unsafe impl Send for Recognizer {}

impl Drop for Recognizer {
    fn drop(&mut self) {
        // SAFETY: pointer from SherpaOnnxCreateOfflineRecognizer, destroyed once.
        unsafe { sys::SherpaOnnxDestroyOfflineRecognizer(self.0) }
    }
}

/// One decoded chunk (`GigaBox.Decoded`).
pub(crate) struct Decoded {
    pub text: String,
    pub tokens: Vec<String>,
    pub timestamps: Vec<f32>,
}

/// Serialized holder for the sherpa-onnx recognizer: the final pass decodes mic + system
/// concurrently; the lock turns that into two sequential CPU decodes.
pub(crate) struct GigaBox {
    rec: Mutex<Recognizer>,
}

impl GigaBox {
    /// Builds the recognizer (`SherpaOnnxOfflineRecognizer(config:)`); `None` when the C API
    /// returns NULL (Swift would `fatalError` here — see PORTING_NOTES).
    pub(crate) fn load(dir: &Path) -> Option<GigaBox> {
        let _work = NativeWork::begin();
        let mut strings = CStrings(Vec::new());
        let config = recognizer_config(dir, &mut strings);
        // SAFETY: `config` and every string it points at are alive for the call.
        let ptr = unsafe { sys::SherpaOnnxCreateOfflineRecognizer(&config) };
        drop(strings);
        if ptr.is_null() { None } else { Some(GigaBox { rec: Mutex::new(Recognizer(ptr)) }) }
    }

    /// `rec.decode(samples:sampleRate: 16000)` → text / tokens / timestamps.
    pub(crate) fn decode(&self, samples: &[f32]) -> Decoded {
        let rec = self.rec.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: valid recognizer under the lock; stream/result are destroyed before returning and
        // every pointer read stays within `count` entries.
        unsafe {
            let stream = sys::SherpaOnnxCreateOfflineStream(rec.0);
            sys::SherpaOnnxAcceptWaveformOffline(stream, 16000, samples.as_ptr(), samples.len() as i32);
            sys::SherpaOnnxDecodeOfflineStream(rec.0, stream);
            let r = SherpaOnnxGetOfflineStreamResult(stream);
            let decoded = if r.is_null() {
                Decoded { text: String::new(), tokens: Vec::new(), timestamps: Vec::new() }
            } else {
                let res = &*r;
                let count = res.count.max(0) as usize;
                let text = if res.text.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(res.text).to_string_lossy().into_owned()
                };
                let timestamps = if res.timestamps.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(res.timestamps, count).to_vec()
                };
                let tokens = if res.tokens_arr.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(res.tokens_arr, count)
                        .iter()
                        .filter(|p| !p.is_null())
                        .map(|&p| CStr::from_ptr(p).to_string_lossy().into_owned())
                        .collect()
                };
                SherpaOnnxDestroyOfflineRecognizerResult(r);
                Decoded { text, tokens, timestamps }
            };
            sys::SherpaOnnxDestroyOfflineStream(stream);
            decoded
        }
    }
}

/// One utterance of `gigaUtterances`.
#[derive(Debug, Clone, PartialEq)]
pub struct GigaUtterance {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

/// One chunk of `gigaChunks`.
#[derive(Debug, Clone, PartialEq)]
pub struct GigaChunk<'a> {
    pub offset: usize,
    pub samples: &'a [f32],
}

impl TranscriptionService {
    /// Splits one decoded chunk into utterances at inter-token pauses ≥ `pause_seconds`
    /// (`TranscriptionService.swift:592-618`). Empty/mismatched inputs → empty.
    pub fn giga_utterances(tokens: &[String], timestamps: &[f32], pause_seconds: f32) -> Vec<GigaUtterance> {
        if tokens.is_empty() || tokens.len() != timestamps.len() {
            return Vec::new();
        }
        let tail_seconds: f32 = 0.3;
        let mut out = Vec::new();
        let mut current = String::new();
        let mut start = timestamps[0];
        let mut last = timestamps[0];
        let flush = |current: &mut String, start: f32, last: f32, out: &mut Vec<GigaUtterance>| {
            let replaced = current.replace('▁', " ");
            let text = replaced.trim_matches(crate::filters::is_ws);
            if !text.is_empty() {
                out.push(GigaUtterance { text: text.to_string(), start: start as f64, end: (last + tail_seconds) as f64 });
            }
            current.clear();
        };
        for (token, &ts) in tokens.iter().zip(timestamps) {
            if !current.is_empty() && ts - last >= pause_seconds {
                flush(&mut current, start, last, &mut out);
                start = ts;
            }
            current.push_str(token);
            last = ts;
        }
        flush(&mut current, start, last, &mut out);
        out
    }

    /// Splits 16 kHz audio into chunks ≤ `max_seconds`, cutting at the quietest 0.3 s window near
    /// `target_seconds` (`TranscriptionService.swift:622-638`).
    pub fn giga_chunks(samples: &[f32], max_seconds: f64, target_seconds: f64) -> Vec<GigaChunk<'_>> {
        let sr = 16000usize;
        let max_len = (max_seconds * sr as f64) as usize;
        if samples.len() <= max_len {
            return if samples.is_empty() { Vec::new() } else { vec![GigaChunk { offset: 0, samples }] };
        }
        let mut chunks = Vec::new();
        let mut from = 0usize;
        while samples.len() - from > max_len {
            let search_lo = from + ((target_seconds - 3.0) * sr as f64) as usize;
            let search_hi = (from + ((target_seconds + 3.0) * sr as f64) as usize).min(samples.len() - sr);
            let cut = quietest_cut(samples, search_lo, search_hi);
            chunks.push(GigaChunk { offset: from, samples: &samples[from..cut] });
            from = cut;
        }
        chunks.push(GigaChunk { offset: from, samples: &samples[from..] });
        chunks
    }
}

/// Start of the quietest 0.3 s window in [lo, hi) + half a window (`:641-654`).
fn quietest_cut(samples: &[f32], lo: usize, hi: usize) -> usize {
    let (win, step) = (4800usize, 800usize);
    let mut best = lo;
    let mut best_energy = f32::MAX;
    let mut i = lo;
    while i + win <= hi {
        let mut e: f32 = 0.0;
        for &x in &samples[i..i + win] {
            e += x.abs();
        }
        if e < best_energy {
            best_energy = e;
            best = i;
        }
        i += step;
    }
    best + win / 2
}

/// GigaAM decode (`transcribeGiga`, `:553-585`): ≤28 s chunks decoded sequentially, each split into
/// utterances; aborts between chunks when `should_abort()`; runs inside the in-flight counter.
pub(crate) fn transcribe_giga(
    gbox: &GigaBox,
    samples: &[f32],
    meeting_id: &str,
    should_abort: &dyn Fn() -> bool,
) -> Vec<TranscriptSegment> {
    let _work = NativeWork::begin();
    let mut segs = Vec::new();
    for chunk in TranscriptionService::giga_chunks(samples, 28.0, 25.0) {
        if should_abort() {
            break;
        }
        let decoded = gbox.decode(chunk.samples);
        let base = chunk.offset as f64 / 16000.0;
        let chunk_end = (chunk.offset + chunk.samples.len()) as f64 / 16000.0;
        let pieces = TranscriptionService::giga_utterances(&decoded.tokens, &decoded.timestamps, 0.9);
        if pieces.is_empty() {
            let text = TranscriptionService::clean_text(&decoded.text);
            if !TranscriptionService::has_speech(&text) || TranscriptionService::is_hallucination(&text) {
                continue;
            }
            segs.push(new_segment(meeting_id, &text, base, chunk_end));
            continue;
        }
        for piece in pieces {
            let text = TranscriptionService::clean_text(&piece.text);
            if !TranscriptionService::has_speech(&text) || TranscriptionService::is_hallucination(&text) {
                continue;
            }
            segs.push(new_segment(meeting_id, &text, base + piece.start, (base + piece.end).min(chunk_end)));
        }
    }
    TranscriptionService::collapse_repeats(segs)
}

#[cfg(test)]
mod tests {
    //! Port of `TranscriptionLogicTests` GigaAM cases.
    use super::*;

    type S = TranscriptionService;

    fn toks(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn giga_chunks_short_audio_single_chunk() {
        let short = vec![0.1f32; 16000 * 10];
        let chunks = S::giga_chunks(&short, 28.0, 25.0);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].offset, 0);
        assert_eq!(chunks[0].samples.len(), short.len());
        assert!(S::giga_chunks(&[], 28.0, 25.0).is_empty());
    }

    #[test]
    fn giga_chunks_long_audio_splits_at_quiet_point() {
        let mut audio = vec![0.3f32; 16000 * 60];
        let silent_at = 16000 * 24;
        for x in &mut audio[silent_at..silent_at + 16000] {
            *x = 0.0005;
        }
        let chunks = S::giga_chunks(&audio, 28.0, 25.0);
        assert!(chunks.len() > 1);
        for c in &chunks {
            assert!(c.samples.len() <= 16000 * 28);
        }
        let mut expected = 0;
        let mut total = 0;
        for c in &chunks {
            assert_eq!(c.offset, expected);
            expected += c.samples.len();
            total += c.samples.len();
        }
        assert_eq!(total, audio.len());
        let cut = chunks[0].samples.len();
        assert!(cut >= silent_at && cut <= silent_at + 16000, "cut {cut} should land in the silent second");
    }

    #[test]
    fn giga_utterances_splits_at_pause() {
        let out = S::giga_utterances(&toks(&["▁при", "вет", "▁мир", "▁как", "▁дела"]), &[0.0, 0.2, 0.5, 2.0, 2.3], 0.9);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "привет мир");
        assert_eq!(out[1].text, "как дела");
        assert!((out[0].start - 0.0).abs() < 0.001);
        assert!((out[0].end - 0.8).abs() < 0.001);
        assert!((out[1].start - 2.0).abs() < 0.001);
        assert!((out[1].end - 2.6).abs() < 0.001);
    }

    #[test]
    fn giga_utterances_no_pause_single_utterance() {
        let out = S::giga_utterances(&toks(&["▁раз", "▁два", "▁три"]), &[0.0, 0.4, 0.8], 0.9);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text, "раз два три");
    }

    #[test]
    fn giga_utterances_edge_cases() {
        assert!(S::giga_utterances(&[], &[], 0.9).is_empty());
        assert!(S::giga_utterances(&toks(&["▁а"]), &[1.0, 2.0], 0.9).is_empty());
        let single = S::giga_utterances(&toks(&["▁ага"]), &[5.0], 0.9);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].text, "ага");
        assert!((single[0].start - 5.0).abs() < 0.001);
    }
}

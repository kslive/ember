//! The WhisperKit 0.14.1 transcription pipeline over the loaded CoreML models: `TranscribeTask.run`
//! (Core/TranscribeTask.swift), `TextDecoder` (Core/TextDecoder.swift), logits filters
//! (Core/Text/LogitsFilter.swift), `GreedyTokenSampler` (Core/Text/TokenSampler.swift) and
//! `SegmentSeeker` (Core/Text/SegmentSeeker.swift). Proven token-identical to WhisperKit on the T=0 path
//! (research/whisperkit-coreml-findings.md §4).

use std::path::Path;
use std::time::Instant;

use half::f16;
use objc2_core_ml::{MLComputeUnits, MLMultiArray, MLMultiArrayDataType};
use rand::Rng;

use super::coreml::{self, Array, Model};
use super::error::WhisperError;
use super::options::DecodingOptions;
use super::tokenizer::{LANGUAGE_CODES, ModelVariant, WhisperTokenizer};
use super::{
    MAX_TOKEN_CONTEXT, SAMPLE_RATE, SECONDS_PER_TIME_TOKEN, TranscriptionProgress,
    TranscriptionResult, TranscriptionSegment, TranscriptionTimings, WINDOW_SAMPLES,
};

/// `TranscriptionCallback`: return `Some(false)` to stop the current window early.
pub type TranscriptionCallback<'a> =
    Option<&'a (dyn Fn(&TranscriptionProgress) -> Option<bool> + Sync)>;

/// `ModelComputeOptions` defaults on macOS 14+ (Core/Models.swift:137-166).
#[derive(Clone, Copy, Debug)]
pub struct ModelComputeOptions {
    pub mel_compute: MLComputeUnits,
    pub audio_encoder_compute: MLComputeUnits,
    pub text_decoder_compute: MLComputeUnits,
    pub prefill_compute: MLComputeUnits,
}

impl Default for ModelComputeOptions {
    fn default() -> Self {
        ModelComputeOptions {
            mel_compute: MLComputeUnits::CPUAndGPU,
            audio_encoder_compute: MLComputeUnits::CPUAndNeuralEngine,
            text_decoder_compute: MLComputeUnits::CPUAndNeuralEngine,
            prefill_compute: MLComputeUnits::CPUOnly,
        }
    }
}

/// Everything `WhisperKit.loadModels()` produces (WhisperKit.swift:355-451).
pub(crate) struct LoadedModels {
    mel: Model,
    encoder: Model,
    decoder: Model,
    prefill: Option<Model>,
    pub(crate) tokenizer: WhisperTokenizer,
    pub(crate) variant: ModelVariant,
    pub(crate) window_samples: usize,
    is_multilingual: bool,
    kv_embed_dim: usize,
    kv_max_seq: usize,
    pub(crate) load_seconds: f64,
}

/// `ModelUtilities.detectModelURL(inFolder:named:)` (ModelUtilities.swift:89-103).
fn detect_model_url(folder: &Path, name: &str) -> std::path::PathBuf {
    let compiled = folder.join(format!("{name}.mlmodelc"));
    let package = folder.join(format!(
        "{name}.mlpackage/Data/com.apple.CoreML/model.mlmodel"
    ));
    if package.exists() && !compiled.exists() {
        package
    } else {
        compiled
    }
}

impl LoadedModels {
    /// `WhisperKit.loadModels(prewarmMode: false)`: Mel, optional TextDecoderContextPrefill, TextDecoder,
    /// AudioEncoder, then the tokenizer.
    pub(crate) fn load(
        folder: &Path,
        tokenizer_folder: &Path,
        compute: &ModelComputeOptions,
    ) -> Result<LoadedModels, WhisperError> {
        let start = Instant::now();
        let mel_url = detect_model_url(folder, "MelSpectrogram");
        let encoder_url = detect_model_url(folder, "AudioEncoder");
        let decoder_url = detect_model_url(folder, "TextDecoder");
        let prefill_url = detect_model_url(folder, "TextDecoderContextPrefill");
        for item in [&mel_url, &encoder_url, &decoder_url] {
            if !item.exists() {
                return Err(WhisperError::ModelsUnavailable(format!(
                    "Model file not found at {}",
                    item.display()
                )));
            }
        }
        let mel = Model::load(&mel_url, compute.mel_compute)?;
        let prefill = if prefill_url.exists() {
            Some(Model::load(&prefill_url, compute.prefill_compute)?)
        } else {
            None
        };
        let decoder = Model::load(&decoder_url, compute.text_decoder_compute)?;
        let encoder = Model::load(&encoder_url, compute.audio_encoder_compute)?;

        // Dimensions from the model descriptions (TextDecoder.swift:500-518, AudioEncoder.swift:24-30,
        // FeatureExtractor.swift:32-38).
        let logits_dim = decoder
            .output_shape("logits")
            .and_then(|s| s.get(2).copied());
        let encoder_dim = encoder
            .output_shape("encoder_output_embeds")
            .and_then(|s| s.get(1).copied());
        let (Some(logits_dim), Some(encoder_dim)) = (logits_dim, encoder_dim) else {
            return Err(WhisperError::TokenizerUnavailable(
                "Tokenizer is unavailable".into(),
            ));
        };
        let kv = decoder.input_shape("key_cache").ok_or_else(|| {
            WhisperError::PrepareDecoderInputsFailed("Unable to determine kvCacheEmbedDim".into())
        })?;
        let window_samples = mel
            .input_shape("audio")
            .and_then(|s| s.first().copied())
            .unwrap_or(WINDOW_SAMPLES);
        let variant = ModelVariant::detect(logits_dim, encoder_dim);
        let tokenizer = super::tokenizer::load_tokenizer(variant, tokenizer_folder, folder)?;
        Ok(LoadedModels {
            mel,
            encoder,
            decoder,
            prefill,
            tokenizer,
            variant,
            window_samples,
            is_multilingual: logits_dim != 51864, // ModelUtilities.isModelMultilingual
            kv_embed_dim: kv[1],
            kv_max_seq: kv[3],
            load_seconds: start.elapsed().as_secs_f64(),
        })
    }
}

/// `DecodingInputs` (Models.swift:340-386) as built by `prepareDecoderInputs` (TextDecoder.swift:241-297).
struct DecodingInputs {
    initial_prompt: Vec<u32>,
    input_ids: Array,
    cache_length: Array,
    key_cache: Array,
    value_cache: Array,
    kv_cache_update_mask: Array,
    decoder_key_padding_mask: Array,
}

impl DecodingInputs {
    fn new(
        initial_prompt: Vec<u32>,
        embed_dim: usize,
        max_seq: usize,
    ) -> Result<Self, WhisperError> {
        let input_ids = coreml::new_array(&[1], MLMultiArrayDataType::Int32)?;
        let cache_length = coreml::new_array(&[1], MLMultiArrayDataType::Int32)?;
        coreml::set_i32(&input_ids, 0);
        coreml::set_i32(&cache_length, 0);
        let key_cache = coreml::new_f16(&[1, embed_dim, 1, max_seq], 0.0)?;
        let value_cache = coreml::new_f16(&[1, embed_dim, 1, max_seq], 0.0)?;
        // WhisperKit creates `kvCacheUpdateMask` as Int32 (initialValue 0) and CoreML converts it to the
        // declared F16; feeding F16 zeros/ones is value-identical.
        let kv_cache_update_mask = coreml::new_array(&[1, max_seq], MLMultiArrayDataType::Float16)?;
        coreml::fill_f16(&kv_cache_update_mask, 0.0);
        let decoder_key_padding_mask = coreml::new_f16(&[1, max_seq], -10000.0)?;
        coreml::set_f16_last(&kv_cache_update_mask, 0, 1.0);
        coreml::set_f16_last(&decoder_key_padding_mask, 0, 0.0);
        Ok(DecodingInputs {
            initial_prompt,
            input_ids,
            cache_length,
            key_cache,
            value_cache,
            kv_cache_update_mask,
            decoder_key_padding_mask,
        })
    }

    /// `DecodingInputs.reset(prefilledCacheSize:maxTokenContext:)` (Models.swift:365-385).
    fn reset(&self, prefilled_cache_size: usize, max_token_context: usize) {
        coreml::set_i32(&self.cache_length, prefilled_cache_size as i32);
        for i in 0..max_token_context {
            if i <= prefilled_cache_size {
                coreml::set_f16_last(&self.decoder_key_padding_mask, i, 0.0);
                if i > 0 {
                    // Swift also writes kvCacheUpdateMask[-1] for i == 0 (out-of-range subscript into the
                    // MLMultiArray's linear storage, a no-op on the logical tensor); skipped here.
                    coreml::set_f16_last(&self.kv_cache_update_mask, i - 1, 0.0);
                }
                coreml::set_f16_last(&self.kv_cache_update_mask, i, 1.0);
            } else {
                coreml::set_f16_last(&self.decoder_key_padding_mask, i, -10000.0);
                coreml::set_f16_last(&self.kv_cache_update_mask, i, 0.0);
            }
        }
    }
}

/// `DecodingResult` (Models.swift).
struct DecodingResult {
    language: String,
    tokens: Vec<u32>,
    token_log_probs: Vec<f32>,
    avg_log_prob: f32,
    no_speech_prob: f32,
    temperature: f32,
    compression_ratio: f32,
    needs_fallback: bool,
}

/// One `TranscribeTask` (per call / per VAD chunk). Holds no CoreML state shared with other tasks.
pub(crate) struct TranscribeTask<'m> {
    m: &'m LoadedModels,
    pub(crate) timings: TranscriptionTimings,
}

impl<'m> TranscribeTask<'m> {
    pub(crate) fn new(m: &'m LoadedModels) -> Self {
        TranscribeTask {
            m,
            timings: TranscriptionTimings::default(),
        }
    }

    /// `TranscribeTask.run(audioArray:decodeOptions:callback:)` (TranscribeTask.swift:57-398).
    pub(crate) fn run(
        mut self,
        audio: &[f32],
        options: &DecodingOptions,
        callback: TranscriptionCallback<'_>,
    ) -> Result<TranscriptionResult, WhisperError> {
        let started = Instant::now();
        let tok = &self.m.tokenizer;
        let mut di = DecodingInputs::new(
            vec![tok.start_of_transcript_token],
            self.m.kv_embed_dim,
            self.m.kv_max_seq,
        )?;
        if options.use_prefill_prompt {
            self.prefill_decoder_inputs(&mut di, options)?;
        }
        let prefilled_cache_size = coreml::get_i32(&di.cache_length) as usize;

        let mut all_segments: Vec<TranscriptionSegment> = Vec::new();
        let mut all_tokens: Vec<u32> = Vec::new();
        let mut detected_language: Option<String> = None;

        // `prepareSeekClips(contentFrames:)` with clipTimestamps = [] → [(0, count)] (Extensions+Internal.swift).
        let content_frames = audio.len();
        let (clip_start, clip_end) = (0usize, content_frames);
        let mut seek = clip_start;
        // windowClipTime = 1.0 s: the final second of every input is never decoded (`while seek < end - 16000`).
        let window_padding = (options.window_clip_time * SAMPLE_RATE as f32) as isize;
        let window_samples = self.m.window_samples;
        let audio_arr = coreml::new_array(&[window_samples], MLMultiArrayDataType::Float32)?;
        while (seek as isize) < clip_end as isize - window_padding {
            let segment_size = window_samples
                .min(content_frames - seek)
                .min(clip_end - seek);
            // `AudioProcessor.padOrTrimAudio` (AudioProcessor.swift:140-163): Float32 [480000], zero padded.
            coreml::write_f32_padded(
                &audio_arr,
                &audio[seek..seek + segment_size],
                window_samples,
            );

            let t = Instant::now();
            let mel = self
                .m
                .mel
                .predict(&[("audio", &*audio_arr)])?
                .array("melspectrogram_features")?;
            self.timings.log_mels += t.elapsed().as_secs_f64();
            self.timings.total_log_mel_runs += 1;
            let t = Instant::now();
            let enc = self
                .m
                .encoder
                .predict(&[("melspectrogram_features", &*mel)])?
                .array("encoder_output_embeds")
                .map_err(|_| WhisperError::TranscriptionFailed("Encoder output is nil".into()))?;
            self.timings.encoding += t.elapsed().as_secs_f64();
            self.timings.total_encoding_runs += 1;

            let result = self.decode_with_fallback(
                &enc,
                &mut di,
                options,
                prefilled_cache_size,
                &mut detected_language,
                callback,
            )?;

            let (new_seek, segments) = self.find_seek_point_and_segments(
                &result,
                options,
                all_segments.len(),
                seek,
                segment_size,
            );
            seek = seek.max(new_seek);
            let Some(segments) = segments else { continue };
            for s in &segments {
                all_tokens.extend(&s.tokens);
            }
            all_segments.extend(segments);
            self.timings.total_decoding_windows += 1;
            di.reset(prefilled_cache_size, options.sample_length);
        }

        // `finalizeTranscriptionResult` (TranscribeTask.swift:400-414).
        let words: Vec<u32> = all_tokens
            .iter()
            .copied()
            .filter(|&t| t < tok.special_token_begin)
            .collect();
        self.timings.full_pipeline = started.elapsed().as_secs_f64();
        self.timings.input_audio_seconds = audio.len() as f64 / SAMPLE_RATE as f64;
        Ok(TranscriptionResult {
            text: tok
                .decode(&words)
                .trim_matches(|c: char| c == ' ' || c == '\t')
                .to_owned(),
            segments: all_segments,
            language: detected_language.unwrap_or_else(|| "en".into()),
            timings: self.timings,
            seek_time: None,
        })
    }

    /// `TextDecoder.prefillDecoderInputs` (TextDecoder.swift:299-387).
    fn prefill_decoder_inputs(
        &mut self,
        di: &mut DecodingInputs,
        options: &DecodingOptions,
    ) -> Result<(), WhisperError> {
        let t = &self.m.tokenizer;
        let mut prefill = vec![t.start_of_transcript_token];
        let mut language_token = t.english_token;
        let task_token = t.transcribe_token; // task is always .transcribe for Ember
        if self.m.is_multilingual {
            let lang = options.language.clone().unwrap_or_else(|| "en".into());
            language_token = t
                .convert_token_to_id(&format!("<|{lang}|>"))
                .unwrap_or(t.english_token);
            prefill.push(language_token);
            prefill.push(task_token);
        }
        prefill.push(if options.without_timestamps {
            t.no_timestamps_token
        } else {
            t.time_token_begin
        });
        di.initial_prompt = prefill;

        let mut prefilled_cache_size = 0usize;
        if options.use_prefill_cache
            && let Some(pm) = &self.m.prefill
        {
            let started = Instant::now();
            let task = coreml::new_array(&[1], MLMultiArrayDataType::Int32)?;
            coreml::set_i32(
                &task,
                if task_token == t.transcribe_token {
                    0
                } else {
                    1
                },
            );
            let lang = coreml::new_array(&[1], MLMultiArrayDataType::Int32)?;
            coreml::set_i32(&lang, language_token as i32);
            let out = pm
                .predict(&[("task", &*task), ("language", &*lang)])
                .map_err(|_| WhisperError::PrefillFailed("Prefill failed".into()))?;
            let k = out.array("key_cache_prefill")?;
            let v = out.array("value_cache_prefill")?;
            let sot_index = di
                .initial_prompt
                .iter()
                .position(|&x| x == t.start_of_transcript_token)
                .unwrap_or(0);
            coreml::update_kv_cache(&di.key_cache, &k, sot_index);
            coreml::update_kv_cache(&di.value_cache, &v, sot_index);
            prefilled_cache_size = coreml::shape(&k)[3];
            coreml::set_i32(&di.cache_length, prefilled_cache_size as i32);
            self.timings.prefill += started.elapsed().as_secs_f64();
        }
        prefilled_cache_size += 1;
        for i in 0..prefilled_cache_size {
            coreml::set_f16_last(&di.kv_cache_update_mask, i, 0.0);
            coreml::set_f16_last(&di.decoder_key_padding_mask, i, 0.0);
        }
        coreml::set_f16_last(&di.kv_cache_update_mask, prefilled_cache_size - 1, 1.0);
        Ok(())
    }

    fn predict_logits(
        &mut self,
        di: &DecodingInputs,
        enc: &MLMultiArray,
    ) -> Result<(Vec<f32>, Array, Array), WhisperError> {
        let t0 = Instant::now();
        let out = self.m.decoder.predict(&[
            ("input_ids", &*di.input_ids),
            ("cache_length", &*di.cache_length),
            ("key_cache", &*di.key_cache),
            ("value_cache", &*di.value_cache),
            ("kv_cache_update_mask", &*di.kv_cache_update_mask),
            ("encoder_output_embeds", enc),
            ("decoder_key_padding_mask", &*di.decoder_key_padding_mask),
        ])?;
        let logits_array = out.array("logits")?;
        let logits = coreml::last_axis_f32(&logits_array)?;
        let k = out.array("key_cache_updates")?;
        let v = out.array("value_cache_updates")?;
        let dt = t0.elapsed().as_secs_f64();
        self.timings.decoding_predictions += dt;
        self.timings.total_decoding_loops += 1;
        if self.timings.first_token_time == 0.0 {
            self.timings.first_token_time = dt;
        }
        Ok((logits, k, v))
    }

    /// `TextDecoder.detectLanguage` (TextDecoder.swift:609-728). Unreachable from Ember (detectLanguage is
    /// never set) but kept for `DecodingOptions` completeness.
    fn detect_language(
        &mut self,
        enc: &MLMultiArray,
        di: &DecodingInputs,
        temperature: f16,
        top_k: usize,
    ) -> Result<String, WhisperError> {
        coreml::set_i32(
            &di.input_ids,
            self.m.tokenizer.start_of_transcript_token as i32,
        );
        coreml::set_i32(&di.cache_length, 0);
        let (mut logits, _, _) = self.predict_logits(di, enc)?;
        // LanguageLogitsFilter (LogitsFilter.swift:226-260)
        for (i, l) in logits.iter_mut().enumerate() {
            if !self.m.tokenizer.all_language_tokens.contains(&(i as u32)) {
                *l = f32::NEG_INFINITY;
            }
        }
        let (tok, _) = sample(&logits, temperature, top_k);
        let lang = self.m.tokenizer.language_of(tok);
        Ok(if LANGUAGE_CODES.contains(&lang.as_str()) {
            lang
        } else {
            "en".into()
        })
    }

    /// `TranscribeTask.decodeWithFallback` (TranscribeTask.swift:285-384).
    fn decode_with_fallback(
        &mut self,
        enc: &MLMultiArray,
        di: &mut DecodingInputs,
        options: &DecodingOptions,
        prefilled_cache_size: usize,
        detected_language: &mut Option<String>,
        callback: TranscriptionCallback<'_>,
    ) -> Result<DecodingResult, WhisperError> {
        // `(0...fallbackCount).map { FloatType(T0) + FloatType(i) * FloatType(increment) }` in Float16.
        let temperatures: Vec<f16> = (0..=options.temperature_fallback_count)
            .map(|i| {
                f16::from_f32(options.temperature)
                    + f16::from_f32(i as f32)
                        * f16::from_f32(options.temperature_increment_on_fallback)
            })
            .collect();
        let mut result = None;
        for (i, temperature) in temperatures.into_iter().enumerate() {
            let mut current = options.clone();
            if self.m.is_multilingual && options.language.is_none() && options.detect_language {
                let lang = self
                    .detect_language(enc, di, temperature, options.top_k)
                    .ok();
                current.language = lang.clone();
                *detected_language = lang;
                if options.use_prefill_prompt {
                    self.prefill_decoder_inputs(di, &current)?;
                }
            }
            let r = self.decode_text(enc, di, temperature, &current, callback)?;
            if detected_language.is_none() {
                *detected_language = Some(r.language.clone());
            }
            let needs_fallback = r.needs_fallback;
            if needs_fallback {
                // `fallbackCount = i; timings.totalDecodingFallbacks = Double(fallbackCount)` (assigned, not summed).
                self.timings.total_decoding_fallbacks = i;
                di.reset(prefilled_cache_size, options.sample_length);
            }
            result = Some(r);
            if !needs_fallback {
                break;
            }
        }
        result.ok_or_else(|| WhisperError::DecodingFailed("Unable to decode text".into()))
    }

    /// `TextDecoder.decodeText` (TextDecoder.swift:730-1045).
    fn decode_text(
        &mut self,
        enc: &MLMultiArray,
        di: &mut DecodingInputs,
        temperature: f16,
        options: &DecodingOptions,
        callback: TranscriptionCallback<'_>,
    ) -> Result<DecodingResult, WhisperError> {
        let tok = &self.m.tokenizer;
        let tb = tok.time_token_begin;
        let prefilled_index = coreml::get_i32(&di.cache_length) as usize;
        let initial_prompt_index = di.initial_prompt.len();
        let mut current: Vec<u32> = di.initial_prompt.clone();
        let mut next = *di.initial_prompt.last().expect("non-empty prompt");
        let mut log_probs = vec![0f32; current.len()];
        let loop_count = options.sample_length.min(MAX_TOKEN_CONTEXT - 1);
        let mut first_token_too_low = false;
        let suppress_tokens: Vec<u32> = options
            .suppress_tokens
            .iter()
            .copied()
            .filter(|&t| t < tok.special_token_begin)
            .collect();
        let mut early_stop = false;

        for token_index in prefilled_index..loop_count {
            let is_prefill = token_index + 1 < initial_prompt_index;
            let is_last_prefill = token_index + 1 == initial_prompt_index;
            let is_first_token = token_index == prefilled_index;
            // Forced prompt; the last prompt token (`<|0.00|>`) is replaced by the model's own timestamp
            // prediction when it predicted one (TextDecoder.swift:770-783).
            if token_index < initial_prompt_index {
                let is_ts = current[token_index] >= tb;
                let model_ts = next >= tb;
                if !(is_last_prefill && is_ts && model_ts) {
                    next = current[token_index];
                } else {
                    current[token_index] = next;
                }
            }
            coreml::set_i32(&di.input_ids, next as i32);
            coreml::set_i32(&di.cache_length, token_index as i32);

            let (mut logits, kup, vup) = self.predict_logits(di, enc)?;
            let t_non = Instant::now();
            // createLogitsFilters order: SuppressBlank, SuppressTokens, TimestampRules (TextDecoder.swift:1047-1089).
            if options.suppress_blank && current.len() == prefilled_index {
                logits[tok.whitespace_token as usize] = f32::NEG_INFINITY;
                logits[tok.end_token as usize] = f32::NEG_INFINITY;
            }
            for &t in &suppress_tokens {
                logits[t as usize] = f32::NEG_INFINITY;
            }
            if !options.without_timestamps {
                timestamp_rules(
                    tok,
                    self.m.is_multilingual,
                    &mut logits,
                    &current,
                    initial_prompt_index,
                );
            }
            let (sampled, logprob) = sample(&logits, temperature, options.top_k);
            next = sampled;
            first_token_too_low = is_first_token
                && options
                    .first_token_log_prob_threshold
                    .is_some_and(|th| logprob < th);
            let completed = sampled == tok.end_token
                || current.len() >= MAX_TOKEN_CONTEXT - 1
                || first_token_too_low;
            if completed {
                self.timings.decoding_non_prediction += t_non.elapsed().as_secs_f64();
                break;
            }
            if !is_prefill {
                current.push(next);
                log_probs.push(logprob);
            }
            coreml::update_kv_cache(&di.key_cache, &kup, token_index);
            coreml::update_kv_cache(&di.value_cache, &vup, token_index);
            coreml::set_f16_last(&di.decoder_key_padding_mask, token_index + 1, 0.0);
            coreml::set_f16_last(&di.kv_cache_update_mask, token_index, 0.0);
            coreml::set_f16_last(&di.kv_cache_update_mask, token_index + 1, 1.0);

            // Progress callback (TextDecoder.swift:912-930). Swift runs it on a detached low-priority task
            // and checks the early-stop flag once per token; here it runs inline, so a `false` stops right
            // after this token (see PORTING_NOTES.md).
            if let Some(cb) = callback {
                let words: Vec<u32> = current
                    .iter()
                    .copied()
                    .filter(|&t| t < tok.special_token_begin)
                    .collect();
                let text = tok.decode(if options.skip_special_tokens {
                    &words
                } else {
                    &current
                });
                let progress = TranscriptionProgress {
                    text,
                    tokens: current.clone(),
                    temperature: None,
                    avg_logprob: Some(log_probs.iter().sum::<f32>() / log_probs.len() as f32),
                    compression_ratio: Some(super::accel::compression_ratio(&current)),
                    // `Int(totalDecodingWindows - totalDecodingFallbacks)`, read at callback time (TranscribeTask.swift:169).
                    window_id: self.timings.total_decoding_windows as i64
                        - self.timings.total_decoding_fallbacks as i64,
                };
                if cb(&progress) == Some(false) && !is_prefill {
                    early_stop = true;
                }
            }
            self.timings.decoding_non_prediction += t_non.elapsed().as_secs_f64();
            if early_stop {
                break;
            }
        }

        // `GreedyTokenSampler.finalize` (TokenSampler.swift:271-281): append EOT (logprob 0) if missing.
        if current.last() != Some(&tok.end_token) {
            current.push(tok.end_token);
            log_probs.push(0.0);
        }
        let start = current
            .iter()
            .position(|&t| t == tok.start_of_transcript_token)
            .unwrap_or(0);
        let end = current
            .iter()
            .position(|&t| t == tok.end_token)
            .unwrap_or(current.len() - 1);
        let tokens = current[start..=end].to_vec();
        let token_log_probs = log_probs[start..=end].to_vec();
        let avg_log_prob = token_log_probs.iter().sum::<f32>() / token_log_probs.len() as f32;
        let words: Vec<u32> = tokens
            .iter()
            .copied()
            .filter(|&t| t < tok.special_token_begin)
            .collect();
        let compression_ratio = super::accel::compression_ratio(&words);
        let temperature_out = (temperature.to_f32() * 1000.0).round() / 1000.0;
        // Upstream TODO (TextDecoder.swift:992): noSpeechProb is never computed → the silence check is inert.
        let no_speech_prob = 0.0f32;

        let mut language = options.language.clone().unwrap_or_else(|| "en".into());
        if options.language.is_none()
            && let Some(t) = tokens.iter().find(|t| tok.all_language_tokens.contains(t))
        {
            language = tok.language_of(*t);
        }

        // `DecodingFallback` (Models.swift:420-444), order matters.
        let needs_fallback = if first_token_too_low {
            true
        } else if options
            .no_speech_threshold
            .is_some_and(|th| no_speech_prob > th)
        {
            false
        } else if options
            .compression_ratio_threshold
            .is_some_and(|th| compression_ratio > th)
        {
            true
        } else {
            options
                .log_prob_threshold
                .is_some_and(|th| avg_log_prob < th)
        };
        Ok(DecodingResult {
            language,
            tokens,
            token_log_probs,
            avg_log_prob,
            no_speech_prob,
            temperature: temperature_out,
            compression_ratio,
            needs_fallback,
        })
    }

    /// `SegmentSeeker.findSeekPointAndSegments` (SegmentSeeker.swift:42-190).
    fn find_seek_point_and_segments(
        &self,
        r: &DecodingResult,
        options: &DecodingOptions,
        all_segments_count: usize,
        current_seek: usize,
        segment_size: usize,
    ) -> (usize, Option<Vec<TranscriptionSegment>>) {
        let tok = &self.m.tokenizer;
        let mut seek = current_seek;
        let time_offset = seek as f32 / SAMPLE_RATE as f32;
        let tt = tok.time_token_begin;
        if let Some(th) = options.no_speech_threshold {
            let mut skip = r.no_speech_prob > th;
            if options
                .log_prob_threshold
                .is_some_and(|lp| r.avg_log_prob > lp)
            {
                skip = false;
            }
            if skip {
                return (seek + segment_size, None);
            }
        }
        let tokens = &r.tokens;
        let is_ts: Vec<bool> = tokens.iter().map(|&t| t >= tt).collect();
        let last3 = &is_ts[is_ts.len().saturating_sub(3)..];
        let single_ts_ending = last3 == [false, true, false];
        let no_ts_ending = last3 == [false, false, false];
        let mut slice_indexes = Vec::new();
        let mut prev = false;
        for (i, &cur) in is_ts.iter().enumerate() {
            if prev && cur {
                slice_indexes.push(i);
            }
            prev = cur;
        }
        let decode_text = |toks: &[u32]| {
            if options.skip_special_tokens {
                let w: Vec<u32> = toks
                    .iter()
                    .copied()
                    .filter(|&t| t < tok.special_token_begin)
                    .collect();
                tok.decode(&w)
            } else {
                tok.decode(toks)
            }
        };
        let mut segments: Vec<TranscriptionSegment> = Vec::new();
        let push = |segments: &mut Vec<TranscriptionSegment>,
                    start: f32,
                    end: f32,
                    range: std::ops::Range<usize>| {
            segments.push(TranscriptionSegment {
                id: all_segments_count + segments.len(),
                seek,
                start,
                end,
                text: decode_text(&tokens[range.clone()]),
                tokens: tokens[range.clone()].to_vec(),
                token_log_probs: r.token_log_probs[range].to_vec(),
                temperature: r.temperature,
                avg_logprob: r.avg_log_prob,
                compression_ratio: r.compression_ratio,
                no_speech_prob: r.no_speech_prob,
            });
        };
        if !slice_indexes.is_empty() {
            if single_ts_ending {
                slice_indexes.push(is_ts.iter().rposition(|&b| b).expect("has timestamp") + 1);
            } else if no_ts_ending {
                slice_indexes.push(tokens.len());
            }
            let mut last_start = 0;
            for &end in &slice_indexes {
                let ts: Vec<u32> = tokens[last_start..end]
                    .iter()
                    .copied()
                    .filter(|&t| t >= tt)
                    .collect();
                let s = (ts[0] - tt) as f32 * SECONDS_PER_TIME_TOKEN;
                let e = (ts[ts.len() - 1] - tt) as f32 * SECONDS_PER_TIME_TOKEN;
                push(
                    &mut segments,
                    time_offset + s,
                    time_offset + e,
                    last_start..end,
                );
                last_start = end;
            }
            if !no_ts_ending {
                let last_tok = tokens[last_start - usize::from(single_ts_ending)] - tt;
                let secs = last_tok as f32 * SECONDS_PER_TIME_TOKEN;
                seek += (secs * SAMPLE_RATE as f32) as usize;
            } else {
                seek += segment_size;
            }
        } else {
            // No consecutive timestamps: one segment for the whole window and seek += segmentSize, which
            // drops the rest of the window after a single `<|t|>` (upstream quirk kept).
            let mut duration = segment_size as f32 / SAMPLE_RATE as f32;
            if let Some(&last) = tokens.iter().rfind(|&&t| t > tt) {
                duration = (last - tt) as f32 * SECONDS_PER_TIME_TOKEN;
            }
            push(
                &mut segments,
                time_offset,
                time_offset + duration,
                0..tokens.len(),
            );
            seek += segment_size;
        }
        (seek, Some(segments))
    }
}

/// `TimestampRulesFilter.filterLogits` (LogitsFilter.swift:73-128).
fn timestamp_rules(
    t: &WhisperTokenizer,
    is_multilingual: bool,
    logits: &mut [f32],
    tokens: &[u32],
    sample_begin_param: usize,
) {
    let tb = t.time_token_begin as usize;
    let sample_begin = if is_multilingual {
        match tokens
            .iter()
            .take(3)
            .position(|&x| x == t.transcribe_token || x == t.translate_token)
        {
            Some(i) => (i + 1).max(sample_begin_param),
            None => return,
        }
    } else {
        sample_begin_param
    };
    if sample_begin > tokens.len() {
        return;
    }
    logits[t.no_timestamps_token as usize] = f32::NEG_INFINITY;
    if tokens.len() > sample_begin {
        let sampled = &tokens[sample_begin..];
        let last_ts = sampled.last().is_some_and(|&x| x as usize >= tb);
        let penult_ts = sampled.len() < 2 || sampled[sampled.len() - 2] as usize >= tb;
        if last_ts {
            if penult_ts {
                logits[tb..].fill(f32::NEG_INFINITY);
            } else {
                logits[..t.end_token as usize].fill(f32::NEG_INFINITY);
            }
        }
        if let Some(&last) = sampled.iter().rfind(|&&x| x as usize >= tb) {
            let last = last as usize;
            let upto = if last_ts && !penult_ts {
                last
            } else {
                last + 1
            };
            logits[tb..upto].fill(f32::NEG_INFINITY);
        }
    }
    if timestamp_mass_wins(logits, tb) {
        logits[..tb].fill(f32::NEG_INFINITY);
    }
}

/// `sumOfProbabilityOverTimestampsIsAboveAnyOtherToken` (LogitsFilter.swift:143-224). BNNS computes
/// logSoftmax / logSumExp / max on Float16 buffers; emulated by rounding the intermediates to f16.
fn timestamp_mass_wins(logits: &[f32], tb: usize) -> bool {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let lse = max + logits.iter().map(|&l| (l - max).exp()).sum::<f32>().ln();
    let lp: Vec<f32> = logits
        .iter()
        .map(|&l| f16::from_f32(l - lse).to_f32())
        .collect();
    let ts = &lp[tb..];
    let tmax = ts.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let ts_lse = if tmax == f32::NEG_INFINITY {
        f32::NEG_INFINITY
    } else {
        f16::from_f32(tmax + ts.iter().map(|&l| (l - tmax).exp()).sum::<f32>().ln()).to_f32()
    };
    let text_max = lp[..tb].iter().copied().fold(f32::NEG_INFINITY, f32::max);
    ts_lse > text_max
}

/// `#available(macOS 15)` in `GreedyTokenSampler.update` (TokenSampler.swift:221-229).
static USE_MLTENSOR_SAMPLER: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
    let v = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion();
    v.majorVersion >= 15
});

fn sample(logits: &[f32], temperature: f16, top_k: usize) -> (u32, f32) {
    if *USE_MLTENSOR_SAMPLER {
        sample_mltensor(logits, temperature, top_k)
    } else {
        sample_bnns(logits, temperature, top_k)
    }
}

/// `GreedyTokenSampler.sampleWithBNNS` (TokenSampler.swift:86-212), used below macOS 15: logits are
/// scaled into a Float16 buffer by `alpha = Float(1 / temperature)` (Float16 division), softmax runs into
/// Float32, top-k picks the first index with `rnd < cumulative`, argmax runs on the unscaled logits, and
/// the logprob is `log(softmax[token])`.
fn sample_bnns(logits: &[f32], temperature: f16, top_k: usize) -> (u32, f32) {
    let scaled: Vec<f32> = if temperature.to_f32() != 0.0 {
        let alpha = (f16::from_f32(1.0) / temperature).to_f32();
        logits
            .iter()
            .map(|&l| f16::from_f32(l * alpha).to_f32())
            .collect()
    } else {
        logits.to_vec()
    };
    let max = scaled.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = scaled.iter().map(|&l| (l - max).exp()).sum();
    let softmax = |i: usize| (scaled[i] - max).exp() / sum;
    let token = if temperature.to_f32() != 0.0 {
        let k = top_k.clamp(1, scaled.len());
        let mut idx: Vec<usize> = (0..scaled.len()).collect();
        idx.select_nth_unstable_by(k - 1, |&a, &b| scaled[b].total_cmp(&scaled[a]));
        let mut top: Vec<usize> = idx[..k].to_vec();
        top.sort_by(|&a, &b| scaled[b].total_cmp(&scaled[a]));
        let probs: Vec<f32> = top.iter().map(|&i| softmax(i)).collect();
        let rnd = probs.iter().sum::<f32>() * rand::rng().random::<f32>();
        let mut acc = 0.0;
        let mut chosen = 0;
        for (i, p) in probs.iter().enumerate() {
            acc += p;
            if rnd < acc {
                chosen = i;
                break;
            }
        }
        top[chosen]
    } else {
        first_argmax(logits)
    };
    (token as u32, softmax(token).ln())
}

fn first_argmax(v: &[f32]) -> usize {
    let mut best = 0;
    for (i, &l) in v.iter().enumerate() {
        if l > v[best] {
            best = i;
        }
    }
    best
}

/// `GreedyTokenSampler.sampleWithMLTensor` (TokenSampler.swift:40-82), macOS 15+.
/// T=0: argmax with `log(softmax)`; T>0: top-k multinomial with unseeded randomness, logprob from the
/// temperature-scaled softmax; the pick is the first index whose cumulative sum is `>= rnd`
/// (`argsort` of `cum + 100·(cum < rnd)`, index 0 if none).
fn sample_mltensor(logits: &[f32], temperature: f16, top_k: usize) -> (u32, f32) {
    let temp = temperature.to_f32();
    let scaled: Vec<f32> = if temp != 0.0 {
        logits.iter().map(|&l| l / temp).collect()
    } else {
        logits.to_vec()
    };
    let max = scaled.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = scaled.iter().map(|&l| (l - max).exp()).sum();
    let prob = |i: usize| (scaled[i] - max).exp() / sum;
    if temp != 0.0 {
        let k = top_k.clamp(1, scaled.len());
        let mut idx: Vec<usize> = (0..scaled.len()).collect();
        idx.select_nth_unstable_by(k - 1, |&a, &b| scaled[b].total_cmp(&scaled[a]));
        let mut top: Vec<usize> = idx[..k].to_vec();
        top.sort_by(|&a, &b| scaled[b].total_cmp(&scaled[a]));
        let probs: Vec<f32> = top.iter().map(|&i| prob(i)).collect();
        let rnd = probs.iter().sum::<f32>() * rand::rng().random::<f32>();
        let mut acc = 0.0;
        let mut chosen = 0;
        for (i, p) in probs.iter().enumerate() {
            acc += p;
            if acc >= rnd {
                chosen = i;
                break;
            }
        }
        (top[chosen] as u32, probs[chosen].ln())
    } else {
        let best = first_argmax(&scaled);
        (best as u32, prob(best).ln())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_temperatures_are_float16() {
        let t: Vec<f32> = (0..=5)
            .map(|i| (f16::from_f32(0.0) + f16::from_f32(i as f32) * f16::from_f32(0.2)).to_f32())
            .map(|x| (x * 1000.0).round() / 1000.0)
            .collect();
        assert_eq!(t, vec![0.0, 0.2, 0.4, 0.6, 0.8, 1.0]);
    }

    #[test]
    fn greedy_sample_is_first_argmax() {
        let (t, lp) = sample(&[0.0, 2.0, 2.0, -1.0], f16::from_f32(0.0), 5);
        assert_eq!(t, 1);
        assert!(lp < 0.0);
    }

    #[test]
    fn bnns_and_mltensor_paths_agree_at_t0() {
        let logits = [0.5f32, 3.25, -1.0, 3.0, 2.0];
        let z = f16::from_f32(0.0);
        assert_eq!(sample_bnns(&logits, z, 5), sample_mltensor(&logits, z, 5));
        // T>0 always picks from the top-k and reports a finite logprob on both paths.
        let t = f16::from_f32(0.4);
        for _ in 0..50 {
            let (a, la) = sample_bnns(&logits, t, 2);
            let (b, lb) = sample_mltensor(&logits, t, 2);
            assert!([1, 3].contains(&a) && [1, 3].contains(&b));
            assert!(la.is_finite() && lb.is_finite());
        }
    }
}

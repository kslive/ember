//! Generation — port of mlx-swift-lm 3.31.4 `MLXLMCommon/Evaluate.swift` (`TokenIterator`
//! `:555-769`, `generateLoopTask` `:1813-1945` with `TextToolTokenLoopHandler` `:2248-2343`) and
//! `MLXLLM/LLMModel.swift:21-50` (`prepare`: chunked prefill).
use crate::kv_cache::{PromptCache, maybe_quantize_kv_cache};
use crate::model::LanguageModel;
use crate::sample::{RepetitionContext, Sampler, processor_from_parameters};
use crate::text::{NaiveStreamingDetokenizer, StopStringFilter, ToolCallProcessor};
use crate::tokenizer::EmberTokenizer;
use crate::{GenerateParameters, LlmError};
use ember_mlx::{Array, Result as MlxResult, ops, transforms};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// `GenerateStopReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// EOS / unknown token (or a stop string).
    Stop,
    /// `max_tokens` reached.
    Length,
    /// Aborted by the caller.
    Cancelled,
}

/// Result of one generation (`GenerateCompletionInfo` + the concatenated `.chunk` text).
#[derive(Clone, Debug)]
pub struct GenerateOutput {
    pub text: String,
    /// Generated token ids (stop token excluded).
    pub tokens: Vec<u32>,
    pub prompt_tokens: usize,
    /// Time to the first token, including prefill (`promptTime`).
    pub prompt_time: Duration,
    pub generate_time: Duration,
    pub stop_reason: StopReason,
}

impl GenerateOutput {
    pub fn tokens_per_second(&self) -> f64 {
        self.tokens.len() as f64 / self.generate_time.as_secs_f64().max(1e-9)
    }
    pub fn prompt_tokens_per_second(&self) -> f64 {
        self.prompt_tokens as f64 / self.prompt_time.as_secs_f64().max(1e-9)
    }
}

/// `TokenIterator`: pipelined decode (`asyncEval` of step N+1 before reading token N).
pub struct TokenIterator<'a> {
    model: &'a LanguageModel,
    cache: &'a mut PromptCache,
    y: Array,
    processor: Option<RepetitionContext>,
    /// Additive [vocab] mask (0 / -inf) applied after the processor, before sampling.
    logit_mask: Option<Array>,
    sampler: Sampler,
    pub token_count: usize,
    pub max_tokens: Option<usize>,
    kv_bits: Option<i32>,
    kv_group_size: i32,
    quantized_kv_start: i32,
    pub prompt_prefill_time: Duration,
}

impl<'a> TokenIterator<'a> {
    /// `TokenIterator(input:model:cache:parameters:)`; `prompt` must be non-empty. Returns
    /// `Ok(None)` when `abort` is set before or between prefill chunks (Ember addition: lets a
    /// pending `LiveLLM` load/prewarm skip a long prefill; the cache is then partially filled
    /// and must be discarded by the caller). `logit_mask` (Rust-port addition) is added to
    /// every step's logits, e.g. the [`crate::script_guard`] CJK ban.
    pub fn new(
        model: &'a LanguageModel,
        prompt: &[u32],
        cache: &'a mut PromptCache,
        p: &GenerateParameters,
        logit_mask: Option<&Array>,
        abort: &AtomicBool,
    ) -> MlxResult<Option<Self>> {
        let processor = processor_from_parameters(p)?;
        let sampler = Sampler::from_parameters(p)?;
        let ids: Vec<i32> = prompt.iter().map(|&t| t as i32).collect();
        let mut it = TokenIterator {
            model,
            cache,
            y: Array::from_i32(&ids, &[ids.len() as i32]),
            processor,
            logit_mask: logit_mask.cloned(),
            sampler,
            token_count: 0,
            max_tokens: p.max_tokens,
            kv_bits: p.kv_bits,
            kv_group_size: p.kv_group_size,
            quantized_kv_start: p.quantized_kv_start.min(i32::MAX as usize) as i32,
            prompt_prefill_time: Duration::ZERO,
        };
        let t = Instant::now();
        if !it.prepare(&ids, p.prefill_step_size, abort)? {
            return Ok(None);
        }
        it.prompt_prefill_time = t.elapsed();
        Ok(Some(it))
    }

    /// `prepare(input:windowSize:)` + `LLMModel.prepare`: while more than `step` tokens remain,
    /// run a `step`-token chunk and `asyncEval` the caches; `eval` once; then the remaining
    /// tokens (incl. the last) go through `step(previous:)` which samples token 1.
    fn prepare(&mut self, ids: &[i32], prefill_step: usize, abort: &AtomicBool) -> MlxResult<bool> {
        if let Some(proc) = &mut self.processor {
            proc.prompt(&self.y)?;
        }
        let step = prefill_step.max(1);
        let mut pos = 0usize;
        while ids.len() - pos > step {
            if abort.load(Ordering::SeqCst) {
                return Ok(false);
            }
            let chunk = Array::from_i32(&ids[pos..pos + step], &[1, step as i32]);
            let _logits = self.model.forward(&chunk, self.cache)?;
            transforms::async_eval(&self.cache.inner_state())?;
            pos += step;
        }
        transforms::eval(&self.cache.inner_state())?;
        let rest = Array::from_i32(&ids[pos..], &[(ids.len() - pos) as i32]);
        let token = self.step(&rest)?;
        self.y = token;
        transforms::async_eval(&[&self.y])?;
        Ok(true)
    }

    /// `step(previous:)`: forward `previous[newAxis]`, maybe quantize the KV cache, sample.
    fn step(&mut self, previous: &Array) -> MlxResult<Array> {
        let input = ops::expand_dims(previous, 0)?;
        let logits = self.model.forward(&input, self.cache)?;
        maybe_quantize_kv_cache(self.cache, self.kv_bits, self.kv_group_size, self.quantized_kv_start)?;
        self.convert_to_token(&logits)
    }

    /// `convertToToken(logits:)`: `logits[0..., -1, 0...]` → processor → (mask) → sampler.
    fn convert_to_token(&mut self, logits: &Array) -> MlxResult<Array> {
        let s = logits.shape();
        let (b, l, v) = (s[0], s[1], s[2]);
        let last = ops::reshape(&ops::slice(logits, &[0, l - 1, 0], &[b, l, v])?, &[b, v])?;
        let last = match &self.processor {
            Some(p) => p.process(&last)?,
            None => last,
        };
        let last = match &self.logit_mask {
            Some(m) => ops::add(&last, m)?,
            None => last,
        };
        let y = self.sampler.sample(&last)?;
        if let Some(p) = &mut self.processor {
            p.did_sample(&y)?;
        }
        Ok(y)
    }

    /// `next()`.
    pub fn next_token(&mut self) -> MlxResult<Option<u32>> {
        if let Some(m) = self.max_tokens
            && self.token_count >= m
        {
            return Ok(None);
        }
        let previous = self.y.clone();
        let token = self.step(&previous)?;
        self.y = token;
        transforms::async_eval(&[&self.y])?;
        self.token_count += 1;
        Ok(Some(previous.item_u32_any()?))
    }
}

trait ItemAny {
    fn item_u32_any(&self) -> MlxResult<u32>;
}

impl ItemAny for Array {
    /// `item(Int.self)` of a sampled token (argmax → uint32, categorical → uint32).
    fn item_u32_any(&self) -> MlxResult<u32> {
        match self.dtype() {
            ember_mlx::Dtype::Uint32 => self.item_u32(),
            _ => self.item_i32().map(|v| v as u32),
        }
    }
}

/// Stop-token set of a loaded model (`buildStopTokenIds`) + `unknownTokenId` + stop strings.
pub struct StopTokens {
    pub eos_token_ids: HashSet<u32>,
    pub unknown_token_id: Option<u32>,
    pub stop_strings: Vec<String>,
}

/// `generate(input:cache:parameters:context:)` consumed like Ember (`for await` over `.chunk`s).
/// `on_chunk` receives each displayable chunk; `abort` is checked before handling every token
/// (Swift `Task.isCancelled` after Ember breaks out of the stream). `logit_mask`: see
/// [`TokenIterator::new`].
#[allow(clippy::too_many_arguments)]
pub fn generate(
    model: &LanguageModel,
    tokenizer: &EmberTokenizer,
    stops: &StopTokens,
    prompt: &[u32],
    cache: &mut PromptCache,
    params: &GenerateParameters,
    logit_mask: Option<&Array>,
    abort: &AtomicBool,
    on_chunk: &mut dyn FnMut(&str),
) -> Result<GenerateOutput, LlmError> {
    if prompt.is_empty() {
        return Err(LlmError::Mlx("empty prompt".into()));
    }
    if abort.load(Ordering::SeqCst) {
        return Err(LlmError::Cancelled);
    }
    let Some(mut iterator) = TokenIterator::new(model, prompt, cache, params, logit_mask, abort)? else {
        return Err(LlmError::Cancelled);
    };
    let mut start = Instant::now();
    let mut prompt_time: Option<Duration> = None;
    let mut detokenizer = NaiveStreamingDetokenizer::new(|ids: &[u32]| tokenizer.decode(ids));
    let mut stop_filter = StopStringFilter::new(stops.stop_strings.iter().cloned());
    let mut tools = ToolCallProcessor::new();
    let mut text = String::new();
    let mut tokens = Vec::new();
    let mut stop_reason = None;
    let mut emit = |s: &str, text: &mut String| {
        if !s.is_empty() {
            text.push_str(s);
            on_chunk(s);
        }
    };

    while let Some(token) = iterator.next_token()? {
        if abort.load(Ordering::SeqCst) {
            stop_reason = Some(StopReason::Cancelled);
            break;
        }
        if prompt_time.is_none() {
            let now = Instant::now();
            prompt_time = Some(now - start);
            start = now;
        }
        if Some(token) == stops.unknown_token_id || stops.eos_token_ids.contains(&token) {
            stop_reason = Some(StopReason::Stop);
            break;
        }
        tokens.push(token);
        // TextToolTokenLoopHandler.onToken
        detokenizer.append(token);
        if let Some(chunk) = detokenizer.next_chunk() {
            let (out, stopped) = stop_filter.process(&chunk);
            if let Some(t) = out
                && let Some(shown) = tools.process_chunk(&t)
            {
                emit(&shown, &mut text);
            }
            if stopped {
                stop_reason = Some(StopReason::Stop);
                break;
            }
        }
    }
    if stop_reason.is_none() {
        stop_reason = Some(match iterator.max_tokens {
            Some(m) if iterator.token_count >= m => StopReason::Length,
            _ => StopReason::Cancelled,
        });
    }
    // onGenerationEnd
    if let Some(t) = stop_filter.finish()
        && let Some(shown) = tools.process_chunk(&t)
    {
        emit(&shown, &mut text);
    }
    if let Some(buffered) = tools.process_eos()
        && !buffered.is_empty()
    {
        emit(&buffered, &mut text);
    }
    let generate_time = start.elapsed();
    let prefill = iterator.prompt_prefill_time;
    drop(iterator);
    transforms::synchronize()?;
    let prompt_time = prompt_time.unwrap_or(Duration::ZERO) + prefill;
    Ok(GenerateOutput {
        text,
        tokens,
        prompt_tokens: prompt.len(),
        prompt_time,
        generate_time,
        stop_reason: stop_reason.unwrap_or(StopReason::Cancelled),
    })
}

//! Samplers and logit processors — port of mlx-swift-lm 3.31.4 `Evaluate.swift:157-421`
//! (`ArgMaxSampler`, `TopPSampler`, `CategoricalSampler`, `TokenRing`, `RepetitionContext`).
//! Presence/frequency penalties are not ported: Ember never sets them.
use crate::GenerateParameters;
use ember_mlx::random::{self, RandomState};
use ember_mlx::{Array, Dtype, Result, ops};

/// `LogitSampler`.
pub enum Sampler {
    ArgMax,
    TopP(TopPSampler),
    Categorical { temp: Array, random_state: RandomState },
}

impl Sampler {
    /// `GenerateParameters.sampler()`.
    pub fn from_parameters(p: &GenerateParameters) -> Result<Sampler> {
        let uses_top_p = p.top_p > 0.0 && p.top_p < 1.0;
        let uses_top_k = p.top_k > 0;
        let uses_min_p = p.min_p > 0.0;
        if p.temperature == 0.0 {
            Ok(Sampler::ArgMax)
        } else if uses_top_p || uses_top_k || uses_min_p {
            Ok(Sampler::TopP(TopPSampler::new(p.temperature, p.top_p, p.top_k, p.min_p, p.seed)?))
        } else {
            Ok(Sampler::Categorical { temp: Array::scalar_f32(p.temperature), random_state: random_state(p.seed)? })
        }
    }

    /// `sample(logits:)` on [1, vocab] logits → [1] token.
    pub fn sample(&mut self, logits: &Array) -> Result<Array> {
        match self {
            Sampler::ArgMax => ops::argmax_axis(logits, -1, false),
            Sampler::TopP(s) => s.sample(logits),
            Sampler::Categorical { temp, random_state } => {
                let scaled = ops::multiply(logits, &inverse(temp)?)?;
                random::categorical(&scaled, -1, &random_state.next_key()?)
            }
        }
    }
}

/// `1 / temp` with `temp: MLXArray(Float)` (Float literal converted to temp's dtype).
fn inverse(temp: &Array) -> Result<Array> {
    ops::divide(&Array::scalar_f32_as(1.0, temp.dtype())?, temp)
}

fn random_state(seed: Option<u64>) -> Result<RandomState> {
    match seed {
        Some(s) => RandomState::with_seed(s),
        None => RandomState::from_uptime(),
    }
}

/// `TopPSampler`: filters top_p → min_p → top_k on untempered logprobs, then
/// `categorical(logprobs * (1 / temp))`.
pub struct TopPSampler {
    temp: Array,
    top_p: Option<Array>,
    top_k: Option<i32>,
    min_p: Option<Array>,
    neg_inf: Array,
    random_state: RandomState,
}

impl TopPSampler {
    pub fn new(temperature: f32, top_p: f32, top_k: i32, min_p: f32, seed: Option<u64>) -> Result<Self> {
        Ok(TopPSampler {
            temp: Array::scalar_f32(temperature),
            top_p: (top_p > 0.0 && top_p < 1.0).then(|| Array::scalar_f32(top_p)),
            top_k: (top_k > 0).then_some(top_k),
            min_p: (min_p > 0.0).then(|| Array::scalar_f32(min_p)),
            neg_inf: Array::scalar_f32(f32::NEG_INFINITY),
            random_state: random_state(seed)?,
        })
    }

    pub fn sample(&mut self, logits: &Array) -> Result<Array> {
        let logits = if logits.dtype() == Dtype::Bfloat16 { ops::astype(logits, Dtype::Float32)? } else { logits.clone() };
        let mut logprobs = ops::log_softmax(&logits, -1)?;
        if let Some(top_p) = &self.top_p {
            logprobs = self.apply_top_p(&logprobs, top_p)?;
        }
        if let Some(min_p) = &self.min_p {
            logprobs = self.apply_min_p(&logprobs, min_p)?;
        }
        if let Some(k) = self.top_k {
            logprobs = self.apply_top_k(&logprobs, k)?;
        }
        let scaled = ops::multiply(&logprobs, &inverse(&self.temp)?)?;
        random::categorical(&scaled, -1, &self.random_state.next_key()?)
    }

    fn apply_top_p(&self, logprobs: &Array, top_p: &Array) -> Result<Array> {
        let sorted_indices = ops::argsort_axis(logprobs, -1)?;
        let sorted_logprobs = ops::take_along_axis(logprobs, &sorted_indices, -1)?;
        let sorted_probs = ops::exp(&sorted_logprobs)?;
        let cumulative = ops::cumsum(&sorted_probs, -1, false, true)?;
        // `1 - topP`: Int literal 1 converted to topP's dtype.
        let one = Array::scalar_f32_as(1.0, top_p.dtype())?;
        let threshold = ops::subtract(&one, top_p)?;
        let filtered = ops::where_(&ops::greater(&cumulative, &threshold)?, &sorted_logprobs, &self.neg_inf)?;
        ops::put_along_axis(logprobs, &sorted_indices, &filtered, -1)
    }

    fn apply_min_p(&self, logprobs: &Array, min_p: &Array) -> Result<Array> {
        let max_logprob = ops::max_axis(logprobs, -1, true)?;
        let threshold = ops::add(&max_logprob, &ops::log(min_p)?)?;
        ops::where_(&ops::greater_equal(logprobs, &threshold)?, logprobs, &self.neg_inf)
    }

    fn apply_top_k(&self, logprobs: &Array, top_k: i32) -> Result<Array> {
        let vocab = logprobs.dim(-1);
        if top_k >= vocab {
            return Ok(logprobs.clone());
        }
        let part = ops::argpartition_axis(&ops::negative(logprobs)?, top_k - 1, -1)?;
        let s = part.shape();
        let mut start = vec![0; s.len()];
        *start.last_mut().unwrap() = top_k;
        let mask_indices = ops::slice(&part, &start, &s)?;
        ops::put_along_axis(logprobs, &mask_indices, &self.neg_inf, -1)
    }
}

/// `TokenRing`: GPU-resident ring buffer of the last `capacity` token ids.
pub struct TokenRing {
    buffer: Array,
    count: i32,
    write_index: i32,
    capacity: i32,
    positions: Array,
}

impl TokenRing {
    pub fn new(capacity: i32) -> Result<TokenRing> {
        assert!(capacity > 0);
        Ok(TokenRing {
            buffer: ops::zeros(&[capacity], Dtype::Int32)?,
            count: 0,
            write_index: 0,
            capacity,
            positions: ops::arange_i32(0, capacity)?,
        })
    }

    /// `validTokens`.
    pub fn valid_tokens(&self) -> Result<Option<Array>> {
        if self.count == 0 {
            return Ok(None);
        }
        if self.count < self.capacity { Ok(Some(ops::slice(&self.buffer, &[0], &[self.count])?)) } else { Ok(Some(self.buffer.clone())) }
    }

    /// `loadPrompt(_:)`: keeps the last `capacity` prompt tokens.
    pub fn load_prompt(&mut self, prompt: &Array) -> Result<()> {
        let tokens = ops::flatten(&ops::astype(prompt, Dtype::Int32)?)?;
        let n = tokens.size() as i32;
        if n <= self.capacity {
            if n < self.capacity {
                let padding = ops::zeros(&[self.capacity - n], Dtype::Int32)?;
                self.buffer = ops::concatenate(&[&tokens, &padding], 0)?;
            } else {
                self.buffer = tokens;
            }
            self.count = n;
            self.write_index = n % self.capacity;
        } else {
            self.buffer = ops::slice(&tokens, &[n - self.capacity], &[n])?;
            self.count = self.capacity;
            self.write_index = 0;
        }
        Ok(())
    }

    /// `append(_:)` via a mask write (no host sync).
    pub fn append(&mut self, token: &Array) -> Result<()> {
        let mask = ops::equal(&self.positions, &Array::scalar_i32(self.write_index))?;
        self.buffer = ops::where_(&mask, &ops::astype(token, Dtype::Int32)?, &self.buffer)?;
        self.write_index = (self.write_index + 1) % self.capacity;
        self.count = (self.count + 1).min(self.capacity);
        Ok(())
    }
}

/// `RepetitionContext` inside `PenaltyProcessor`.
pub struct RepetitionContext {
    ring: TokenRing,
    repetition_penalty: f32,
}

impl RepetitionContext {
    pub fn new(repetition_penalty: f32, context_size: usize) -> Result<Self> {
        Ok(RepetitionContext { ring: TokenRing::new(context_size as i32)?, repetition_penalty })
    }

    pub fn prompt(&mut self, prompt: &Array) -> Result<()> {
        self.ring.load_prompt(prompt)
    }

    /// `logit < 0 ? logit * p : logit / p` at every ring token id (per occurrence).
    pub fn process(&self, logits: &Array) -> Result<Array> {
        let Some(indices) = self.ring.valid_tokens()? else { return Ok(logits.clone()) };
        let idx = ops::expand_dims(&ops::astype(&indices, Dtype::Uint32)?, 0)?;
        let selected = ops::take_along_axis(logits, &idx, -1)?;
        let dt = selected.dtype();
        let p = Array::scalar_f32_as(self.repetition_penalty, dt)?;
        let zero = Array::scalar_f32_as(0.0, dt)?;
        let selected = ops::where_(
            &ops::less(&selected, &zero)?,
            &ops::multiply(&selected, &p)?,
            &ops::divide(&selected, &p)?,
        )?;
        ops::put_along_axis(logits, &idx, &selected, -1)
    }

    pub fn did_sample(&mut self, token: &Array) -> Result<()> {
        self.ring.append(token)
    }
}

/// `GenerateParameters.processor()` (repetition only; presence/frequency unset in Ember).
pub fn processor_from_parameters(p: &GenerateParameters) -> Result<Option<RepetitionContext>> {
    match p.repetition_penalty {
        Some(rp) if rp != 0.0 && p.repetition_context_size > 0 => {
            Ok(Some(RepetitionContext::new(rp, p.repetition_context_size)?))
        }
        _ => Ok(None),
    }
}

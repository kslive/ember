//! Port of `Services/Summary/Sources/LiveLLM.swift` — the live overlay's dedicated MLX
//! container with a KV PREFIX CACHE retained across passes. Separate from
//! `SummaryService` (each would evict the other). `Clone + Send + Sync`; `load` and
//! `generate` are blocking (worker threads only).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ember_core::SummaryCatalog;
use ember_llm::{AdditionalContext, ChatMessage, GenerateParameters, ModelContainer, PromptCache, memory, trim_prompt_cache};
use ember_platform::paths;

use crate::live_context::live_sampling;
use crate::service::{has_enough_ram, is_downloaded, physical_gb};
use crate::text::{gcount, gdrop_first};

/// LL:47 — re-anchor near 3000 prompt tokens.
pub const REANCHOR_TOKENS: usize = 3000;
/// LL:48 — anchored tail length (graphemes).
pub const TAIL_CHARS: usize = 1600;

#[derive(Default)]
struct PromptState {
    kv_cache: Option<PromptCache>,
    cached_tokens: Vec<u32>,
    anchor_chars: usize,
}

impl PromptState {
    /// `resetPromptCache()` (LL:98-102).
    fn reset(&mut self) {
        self.kv_cache = None;
        self.cached_tokens.clear();
        self.anchor_chars = 0;
    }
}

struct Inner {
    container: Mutex<Option<(ModelContainer, String)>>,
    is_ready: AtomicBool,
    abort_requested: Arc<AtomicBool>,
    last_error: Mutex<Option<String>>,
    last_pass_stats: Mutex<Option<String>>,
    /// Prompt-cache state. Only taken/stored briefly — never held across a pass, so
    /// `unload()` (main thread, LL:90-96) never waits on generation.
    prompt: Mutex<PromptState>,
    /// Bumped by every external reset; a pass writes its cache back only if unchanged.
    epoch: AtomicU64,
}

#[derive(Clone)]
pub struct LiveLLM {
    inner: Arc<Inner>,
}

impl Default for LiveLLM {
    fn default() -> Self {
        Self::new()
    }
}

fn env_f32(key: &str) -> Option<f32> {
    std::env::var(key).ok().and_then(|v| v.parse().ok())
}
fn env_i64(key: &str) -> Option<i64> {
    std::env::var(key).ok().and_then(|v| v.parse().ok())
}

/// `commonPrefix` (LL:222-229).
pub fn common_prefix(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

impl LiveLLM {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                container: Mutex::new(None),
                is_ready: AtomicBool::new(false),
                abort_requested: Arc::new(AtomicBool::new(false)),
                last_error: Mutex::new(None),
                last_pass_stats: Mutex::new(None),
                prompt: Mutex::new(PromptState::default()),
                epoch: AtomicU64::new(0),
            }),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.inner.is_ready.load(Ordering::SeqCst)
    }
    pub fn last_error(&self) -> Option<String> {
        self.inner.last_error.lock().unwrap().clone()
    }
    pub fn last_pass_stats(&self) -> Option<String> {
        self.inner.last_pass_stats.lock().unwrap().clone()
    }
    /// `requestAbort()` (LL:50-52) — any thread.
    pub fn request_abort(&self) {
        self.inner.abort_requested.store(true, Ordering::SeqCst);
    }

    /// `load(repoId:)` (LL:59-88). Never downloads.
    pub fn load(&self, repo_id: &str) -> bool {
        if self.inner.container.lock().unwrap().is_some() {
            return true;
        }
        let need_gb = SummaryCatalog::ALL.iter().find(|m| m.repo_id == repo_id).map(|m| m.ram_hint_gb).unwrap_or(8);
        if !has_enough_ram(need_gb, physical_gb()) {
            *self.inner.last_error.lock().unwrap() = Some(format!("low-memory ({need_gb}GB needed)"));
            return false;
        }
        if !is_downloaded(repo_id) {
            *self.inner.last_error.lock().unwrap() = Some(format!("model not downloaded ({repo_id})"));
            return false;
        }
        self.load_dir(&paths::mlx_model_dir(repo_id), repo_id)
    }

    /// Load body (LL:74-87); `repo_id` drives the sampling family. Also used by benches
    /// to load a lab COPY of a model.
    pub fn load_dir(&self, dir: &std::path::Path, repo_id: &str) -> bool {
        memory::set_cache_limit(memory::EMBER_CACHE_LIMIT);
        self.reset_prompt_cache();
        match ModelContainer::load(dir) {
            Ok(c) => {
                *self.inner.container.lock().unwrap() = Some((c, repo_id.to_string()));
                self.inner.is_ready.store(true, Ordering::SeqCst);
                *self.inner.last_error.lock().unwrap() = None;
                true
            }
            Err(e) => {
                *self.inner.container.lock().unwrap() = None;
                self.inner.is_ready.store(false, Ordering::SeqCst);
                *self.inner.last_error.lock().unwrap() = Some(format!("{e:?}"));
                false
            }
        }
    }

    /// `resetPromptCache()` from outside a pass (LL:98-102): also invalidates the
    /// state an in-flight pass would write back.
    fn reset_prompt_cache(&self) {
        let mut g = self.inner.prompt.lock().unwrap();
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        g.reset();
    }

    /// `unload()` (LL:90-96).
    pub fn unload(&self) {
        *self.inner.container.lock().unwrap() = None;
        self.inner.is_ready.store(false, Ordering::SeqCst);
        self.reset_prompt_cache();
        memory::clear_cache();
    }

    /// `prewarm(system:)` (LL:106-108). Also builds the model's cached CJK mask.
    pub fn prewarm(&self, system: &str) {
        let _ = self.generate(system, "", Some(1), None);
    }

    /// `generate(system:transcript:maxTokens:onText:)` (LL:115-142). `transcript` is the
    /// FULL live transcript. Empty string on any failure. Rust-port addition: CJK tokens are
    /// banned ([`ember_llm::script_guard`]; the overlay is Russian or English only).
    pub fn generate(
        &self,
        system: &str,
        transcript: &str,
        max_tokens: Option<usize>,
        on_text: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> String {
        let Some((container, repo)) = self.inner.container.lock().unwrap().clone() else { return String::new() };
        self.inner.abort_requested.store(false, Ordering::SeqCst);
        let sampling = live_sampling(&repo);
        let mut params = GenerateParameters {
            max_tokens: Some(max_tokens.unwrap_or_else(|| env_i64("EMBER_LIVE_MAXTOK").map(|v| v as usize).unwrap_or(110))),
            temperature: env_f32("EMBER_LIVE_TEMP").unwrap_or(sampling.temperature),
            top_p: env_f32("EMBER_LIVE_TOPP").unwrap_or(sampling.top_p),
            prefill_step_size: 1024,
            repetition_penalty: Some(1.1),
            repetition_context_size: 128,
            suppress_cjk: true,
            ..Default::default()
        };
        let top_k = env_i64("EMBER_LIVE_TOPK").map(|v| v as i32).unwrap_or(sampling.top_k);
        if top_k > 0 {
            params.top_k = top_k;
        }
        let res = memory::with_utility_qos(|| {
            container.perform(|ctx| self.run_pass(ctx, system, transcript, &params, on_text))
        });
        match res {
            Ok(t) => t,
            Err(e) => {
                // `None` = aborted during prefill (LlmError::Cancelled): Swift saw that as a
                // plain early break (no lastError); the partially filled cache is dropped.
                if e.is_some() {
                    *self.inner.last_error.lock().unwrap() = e;
                }
                self.reset_prompt_cache();
                String::new()
            }
        }
    }

    /// `runPass` (LL:145-220).
    fn run_pass(
        &self,
        ctx: &mut ember_llm::ModelContext,
        system: &str,
        transcript: &str,
        params: &GenerateParameters,
        on_text: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<String, Option<String>> {
        let t0 = Instant::now();
        let (mut st, epoch) = {
            let mut g = self.inner.prompt.lock().unwrap();
            (std::mem::take(&mut *g), self.inner.epoch.load(Ordering::SeqCst))
        };
        if std::env::var("EMBER_LIVE_NOCACHE").as_deref() == Ok("1") {
            st.reset();
        }
        let count = gcount(transcript);
        if st.kv_cache.is_none() || count < st.anchor_chars {
            st.reset();
            st.anchor_chars = count.saturating_sub(TAIL_CHARS);
        }
        let mut extra = AdditionalContext::new();
        extra.insert("enable_thinking".into(), serde_json::Value::Bool(false));
        let render = |anchor: usize| -> Result<Vec<u32>, Option<String>> {
            let tail = gdrop_first(transcript, anchor);
            ctx.apply_chat_template(&[ChatMessage::system(system), ChatMessage::user(tail)], Some(&extra))
                .map_err(|e| Some(format!("{e:?}")))
        };
        let mut tokens = render(st.anchor_chars)?;
        if tokens.len() > REANCHOR_TOKENS {
            st.reset();
            st.anchor_chars = count.saturating_sub(TAIL_CHARS);
            tokens = render(st.anchor_chars)?;
        }
        let (mut cache, prefix) = match st.kv_cache.take() {
            Some(mut existing) => {
                let mut prefix = common_prefix(&st.cached_tokens, &tokens);
                if prefix >= tokens.len() {
                    prefix = tokens.len().saturating_sub(1);
                }
                let excess = existing.offset() as i64 - prefix as i64;
                if excess > 0 && trim_prompt_cache(&mut existing, excess as usize) < excess as usize {
                    (ctx.new_cache(params), 0)
                } else {
                    (existing, prefix)
                }
            }
            None => (ctx.new_cache(params), 0),
        };
        let delta = &tokens[prefix..];
        let mut text = String::new();
        let mut since_flush = 0;
        let abort = self.inner.abort_requested.clone();
        let out = ctx.generate(delta, Some(&mut cache), params, &abort, &mut |piece| {
            text.push_str(piece);
            since_flush += 1;
            if since_flush >= 3 {
                since_flush = 0;
                if let Some(f) = on_text {
                    f(&text);
                }
            }
        });
        match out {
            Err(ember_llm::LlmError::Cancelled) => return Err(None),
            Err(e) => return Err(Some(format!("{e:?}"))),
            Ok(_) => {}
        }
        if let Some(f) = on_text {
            f(&text);
        }
        let delta_len = delta.len();
        st.kv_cache = Some(cache);
        st.cached_tokens = tokens;
        {
            let mut g = self.inner.prompt.lock().unwrap();
            if self.inner.epoch.load(Ordering::SeqCst) == epoch {
                *g = st;
            }
        }
        *self.inner.last_pass_stats.lock().unwrap() =
            Some(format!("P={prefix} delta={delta_len}tok {:.2}s", t0.elapsed().as_secs_f64()));
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_prefix_len() {
        assert_eq!(common_prefix(&[1, 2, 3], &[1, 2, 4, 5]), 2);
        assert_eq!(common_prefix(&[], &[1]), 0);
        assert_eq!(common_prefix(&[1, 2], &[1, 2]), 2);
    }
}

//! Port of `Services/Summary/Sources/SummaryService.swift` — local MLX summaries
//! (facts-verified pipeline), the cloud path (DeepSeek / GLM) and model download state.
//!
//! Threading (ARCHITECTURE §4.1): `SummaryService` is a `Clone + Send + Sync` handle.
//! `ensure_loaded` / `summarize` / `summarize_cloud` are BLOCKING — call them from a
//! worker thread (Swift awaited them from MainActor while the MLX work ran detached at
//! `.utility`). State changes are signalled through the `on_change` callback.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ember_core::{ModelDownloadState, SummaryCatalog, SummaryGrounding, SummarySanitize};
use ember_llm::{ChatMessage, GenerateParameters, ModelContainer, hub, memory, think_stripper};
use ember_platform::http::CancelToken;
use ember_platform::hw::{self, ThermalState};
use ember_platform::paths;

use crate::cloud::{self, ClientError, CloudClient, CloudCredential};
use crate::prompts;
use crate::text::{gcount, gsuffix};

/// `SummaryStatus` (SS:8-14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SummaryStatus {
    Idle,
    Loading,
    Ready,
    Generating,
    Error(String),
}

/// What changed (Swift `@Published status` / `@Published states`).
#[derive(Debug, Clone)]
pub enum SummaryEvent {
    Status(SummaryStatus),
    States(HashMap<String, ModelDownloadState>),
}

static NEXT_TASK: AtomicU64 = AtomicU64::new(0);

pub type SummaryCallback = Arc<dyn Fn(SummaryEvent) + Send + Sync>;

struct Loaded {
    container: ModelContainer,
    repo: String,
    context_tokens: i64,
}

struct State {
    status: SummaryStatus,
    states: HashMap<String, ModelDownloadState>,
    loaded: Option<Loaded>,
    /// Download tasks by catalog id (Swift `tasks: [String: Task]`).
    tasks: HashMap<String, (u64, CancelToken)>,
}

struct Inner {
    state: Mutex<State>,
    abort_requested: Arc<AtomicBool>,
    on_change: Mutex<Option<SummaryCallback>>,
    cloud: CloudClient,
}

#[derive(Clone)]
pub struct SummaryService {
    inner: Arc<Inner>,
}

impl Default for SummaryService {
    fn default() -> Self {
        Self::new()
    }
}

/// `isDownloaded(_:)` (SS:43-47).
pub fn is_downloaded(repo_id: &str) -> bool {
    hub::is_downloaded(&paths::mlx_model_dir(repo_id))
}

/// Pinned Hub commit of a catalog repo (`SummaryModelSpec::revision`; `None` = `main`).
pub fn pinned_revision(repo_id: &str) -> Option<&'static str> {
    SummaryCatalog::ALL.iter().find(|m| m.repo_id == repo_id).and_then(|m| m.revision)
}

/// `hasEnoughRAM(minGB:physicalGB:)` (SS:168-170).
pub fn has_enough_ram(min_gb: i64, physical_gb: f64) -> bool {
    physical_gb >= min_gb as f64 - 0.5
}

/// `ProcessInfo.physicalMemory / 1_073_741_824`.
pub fn physical_gb() -> f64 {
    hw::physical_memory() as f64 / 1_073_741_824.0
}

/// `promptBudgetTokens(context:maxGen:)` (SS:270-272).
pub fn prompt_budget_tokens(context: i64, max_gen: i64) -> i64 {
    2000.max((context - max_gen - 1200).min(12000))
}

/// `splitChunks(_:maxChars:)` (SS:320-348). Counts are graphemes (Swift `String.count`).
pub fn split_chunks(text: &str, max_chars: i64) -> Vec<String> {
    if max_chars <= 0 {
        return vec![text.to_string()];
    }
    let overlap = max_chars / 10;
    let mut chunks = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut cur_count: i64 = 0;
    let mut fresh = 0;
    for line in text.split('\n') {
        let lc = gcount(line) as i64;
        if fresh > 0 && cur_count + lc + 1 > max_chars {
            chunks.push(cur.join("\n"));
            let mut tail: Vec<&str> = Vec::new();
            let mut tail_count = 0;
            for kept in cur.iter().rev() {
                let kc = gcount(kept) as i64;
                if tail_count + kc + 1 > overlap {
                    break;
                }
                tail.insert(0, kept);
                tail_count += kc + 1;
            }
            cur = tail;
            cur_count = tail_count;
            fresh = 0;
        }
        cur.push(line);
        cur_count += lc + 1;
        fresh += 1;
    }
    if fresh > 0 {
        chunks.push(cur.join("\n"));
    }
    if chunks.is_empty() {
        chunks.push(text.to_string());
    }
    chunks
}

/// `summaryLanguageCode(selected:)` (SS:353-355) — never auto-detected.
pub fn summary_language_code(selected: ember_core::AppLanguage) -> String {
    selected.raw_value().to_string()
}

/// The facts-verified pipeline of `summarize` (SS:185-228), independent of MLX so it
/// can be unit-tested. `generate(system, user, max_tokens)` is `generateOnce` (the
/// caller appends `/no_think`). `stop()` = `Task.isCancelled || abortRequested`;
/// `thermal()` is sampled before each long-path chunk. Returns the raw write output.
#[allow(clippy::too_many_arguments)] // mirrors summarize's inputs + its three side effects
pub fn run_pipeline(
    transcript: &str,
    language_code: &str,
    system_override: Option<&str>,
    context_tokens: i64,
    generate: &mut dyn FnMut(&str, &str, u32) -> String,
    stop: &dyn Fn() -> bool,
    thermal: &dyn Fn() -> ThermalState,
    sleep: &dyn Fn(Duration),
) -> String {
    let write_system = system_override.map(str::to_string).unwrap_or_else(|| prompts::system(language_code));
    let max_gen: i64 = 6144;
    let budget_chars = prompt_budget_tokens(context_tokens, max_gen) * 2;
    let roster = SummaryGrounding::roster(transcript);
    let numbers = SummaryGrounding::key_numbers(transcript, 20);
    if gcount(transcript) as i64 <= budget_chars {
        let facts_raw = generate(&prompts::facts_system(language_code), &prompts::user_plain(transcript, language_code), 1536);
        let facts = SummaryGrounding::verified_facts(&think_stripper::strip(&facts_raw), transcript);
        generate(
            &write_system,
            &prompts::user(transcript, &facts, &roster, &numbers, language_code),
            max_gen as u32,
        )
    } else {
        let mut notes: Vec<String> = Vec::new();
        for chunk in split_chunks(transcript, budget_chars) {
            if stop() {
                break;
            }
            if matches!(thermal(), ThermalState::Serious | ThermalState::Critical) {
                sleep(Duration::from_secs(5));
            }
            let n = think_stripper::strip(&generate(
                &prompts::chunk_system(language_code),
                &prompts::user_plain(&chunk, language_code),
                1024,
            ));
            let verified = SummaryGrounding::verified_facts(&n, &chunk);
            if !verified.is_empty() {
                notes.push(verified);
            }
        }
        if notes.is_empty() {
            String::new()
        } else {
            generate(
                &write_system,
                &prompts::user(&notes.join("\n"), "", &roster, &numbers, language_code),
                max_gen as u32,
            )
        }
    }
}

/// `GenerateParameters` of `generateOnce` (SS:288-293). Rust-port addition: CJK tokens are
/// always banned ([`ember_llm::script_guard`]) — summaries are Russian or English only, and
/// Qwen-family models occasionally code-switch into Chinese («可能存在» from Qwen3.5 4B).
pub fn summary_parameters(max_tokens: u32) -> GenerateParameters {
    GenerateParameters {
        max_tokens: Some(max_tokens as usize),
        kv_bits: Some(8),
        quantized_kv_start: 256,
        temperature: 0.5,
        top_p: 0.95,
        repetition_penalty: Some(1.1),
        repetition_context_size: 128,
        prefill_step_size: 1024,
        suppress_cjk: true,
        ..Default::default()
    }
}

/// User message + extra chat-template context of `generateOnce` for a model family. Qwen3
/// (hybrid thinking, every Swift 1.7.1 model) keeps Swift's `/no_think` soft switch and no
/// extra context — token-identical prompts. Families added by the Rust port use the template
/// switch instead (Qwen3.5 thinks by default and ignores `/no_think`; GigaChat has no
/// thinking mode and would read `/no_think` as literal text).
pub fn summary_chat_input(model_type: &str, user_prompt: &str) -> (String, Option<ember_llm::AdditionalContext>) {
    if model_type == "qwen3" {
        return (format!("{user_prompt}\n\n/no_think"), None);
    }
    let mut extra = ember_llm::AdditionalContext::new();
    extra.insert("enable_thinking".into(), serde_json::Value::Bool(false));
    (user_prompt.to_string(), Some(extra))
}

impl SummaryService {
    /// `init()` → `refreshStates()`.
    pub fn new() -> Self {
        Self::with_client(CloudClient::default())
    }

    /// Same as `new` with other cloud endpoints (tests: local mock server).
    pub fn with_client(cloud: CloudClient) -> Self {
        let s = Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    status: SummaryStatus::Idle,
                    states: HashMap::new(),
                    loaded: None,
                    tasks: HashMap::new(),
                }),
                abort_requested: Arc::new(AtomicBool::new(false)),
                on_change: Mutex::new(None),
                cloud,
            }),
        };
        s.refresh_states();
        s
    }

    pub fn set_on_change(&self, cb: Option<SummaryCallback>) {
        *self.inner.on_change.lock().unwrap() = cb;
    }

    fn emit(&self, e: SummaryEvent) {
        let cb = self.inner.on_change.lock().unwrap().clone();
        if let Some(cb) = cb {
            cb(e);
        }
    }

    fn set_status(&self, st: SummaryStatus) {
        self.inner.state.lock().unwrap().status = st.clone();
        self.emit(SummaryEvent::Status(st));
    }

    fn set_state(&self, id: &str, st: ModelDownloadState) {
        let snap = {
            let mut s = self.inner.state.lock().unwrap();
            s.states.insert(id.to_string(), st);
            s.states.clone()
        };
        self.emit(SummaryEvent::States(snap));
    }

    pub fn status(&self) -> SummaryStatus {
        self.inner.state.lock().unwrap().status.clone()
    }

    pub fn states(&self) -> HashMap<String, ModelDownloadState> {
        self.inner.state.lock().unwrap().states.clone()
    }

    /// `isReady` — a container is loaded.
    pub fn is_ready(&self) -> bool {
        self.inner.state.lock().unwrap().loaded.is_some()
    }

    pub fn is_downloaded(&self, repo_id: &str) -> bool {
        is_downloaded(repo_id)
    }

    /// `refreshStates()` (SS:36-41).
    pub fn refresh_states(&self) {
        let snap = {
            let mut s = self.inner.state.lock().unwrap();
            for m in SummaryCatalog::ALL.iter() {
                if matches!(s.states.get(m.id), Some(ModelDownloadState::Downloading(_))) {
                    continue;
                }
                let st = if is_downloaded(m.repo_id) { ModelDownloadState::Ready } else { ModelDownloadState::Absent };
                s.states.insert(m.id.to_string(), st);
            }
            s.states.clone()
        };
        self.emit(SummaryEvent::States(snap));
    }

    /// `isDownloading` (SS:49-51).
    pub fn is_downloading(&self) -> bool {
        self.inner.state.lock().unwrap().tasks.values().any(|(_, t)| !t.is_cancelled())
    }

    /// `startDownload(id:repoId:)` (SS:55-63).
    pub fn start_download(&self, id: &str, repo_id: &str) {
        let token = {
            let mut s = self.inner.state.lock().unwrap();
            if s.tasks.contains_key(id) {
                return;
            }
            if is_downloaded(repo_id) {
                drop(s);
                self.set_state(id, ModelDownloadState::Ready);
                return;
            }
            let t = CancelToken::new();
            let seq = NEXT_TASK.fetch_add(1, Ordering::SeqCst);
            s.tasks.insert(id.to_string(), (seq, t.clone()));
            (seq, t)
        };
        let (seq, token) = token;
        self.set_state(id, ModelDownloadState::Downloading(0.0));
        let this = self.clone();
        let (id, repo) = (id.to_string(), repo_id.to_string());
        thread::Builder::new()
            .name("ember-summary-download".into())
            .spawn(move || {
                this.run_download(&id, &repo, &token);
                let mut s = this.inner.state.lock().unwrap();
                // Only clear OUR task (a cancel + restart may have replaced it).
                if s.tasks.get(&id).is_some_and(|(n, _)| *n == seq) {
                    s.tasks.remove(&id);
                }
            })
            .expect("spawn download thread");
    }

    /// `runDownload` (SS:83-105).
    fn run_download(&self, id: &str, repo_id: &str, cancel: &CancelToken) {
        let expected = SummaryCatalog::spec(id).map(|s| s.size_mb).unwrap_or(1) * 1_000_000;
        let dir = paths::mlx_model_dir(repo_id);
        let poll_stop = Arc::new(AtomicBool::new(false));
        // Bytes of the file being transferred (outside `dir` until complete) — see `hub::download`.
        let in_flight = Arc::new(AtomicU64::new(0));
        let poll = {
            let (this, dir, id, stop, cancel) = (self.clone(), dir.clone(), id.to_string(), poll_stop.clone(), cancel.clone());
            let in_flight = in_flight.clone();
            thread::spawn(move || {
                let mut shown = 0.0f64;
                loop {
                    thread::sleep(Duration::from_millis(500));
                    if stop.load(Ordering::SeqCst) || cancel.is_cancelled() {
                        return;
                    }
                    let size = paths::dir_size(&dir) + in_flight.load(Ordering::Relaxed);
                    // Never step back: a finished file leaves `in_flight` a moment before it lands in `dir`.
                    shown = shown.max(if expected > 0 { (size as f64 / expected as f64).min(0.99) } else { 0.0 });
                    let frac = shown;
                    // Check + write in one step (Swift: one MainActor hop, SS:91-93) so a
                    // concurrent cancel/delete is never overwritten.
                    let snap = {
                        let mut s = this.inner.state.lock().unwrap();
                        if matches!(s.states.get(&id), Some(ModelDownloadState::Downloading(_))) {
                            s.states.insert(id.clone(), ModelDownloadState::Downloading(frac));
                            Some(s.states.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(snap) = snap {
                        this.emit(SummaryEvent::States(snap));
                    }
                }
            })
        };
        let result = hub::download(repo_id, pinned_revision(repo_id), &dir, cancel, &|bytes| {
            in_flight.store(bytes, Ordering::Relaxed)
        });
        poll_stop.store(true, Ordering::SeqCst);
        let _ = poll.join();
        if cancel.is_cancelled() {
            return;
        }
        let st = match result {
            Ok(()) if is_downloaded(repo_id) => ModelDownloadState::Ready,
            Ok(()) => ModelDownloadState::Failed("incomplete".into()),
            Err(_) if is_downloaded(repo_id) => ModelDownloadState::Ready,
            Err(e) => ModelDownloadState::Failed(e.to_string()),
        };
        self.set_state(id, st);
    }

    /// `cancelDownload(id:repoId:)` (SS:65-70).
    pub fn cancel_download(&self, id: &str, repo_id: &str) {
        if let Some((_, t)) = self.inner.state.lock().unwrap().tasks.remove(id) {
            t.cancel();
        }
        let _ = std::fs::remove_dir_all(paths::mlx_model_dir(repo_id));
        let st = if is_downloaded(repo_id) { ModelDownloadState::Ready } else { ModelDownloadState::Absent };
        self.set_state(id, st);
    }

    /// `cancelAllDownloads()` (SS:72-81).
    pub fn cancel_all_downloads(&self) {
        let tasks: Vec<(String, (u64, CancelToken))> = self.inner.state.lock().unwrap().tasks.drain().collect();
        for (id, (_, t)) in tasks {
            t.cancel();
            if let Some(spec) = SummaryCatalog::spec(&id) {
                let _ = std::fs::remove_dir_all(paths::mlx_model_dir(spec.repo_id));
            }
            self.set_state(&id, ModelDownloadState::Absent);
        }
    }

    /// `delete(id:repoId:)` (SS:107-112).
    pub fn delete(&self, id: &str, repo_id: &str) {
        self.cancel_download(id, repo_id);
        let _ = std::fs::remove_dir_all(paths::mlx_model_dir(repo_id));
        self.set_state(id, ModelDownloadState::Absent);
        let was_loaded = {
            let mut s = self.inner.state.lock().unwrap();
            if s.loaded.as_ref().is_some_and(|l| l.repo == repo_id) {
                s.loaded = None;
                true
            } else {
                false
            }
        };
        if was_loaded {
            self.set_status(SummaryStatus::Idle);
        }
    }

    /// `unload()` (SS:116-121).
    pub fn unload(&self) {
        self.inner.state.lock().unwrap().loaded = None;
        self.set_status(SummaryStatus::Idle);
        memory::clear_cache();
    }

    /// `abortRequested` (SS:126).
    pub fn abort_requested(&self) -> bool {
        self.inner.abort_requested.load(Ordering::SeqCst)
    }

    /// `requestAbort()` (SS:128-130). Safe from any thread.
    pub fn request_abort(&self) {
        self.inner.abort_requested.store(true, Ordering::SeqCst);
    }

    /// `ensureLoaded(repoId:)` (SS:132-160). Blocking; may download implicitly. `cancel`
    /// = Swift task cancellation of the drain task (stops the implicit download).
    pub fn ensure_loaded(&self, repo_id: &str, cancel: &CancelToken) {
        if self.inner.state.lock().unwrap().loaded.as_ref().is_some_and(|l| l.repo == repo_id) {
            return;
        }
        self.set_status(SummaryStatus::Loading);
        let spec = SummaryCatalog::ALL.iter().find(|m| m.repo_id == repo_id);
        let need_gb = spec.map(|s| s.ram_hint_gb).unwrap_or(4);
        if !has_enough_ram(need_gb, physical_gb()) {
            self.set_status(SummaryStatus::Error("low-memory".into()));
            return;
        }
        memory::set_cache_limit(memory::EMBER_CACHE_LIMIT);
        let dir = paths::mlx_model_dir(repo_id);
        let result = (|| {
            if !is_downloaded(repo_id) {
                hub::download(repo_id, pinned_revision(repo_id), &dir, cancel, &|_| {})?;
            }
            ModelContainer::load(&dir)
        })();
        match result {
            Ok(container) => {
                self.inner.state.lock().unwrap().loaded = Some(Loaded {
                    container,
                    repo: repo_id.to_string(),
                    context_tokens: spec.map(|s| s.context_tokens).unwrap_or(8192),
                });
                self.set_status(SummaryStatus::Ready);
            }
            Err(e) => self.set_status(SummaryStatus::Error(e.to_string())),
        }
    }

    /// Loads a model from an explicit directory (lab/bench use: a COPY of a model, never
    /// the user's cache). Same as `ensure_loaded` minus RAM gate and download.
    pub fn load_from_dir(&self, dir: &Path, context_tokens: i64) -> Result<(), String> {
        memory::set_cache_limit(memory::EMBER_CACHE_LIMIT);
        let container = ModelContainer::load(dir).map_err(|e| e.to_string())?;
        self.inner.state.lock().unwrap().loaded =
            Some(Loaded { container, repo: dir.display().to_string(), context_tokens });
        self.set_status(SummaryStatus::Ready);
        Ok(())
    }

    /// `generateOnce` (SS:285-314).
    fn generate_once(&self, system: &str, user_prompt: &str, max_tokens: u32) -> String {
        let Some(container) = self.inner.state.lock().unwrap().loaded.as_ref().map(|l| l.container.clone()) else {
            return String::new();
        };
        let params = summary_parameters(max_tokens);
        let abort = self.inner.abort_requested.clone();
        let res = memory::with_utility_qos(|| {
            container.perform(|ctx| {
                let (user, extra) = summary_chat_input(ctx.model_type(), user_prompt);
                ctx.generate_chat(
                    &[ChatMessage::system(system), ChatMessage::user(user)],
                    extra.as_ref(),
                    &params,
                    &abort,
                    &mut |_| {},
                )
            })
        });
        match res {
            Ok(out) => out.text,
            // Abort before/within prefill: Swift's loop just broke with no text (no error status).
            Err(ember_llm::LlmError::Cancelled) => String::new(),
            Err(e) => {
                self.set_status(SummaryStatus::Error(e.to_string()));
                String::new()
            }
        }
    }

    /// `summarize(transcript:languageCode:systemOverride:)` (SS:176-240). Blocking.
    pub fn summarize(&self, transcript: &str, language_code: &str, system_override: Option<&str>) -> String {
        let context_tokens = match self.inner.state.lock().unwrap().loaded.as_ref() {
            Some(l) => l.context_tokens,
            None => return String::new(),
        };
        self.set_status(SummaryStatus::Generating);
        self.inner.abort_requested.store(false, Ordering::SeqCst);
        struct ClearOnDrop;
        impl Drop for ClearOnDrop {
            fn drop(&mut self) {
                memory::clear_cache();
            }
        }
        let _defer = ClearOnDrop;

        let raw = run_pipeline(
            transcript,
            language_code,
            system_override,
            context_tokens,
            &mut |s, u, m| self.generate_once(s, u, m),
            &|| self.abort_requested(),
            &hw::thermal_state,
            &thread::sleep,
        );

        if self.abort_requested() {
            self.set_status(if self.is_ready() { SummaryStatus::Ready } else { SummaryStatus::Idle });
            return String::new();
        }
        if raw.is_empty() {
            if !matches!(self.status(), SummaryStatus::Error(_)) {
                self.set_status(SummaryStatus::Error("empty".into()));
            }
            return String::new();
        }
        self.set_status(SummaryStatus::Ready);
        SummarySanitize::clean(&think_stripper::strip(&raw), transcript)
    }

    /// `summarizeCloud(key:model:transcript:languageCode:systemOverride:)` (SS:245-262) for the
    /// credential's provider. Blocking; any error → caller falls back to local. `cancel` =
    /// Swift task cancellation (drainTask.cancel): aborts the request and skips the 65 536 retry.
    pub fn summarize_cloud(
        &self,
        cred: &CloudCredential,
        model: &str,
        transcript: &str,
        language_code: &str,
        system_override: Option<&str>,
        cancel: &CancelToken,
    ) -> Result<String, ClientError> {
        self.set_status(SummaryStatus::Generating);
        let result = (|| {
            let capped = gsuffix(transcript, cred.provider.max_transcript_chars());
            let system = system_override.map(str::to_string).unwrap_or_else(|| prompts::system(language_code));
            let user = prompts::user(
                capped,
                "",
                &SummaryGrounding::roster(capped),
                &SummaryGrounding::key_numbers(capped, 20),
                language_code,
            );
            let raw = cloud::complete_summary(&|| cancel.is_cancelled(), &mut |max| {
                self.inner.cloud.chat(cred, model, &system, &user, max, None, cancel)
            })?;
            let md = SummarySanitize::clean(&think_stripper::strip(&raw), transcript);
            if md.is_empty() {
                return Err(ClientError::EmptyResponse);
            }
            Ok(md)
        })();
        if self.status() == SummaryStatus::Generating {
            self.set_status(if self.is_ready() { SummaryStatus::Ready } else { SummaryStatus::Idle });
        }
        result
    }

    /// The cloud client this service uses (`resolve_model` before every cloud summary).
    pub fn cloud(&self) -> &CloudClient {
        &self.inner.cloud
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SummaryLogicTests.testPromptBudgetTokensCappedAt12k
    #[test]
    fn prompt_budget_tokens_capped_at_12k() {
        assert_eq!(prompt_budget_tokens(40960, 6144), 12000);
        assert_eq!(prompt_budget_tokens(20000, 6144), 12000);
        assert_eq!(prompt_budget_tokens(16000, 6144), 8656);
        assert_eq!(prompt_budget_tokens(8192, 6144), 2000);
    }

    // SummaryLogicTests.testHasEnoughRAMGate
    #[test]
    fn has_enough_ram_gate() {
        assert!(has_enough_ram(16, 16.0));
        assert!(has_enough_ram(16, 32.0));
        assert!(!has_enough_ram(16, 8.0));
        assert!(has_enough_ram(8, 8.0));
        assert!(!has_enough_ram(8, 6.0));
    }

    // SummaryLogicTests.testSummaryLanguageFollowsSelected
    #[test]
    fn summary_language_follows_selected() {
        use ember_core::AppLanguage;
        assert_eq!(summary_language_code(AppLanguage::Ru), "ru");
        assert_eq!(summary_language_code(AppLanguage::En), "en");
    }

    #[test]
    fn summary_parameters_ban_cjk() {
        let p = summary_parameters(1024);
        assert!(p.suppress_cjk);
        assert_eq!((p.max_tokens, p.temperature, p.top_p, p.kv_bits), (Some(1024), 0.5, 0.95, Some(8)));
    }

    #[test]
    fn gigachat_downloads_are_pinned() {
        assert_eq!(pinned_revision("Rocktalkai/GigaChat3.1-10B-A1.8B-MLX-4bit"), Some("8b028531cd856d0b558c0c26d273dc298b4bc3a4"));
        assert_eq!(pinned_revision("mlx-community/Qwen3.5-4B-4bit"), None);
        assert_eq!(pinned_revision("unknown/repo"), None);
    }

    // SplitChunksTests (SummaryLogicTests.swift:274-302).
    #[test]
    fn single_chunk_no_overlap_duplication() {
        assert_eq!(split_chunks("a\nb\nc", 1000), vec!["a\nb\nc"]);
    }

    #[test]
    fn chunks_respect_max_and_overlap() {
        let lines: Vec<String> = (1..=30).map(|i| format!("x{}", i % 10).repeat(20)).collect();
        let text = lines.join("\n");
        let chunks = split_chunks(&text, 600);
        assert!(chunks.len() > 1);
        for c in &chunks {
            assert!(gcount(c) <= 600);
        }
        for i in 1..chunks.len() {
            assert_eq!(chunks[i - 1].split('\n').next_back(), chunks[i].split('\n').next(), "chunk {i}");
        }
        let joined: std::collections::HashSet<&str> = chunks.iter().flat_map(|c| c.split('\n')).collect();
        let want: std::collections::HashSet<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(joined, want);
    }

    #[test]
    fn no_trailing_overlap_only_chunk() {
        let lines: Vec<String> = (1..=10).map(|i| format!("line-{i}-{}", "y".repeat(30))).collect();
        let chunks = split_chunks(&lines.join("\n"), 120);
        assert!(!chunks.last().unwrap().is_empty());
        assert!(chunks.last().unwrap().split('\n').any(|l| l == lines.last().unwrap()));
    }

    #[test]
    fn pipeline_short_path_runs_facts_then_write() {
        let transcript = "Я: бюджет 10 процентов режем\nСобеседник: наймём двух инженеров к 15 марта";
        let mut calls: Vec<(String, String, u32)> = vec![];
        let raw = run_pipeline(
            transcript,
            "ru",
            Some("TEMPLATE"),
            40960,
            &mut |s, u, m| {
                calls.push((s.into(), u.into(), m));
                if calls.len() == 1 {
                    "- [Факт] Я: бюджет режем на 10 процентов\n- [Факт] выдуманный инопланетянин прилетел".into()
                } else {
                    "# Итог".into()
                }
            },
            &|| false,
            &|| ThermalState::Nominal,
            &|_| {},
        );
        assert_eq!(raw, "# Итог");
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, prompts::facts_system("ru"));
        assert_eq!(calls[0].2, 1536);
        assert_eq!(calls[1].0, "TEMPLATE");
        assert_eq!(calls[1].2, 6144);
        assert!(calls[1].1.contains("Участники (метки в транскрипте): Я, Собеседник"));
        assert!(calls[1].1.contains("Проверенные факты"));
        assert!(!calls[1].1.contains("инопланетянин"));
    }

    #[test]
    fn pipeline_long_path_chunks_with_thermal_pause() {
        let line = "Собеседник: обсуждаем план работ на следующий квартал подробно";
        let transcript = vec![line; 800].join("\n");
        assert!(gcount(&transcript) > 24000);
        let mut calls: Vec<(String, u32)> = vec![];
        let slept = std::cell::Cell::new(0);
        let raw = run_pipeline(
            &transcript,
            "en",
            None,
            40960,
            &mut |s, _u, m| {
                calls.push((s.into(), m));
                if m == 1024 { "- [Fact] обсуждаем план работ на квартал".into() } else { "# Plan".into() }
            },
            &|| false,
            &|| ThermalState::Serious,
            &|d| slept.set(slept.get() + d.as_secs()),
        );
        assert_eq!(raw, "# Plan");
        let chunk_calls = calls.iter().filter(|c| c.1 == 1024).count();
        assert!(chunk_calls >= 2);
        assert_eq!(slept.get(), 5 * chunk_calls as u64);
        assert_eq!(calls.last().unwrap().0, prompts::system("en"));
    }
}

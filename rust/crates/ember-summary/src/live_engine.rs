//! UI-free port of `App/Sources/LiveContextEngine.swift` (+ `LiveLog`): real-time,
//! streamed, append-only context feed for the overlay.
//!
//! Swift ran this on the MainActor with child Tasks. Here the engine is a
//! `Clone + Send + Sync` handle; state sits behind one mutex, passes run on worker
//! threads, and every change is reported through `on_event` (from any thread — the
//! app hops to main with `run_on_main`). Ordering/fencing semantics are kept: single
//! flight, latest-wins re-trigger, `pass_id` fencing of stale deltas, explicit
//! `LiveLLM::request_abort` on deadline.

use std::io::Write;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use ember_core::{AppLanguage, SettingsStore, SummaryCatalog};
use ember_platform::http::CancelToken;
use ember_platform::hw;
use ember_platform::log::{Level, Logger};

/// `Logger(subsystem:, category: "live")` (LCE:43). All Swift interpolations here are
/// `privacy: .public`; Swift `warning` == os_log error level.
fn oslog(level: Level, msg: &str) {
    Logger::new("live").log(level, msg, true);
}
use ember_platform::paths;

use crate::cloud::{ClientError, CloudClient, CloudCredential, CloudProvider};
use crate::live_context::{self as logic, LiveContext};
use crate::live_llm::LiveLLM;
use crate::service::is_downloaded;
use crate::text::{gcount, gprefix, gsuffix};

/// LCE:45 — wall-clock cap for ONE pass.
pub const PASS_DEADLINE: Duration = Duration::from_secs(20);
/// LCE:47 — no first delta by now → kill.
pub const FIRST_TOKEN_DEADLINE: Duration = Duration::from_secs(6);
/// LCE:50 — failed cloud re-probed after this.
pub const CLOUD_RETRY_COOLDOWN: Duration = Duration::from_secs(30);
/// LCE:51.
pub const MAX_ENTRIES: usize = 200;
/// LCE:364 — new block after this much new transcript.
pub const BLOCK_CHARS: usize = 250;
/// LCE:186 — first block threshold.
pub const FIRST_BLOCK_CHARS: usize = 200;

/// `LiveContextEngine.Phase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Waiting,
    Active,
    Degraded,
}

/// `LiveContextEntry` (LCE:10-15). `id` replaces the Swift UUID.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveContextEntry {
    pub id: u64,
    /// Seconds since `start()` (Swift `Date().timeIntervalSince(startedAt)`).
    pub at: f64,
    pub context: LiveContext,
}

#[derive(Debug, Clone)]
pub enum LiveEvent {
    Entries(Vec<LiveContextEntry>),
    Phase(Phase),
    /// First cloud failure of a session (`onCloudError`), reason ≤160 chars, with the provider
    /// that failed (the toast reads "<provider>: <reason>").
    CloudError(CloudProvider, String),
}

pub type LiveCallback = Arc<dyn Fn(LiveEvent) + Send + Sync>;

/// Settings/keys the engine reads (Swift read `SettingsStore` + `SecretStore` inline).
/// `Default` reads the real stores; tests may substitute.
#[derive(Clone)]
pub struct LiveSettings {
    pub route: Arc<dyn Fn() -> String + Send + Sync>,
    /// The active cloud provider's credential (`None` = no cloud: local engine or no key).
    pub cloud: Arc<dyn Fn() -> Option<CloudCredential> + Send + Sync>,
    /// The stored model choice of a provider.
    pub cloud_model: Arc<dyn Fn(CloudProvider) -> Option<String> + Send + Sync>,
    pub local_model_id: Arc<dyn Fn() -> String + Send + Sync>,
    pub language: Arc<dyn Fn() -> AppLanguage + Send + Sync>,
}

impl Default for LiveSettings {
    fn default() -> Self {
        Self {
            route: Arc::new(SettingsStore::live_overlay_model_route),
            cloud: Arc::new(CloudCredential::active),
            cloud_model: Arc::new(SettingsStore::cloud_model_id),
            local_model_id: Arc::new(SettingsStore::live_overlay_local_model_id),
            language: Arc::new(AppLanguage::current),
        }
    }
}

struct State {
    entries: Vec<LiveContextEntry>,
    phase: Phase,
    running: bool,
    in_flight: bool,
    latest_text: String,
    last_block_chars: usize,
    last_generated_at: Option<Instant>,
    cloud_failed_at: Option<Instant>,
    /// Resolved live model of the provider it was resolved for.
    cached_cloud_model: Option<(CloudProvider, String)>,
    consecutive_failures: u32,
    started_at: Instant,
    last_launch_at: Option<Instant>,
    last_cloud_error_text: String,
    cloud_error_toast_shown: bool,
    probe_in_flight: bool,
    partial_buffer: String,
    last_flush: Instant,
    pass_id: u64,
    current_pass_entry: Option<u64>,
    pass_base: Option<LiveContext>,
    current_echo_tail: String,
    next_entry_id: u64,
    /// Cancels the in-flight cloud stream when the watchdog fires.
    pass_cancel: Option<CancelToken>,
}

struct Inner {
    st: Mutex<State>,
    llm: LiveLLM,
    cloud: CloudClient,
    settings: LiveSettings,
    on_event: Mutex<Option<LiveCallback>>,
}

#[derive(Clone)]
pub struct LiveContextEngine {
    inner: Arc<Inner>,
}

impl Default for LiveContextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveContextEngine {
    pub fn new() -> Self {
        Self::with(CloudClient::default(), LiveSettings::default())
    }

    pub fn with(cloud: CloudClient, settings: LiveSettings) -> Self {
        Self {
            inner: Arc::new(Inner {
                st: Mutex::new(State {
                    entries: vec![],
                    phase: Phase::Idle,
                    running: false,
                    in_flight: false,
                    latest_text: String::new(),
                    last_block_chars: 0,
                    last_generated_at: None,
                    cloud_failed_at: None,
                    cached_cloud_model: None,
                    consecutive_failures: 0,
                    started_at: Instant::now(),
                    last_launch_at: None,
                    last_cloud_error_text: String::new(),
                    cloud_error_toast_shown: false,
                    probe_in_flight: false,
                    partial_buffer: String::new(),
                    last_flush: Instant::now(),
                    pass_id: 0,
                    current_pass_entry: None,
                    pass_base: None,
                    current_echo_tail: String::new(),
                    next_entry_id: 1,
                    pass_cancel: None,
                }),
                llm: LiveLLM::new(),
                cloud,
                settings,
                on_event: Mutex::new(None),
            }),
        }
    }

    pub fn set_on_event(&self, cb: Option<LiveCallback>) {
        *self.inner.on_event.lock().unwrap() = cb;
    }

    fn emit(&self, e: LiveEvent) {
        let cb = self.inner.on_event.lock().unwrap().clone();
        if let Some(cb) = cb {
            cb(e);
        }
    }

    pub fn entries(&self) -> Vec<LiveContextEntry> {
        self.inner.st.lock().unwrap().entries.clone()
    }
    pub fn phase(&self) -> Phase {
        self.inner.st.lock().unwrap().phase
    }
    pub fn llm(&self) -> &LiveLLM {
        &self.inner.llm
    }

    fn set_phase(&self, p: Phase) {
        self.inner.st.lock().unwrap().phase = p;
        self.emit(LiveEvent::Phase(p));
    }

    fn cred(&self) -> Option<CloudCredential> {
        (self.inner.settings.cloud)()
    }
    fn route(&self) -> String {
        (self.inner.settings.route)()
    }
    fn lang(&self) -> AppLanguage {
        (self.inner.settings.language)()
    }

    /// `localRepoId` (LCE:86-92).
    pub fn local_repo_id(&self) -> Option<String> {
        let downloaded: Vec<String> =
            SummaryCatalog::ALL.iter().filter(|m| is_downloaded(m.repo_id)).map(|m| m.id.to_string()).collect();
        let id = logic::pick_local_model(&(self.inner.settings.local_model_id)(), &downloaded)?;
        SummaryCatalog::spec(&id).map(|s| s.repo_id.to_string())
    }

    /// `canServe` (LCE:97-99).
    pub fn can_serve(&self) -> bool {
        self.cred().is_some() || self.local_repo_id().is_some()
    }

    /// `start()` (LCE:107-157). Blocking (loads + prewarms the local model when needed)
    /// — call from a worker thread, like the Swift `await`.
    pub fn start(&self) {
        {
            let mut s = self.inner.st.lock().unwrap();
            s.entries.clear();
            s.latest_text.clear();
            s.last_block_chars = 0;
            s.cloud_failed_at = None;
            s.in_flight = false;
            s.consecutive_failures = 0;
            s.partial_buffer.clear();
            s.current_pass_entry = None;
            s.last_generated_at = None;
            s.started_at = Instant::now();
            s.running = true;
        }
        self.emit(LiveEvent::Entries(vec![]));
        self.set_phase(Phase::Waiting);
        let route = self.route();
        let cred = self.cred();
        let has_key = cred.is_some();
        live_log::reset();
        let provider = cred.as_ref().map_or("-", |c| c.provider.id());
        live_log::append(&format!("start route={route} hasKey={has_key} provider={provider} lang={}", self.lang().raw_value()));
        let need_resolve = {
            let s = self.inner.st.lock().unwrap();
            cred.as_ref().is_some_and(|c| s.cached_cloud_model.as_ref().is_none_or(|(p, _)| *p != c.provider))
        };
        if route != "local" && need_resolve && let Some(cred) = cred {
            let this = self.clone();
            thread::spawn(move || {
                let stored = (this.inner.settings.cloud_model)(cred.provider);
                let model = this.inner.cloud.resolve_model(&cred, stored.as_deref(), true, &CancelToken::new()).ok().flatten();
                live_log::append(&format!("cloud model resolved: {}", model.as_deref().unwrap_or("NONE")));
                this.inner.st.lock().unwrap().cached_cloud_model = model.map(|m| (cred.provider, m));
            });
        }
        let needs_local_now = route == "local" || !has_key;
        if needs_local_now && let Some(repo) = self.local_repo_id() {
            let ok = self.inner.llm.load(&repo);
            let detail = if ok {
                "OK".to_string()
            } else {
                format!("FAILED: {}", self.inner.llm.last_error().unwrap_or_else(|| "-".into()))
            };
            live_log::append(&format!("local prewarm {detail}"));
            if ok {
                self.inner.llm.prewarm(logic::system_local(self.lang()));
                live_log::append("local system KV cached");
            } else {
                self.set_phase(Phase::Degraded);
            }
        }
    }

    /// `stop()` (LCE:159-166).
    pub fn stop(&self) {
        {
            let mut s = self.inner.st.lock().unwrap();
            s.running = false;
            s.entries.clear();
            if let Some(c) = s.pass_cancel.take() {
                c.cancel();
            }
        }
        self.inner.llm.request_abort();
        self.inner.llm.unload();
        self.emit(LiveEvent::Entries(vec![]));
        self.set_phase(Phase::Idle);
        live_log::append("stop");
    }

    /// `ingest(text:)` (LCE:169-174) — every live tick with the labeled transcript.
    pub fn ingest(&self, text: &str) {
        {
            let mut s = self.inner.st.lock().unwrap();
            if !s.running {
                return;
            }
            s.latest_text = text.to_string();
        }
        self.maybe_probe_cloud();
        self.maybe_generate();
    }

    fn cloud_now(&self, s: &State) -> bool {
        self.route() != "local" && self.cred().is_some() && s.cloud_failed_at.is_none()
    }

    /// `maybeGenerate()` (LCE:176-220).
    fn maybe_generate(&self) {
        let (tail, full) = {
            let mut s = self.inner.st.lock().unwrap();
            if !s.running {
                return;
            }
            let count = gcount(&s.latest_text);
            if count < s.last_block_chars {
                s.last_block_chars = count;
            }
            let new_chars = count - s.last_block_chars;
            let need = if s.entries.is_empty() { FIRST_BLOCK_CHARS } else { BLOCK_CHARS };
            if new_chars < need {
                return;
            }
            if s.in_flight && s.last_launch_at.is_some_and(|t| t.elapsed() > Duration::from_secs(45)) {
                oslog(Level::Error, "in-flight pass exceeded 45s — force-releasing");
                self.inner.llm.request_abort();
                s.in_flight = false;
            }
            let since_last = s.last_generated_at.map(|t| t.elapsed().as_secs_f64()).unwrap_or(f64::INFINITY);
            let cloud = self.cloud_now(&s);
            if !logic::should_generate(s.in_flight, new_chars as i64, since_last, hw::thermal_state(), cloud) {
                return;
            }
            s.in_flight = true;
            s.last_launch_at = Some(Instant::now());
            (gsuffix(&s.latest_text, 1600).to_string(), s.latest_text.clone())
        };
        let this = self.clone();
        thread::Builder::new()
            .name("ember-live-pass".into())
            .spawn(move || {
                this.generate(&tail, &full);
                {
                    let mut s = this.inner.st.lock().unwrap();
                    s.in_flight = false;
                    s.last_generated_at = Some(Instant::now());
                }
                this.maybe_generate();
            })
            .expect("spawn live pass");
    }

    /// `generate(tail:full:)` (LCE:222-279).
    fn generate(&self, tail: &str, full: &str) {
        let cred = self.cred();
        let has_key = cred.is_some();
        let route = self.route();
        let (pid, use_cloud) = {
            let mut s = self.inner.st.lock().unwrap();
            s.partial_buffer.clear();
            s.pass_id += 1;
            s.current_pass_entry = None;
            s.pass_base = None;
            s.current_echo_tail = gsuffix(full, 4000).to_string();
            (s.pass_id, route != "local" && has_key && s.cloud_failed_at.is_none())
        };
        let started = Instant::now();
        let mut raw = String::new();
        if use_cloud {
            let system = logic::system(self.lang()).to_string();
            let tail = tail.to_string();
            raw = self.deadlined(move |this, cancel| this.cloud_generate(&system, &tail, pid, &cancel));
            if raw.is_empty() {
                let (reason, toast) = {
                    let mut s = self.inner.st.lock().unwrap();
                    s.cloud_failed_at = Some(Instant::now());
                    let reason = if s.last_cloud_error_text.is_empty() {
                        "timeout (no first token)".to_string()
                    } else {
                        s.last_cloud_error_text.clone()
                    };
                    let toast = !s.cloud_error_toast_shown;
                    s.cloud_error_toast_shown = true;
                    (reason, toast)
                };
                live_log::append(&format!(
                    "cloud FAILED: {reason} — switching to local, probing every {}s",
                    CLOUD_RETRY_COOLDOWN.as_secs()
                ));
                oslog(Level::Error, &format!("cloud pass failed: {reason}"));
                if toast && let Some(c) = &cred {
                    self.emit(LiveEvent::CloudError(c.provider, gprefix(&reason, 160).to_string()));
                }
            }
        }
        if raw.is_empty() {
            let full = full.to_string();
            raw = self.deadlined(move |this, _| this.local_generate(&full, pid));
        }
        if !self.inner.st.lock().unwrap().running {
            return;
        }
        let elapsed = started.elapsed().as_secs();
        let parsed = if raw.is_empty() {
            None
        } else {
            logic::visible_text(&raw)
                .and_then(|v| logic::parse(&v))
                .and_then(logic::reject_foreign_script)
        };
        let Some(parsed) = parsed else {
            let degrade = {
                let mut s = self.inner.st.lock().unwrap();
                s.consecutive_failures += 1;
                live_log::append(&format!(
                    "pass #{pid} EMPTY (fail {}) raw={}ch llmErr={}",
                    s.consecutive_failures,
                    gcount(&raw),
                    self.inner.llm.last_error().unwrap_or_else(|| "-".into())
                ));
                s.entries.is_empty() && s.consecutive_failures >= 3
            };
            if degrade {
                self.set_phase(Phase::Degraded);
            }
            return;
        };
        let echo_tail = self.inner.st.lock().unwrap().current_echo_tail.clone();
        if logic::is_echo(&parsed.topic, &echo_tail) {
            let degrade = {
                let mut s = self.inner.st.lock().unwrap();
                s.consecutive_failures += 1;
                live_log::append(&format!("pass #{pid} ECHO topic={}", gprefix(&parsed.topic, 48)));
                s.entries.is_empty() && s.consecutive_failures >= 3
            };
            if degrade {
                self.set_phase(Phase::Degraded);
            }
            return;
        }
        self.inner.st.lock().unwrap().consecutive_failures = 0;
        self.upsert(parsed, pid);
        let via = if use_cloud && self.inner.st.lock().unwrap().cloud_failed_at.is_none() { "cloud" } else { "local" };
        live_log::append(&format!("pass #{pid} OK {elapsed}s {via} tail={}ch", gcount(tail)));
        oslog(Level::Info, &format!("pass done in {elapsed}s tail={}", gcount(tail)));
    }

    /// `maybeProbeCloud()` (LCE:284-323): 1-token ping raced against 10 s.
    fn maybe_probe_cloud(&self) {
        let (cred, model) = {
            let mut s = self.inner.st.lock().unwrap();
            let Some(failed_at) = s.cloud_failed_at else { return };
            if s.probe_in_flight || failed_at.elapsed() < CLOUD_RETRY_COOLDOWN || self.route() == "local" {
                return;
            }
            let Some(cred) = self.cred() else { return };
            s.probe_in_flight = true;
            let model = s.cached_cloud_model.as_ref().filter(|(p, _)| *p == cred.provider).map(|(_, m)| m.clone());
            (cred, model)
        };
        let this = self.clone();
        thread::spawn(move || {
            let (tx, rx) = mpsc::channel::<bool>();
            let cloud = this.inner.cloud.clone();
            let cancel = CancelToken::new();
            let c2 = cancel.clone();
            thread::spawn(move || {
                let ok = match model {
                    None => false,
                    Some(m) => matches!(
                        cloud.chat(&cred, &m, "ping", "ping", 1, Some(Duration::from_secs(8)), &c2),
                        Ok(_) | Err(ClientError::OutputTokenLimit)
                    ),
                };
                let _ = tx.send(ok);
            });
            let first = rx.recv_timeout(Duration::from_secs(10));
            // group.cancelAll() + the group awaiting its children.
            cancel.cancel();
            let ok = match first {
                Ok(ok) => ok,
                Err(_) => {
                    let _ = rx.recv();
                    false
                }
            };
            let mut s = this.inner.st.lock().unwrap();
            if ok {
                s.cloud_failed_at = None;
                live_log::append("cloud probe OK — cloud restored");
            } else {
                s.cloud_failed_at = Some(Instant::now());
                live_log::append(&format!("cloud probe failed: {}", s.last_cloud_error_text));
            }
            s.probe_in_flight = false;
        });
    }

    /// `upsert(_:)` (LCE:328-361). `pass` is checked under the same lock as the write,
    /// so a late delta of a finished pass can never land in the next one.
    fn upsert(&self, parsed: LiveContext, pass: u64) {
        let snapshot = {
            let mut s = self.inner.st.lock().unwrap();
            if !s.running || s.pass_id != pass {
                return;
            }
            let target = s.current_pass_entry.and_then(|id| s.entries.iter().position(|e| e.id == id));
            if let Some(idx) = target {
                let next = match &s.pass_base {
                    Some(b) => logic::enriched(b, &parsed),
                    None => parsed,
                };
                if s.entries[idx].context == next {
                    return;
                }
                s.entries[idx].context = next;
            } else if let Some(last) = s.entries.last().cloned()
                && last.context.points.len() < 10
                && logic::same_topic(&last.context.topic, &parsed.topic)
            {
                s.pass_base = Some(last.context.clone());
                s.current_pass_entry = Some(last.id);
                s.last_block_chars = gcount(&s.latest_text);
                let next = logic::enriched(&last.context, &parsed);
                let n = s.entries.len();
                if s.entries[n - 1].context != next {
                    s.entries[n - 1].context = next;
                }
            } else {
                s.pass_base = None;
                s.last_block_chars = gcount(&s.latest_text);
                let id = s.next_entry_id;
                s.next_entry_id += 1;
                let at = s.started_at.elapsed().as_secs_f64();
                s.entries.push(LiveContextEntry { id, at, context: parsed });
                if s.entries.len() > MAX_ENTRIES {
                    s.entries.remove(0);
                }
                s.current_pass_entry = Some(id);
            }
            s.phase = Phase::Active;
            s.entries.clone()
        };
        self.emit(LiveEvent::Entries(snapshot));
        self.emit(LiveEvent::Phase(Phase::Active));
    }

    /// `deadlined(_:)` (LCE:375-394): 6 s first-token deadline, 20 s pass deadline;
    /// on timeout the LLM is aborted (and the cloud stream cancelled) and the partial
    /// buffer is the result.
    fn deadlined<F>(&self, op: F) -> String
    where
        F: FnOnce(&LiveContextEngine, CancelToken) -> String + Send + 'static,
    {
        let cancel = CancelToken::new();
        self.inner.st.lock().unwrap().pass_cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel::<String>();
        let this = self.clone();
        let c2 = cancel.clone();
        thread::spawn(move || {
            let _ = tx.send(op(&this, c2));
        });
        let mut first = rx.recv_timeout(FIRST_TOKEN_DEADLINE).ok();
        if first.is_none() && !self.inner.st.lock().unwrap().partial_buffer.is_empty() {
            first = rx.recv_timeout(PASS_DEADLINE - FIRST_TOKEN_DEADLINE).ok();
        }
        cancel.cancel();
        self.inner.llm.request_abort();
        let result = match first {
            Some(r) => r,
            None => {
                let partial = self.inner.st.lock().unwrap().partial_buffer.clone();
                oslog(Level::Error, &format!("pass deadline hit — partial {} chars", gcount(&partial)));
                partial
            }
        };
        // Swift's task group awaits ALL children before returning: the pass (and the
        // aborted MLX generation / cancelled stream, incl. its error text) has ended
        // before the slot is released.
        let _ = rx.recv();
        result
    }

    /// `applyPartial(_:pass:)` (LCE:399-427).
    fn apply_partial(&self, text: &str, pass: u64) {
        let visible = {
            let mut s = self.inner.st.lock().unwrap();
            if !s.running || pass != s.pass_id || gcount(text) <= gcount(&s.partial_buffer) {
                return;
            }
            if s.partial_buffer.is_empty() {
                oslog(Level::Info, "first token");
                live_log::append(&format!("first token (pass #{pass})"));
            }
            s.partial_buffer = text.to_string();
            let now = Instant::now();
            if now.duration_since(s.last_flush) <= Duration::from_millis(250) {
                return;
            }
            s.last_flush = now;
            let Some(v) = logic::visible_text(text) else { return };
            if v.matches('\n').count() < 2 {
                return;
            }
            v
        };
        let echo_tail = self.inner.st.lock().unwrap().current_echo_tail.clone();
        if let Some(parsed) = logic::parse(&visible).and_then(logic::reject_foreign_script)
            && !logic::is_echo(&parsed.topic, &echo_tail)
        {
            self.upsert(parsed, pass);
        }
    }

    /// `cloudGenerate(system:tail:pass:)` (LCE:429-451).
    fn cloud_generate(&self, system: &str, tail: &str, pass: u64, cancel: &CancelToken) -> String {
        let Some(cred) = self.cred() else { return String::new() };
        let result = (|| {
            let cached = self.inner.st.lock().unwrap().cached_cloud_model.clone();
            let model = match cached {
                Some((p, m)) if p == cred.provider => Some(m),
                _ => {
                    let stored = (self.inner.settings.cloud_model)(cred.provider);
                    let m = self.inner.cloud.resolve_model(&cred, stored.as_deref(), true, cancel)?;
                    self.inner.st.lock().unwrap().cached_cloud_model = m.clone().map(|m| (cred.provider, m));
                    m
                }
            };
            let Some(model) = model else { return Ok(String::new()) };
            self.inner.cloud.chat_stream(&cred, &model, system, tail, 144, cancel, &mut |t| self.apply_partial(t, pass))
        })();
        match result {
            Ok(t) => t,
            Err(e) => {
                let reason = e.to_string();
                oslog(Level::Error, &format!("cloud error: {reason}"));
                self.inner.st.lock().unwrap().last_cloud_error_text = reason;
                String::new()
            }
        }
    }

    /// `localGenerate(full:pass:)` (LCE:453-466).
    fn local_generate(&self, full: &str, pass: u64) -> String {
        let llm = &self.inner.llm;
        if !llm.is_ready() {
            let loaded = self.local_repo_id().is_some_and(|repo| llm.load(&repo));
            if !loaded {
                if self.inner.st.lock().unwrap().entries.is_empty() {
                    self.set_phase(Phase::Degraded);
                }
                return String::new();
            }
        }
        let system = logic::system_local(self.lang());
        let this = self.clone();
        let on_text = move |t: &str| this.apply_partial(t, pass);
        let out = llm.generate(system, full, None, Some(&on_text));
        if let Some(stats) = llm.last_pass_stats() {
            live_log::append(&format!("local {stats}"));
        }
        out
    }
}

/// `LiveLog` (LCE:474-495): plain-file diagnostics at `paths::live_log()`, reset per
/// recording, lines `HH:mm:ss.SSS <msg>` (local time).
pub mod live_log {
    use super::*;

    static LOCK: Mutex<()> = Mutex::new(());

    fn stamp() -> String {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
        let secs = now.as_secs() as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r writes into our stack `tm`.
        unsafe { libc::localtime_r(&secs, &mut tm) };
        format!("{:02}:{:02}:{:02}.{:03}", tm.tm_hour, tm.tm_min, tm.tm_sec, now.subsec_millis())
    }

    pub fn reset() {
        let _g = LOCK.lock().unwrap();
        let _ = std::fs::write(paths::live_log(), "");
    }

    pub fn append(s: &str) {
        let _g = LOCK.lock().unwrap();
        let line = format!("{} {s}\n", stamp());
        let url = paths::live_log();
        match std::fs::OpenOptions::new().append(true).open(&url) {
            Ok(mut f) => {
                let _ = f.write_all(line.as_bytes());
            }
            Err(_) => {
                let _ = std::fs::write(&url, line);
            }
        }
    }
}

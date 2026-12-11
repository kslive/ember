# ember-summary — API (T15, owner Summary)

Ports `Services/Summary/{SummaryService,SummaryPrompts,DeepSeekClient,LiveLLM}.swift`,
`Core/Summary/LiveContext.swift`, UI-free part of `App/LiveContextEngine.swift` (+ `LiveLog`).
All handles are `Clone + Send + Sync`. Methods marked **blocking** must run on a worker thread
(Swift awaited them; MLX/HTTP work ran off-main). Callbacks fire on arbitrary threads — hop to
main with `ember_platform::main_thread::run_on_main`.

```rust
use ember_summary::*;

// ---------- SummaryService (SummaryService.swift) ----------
pub enum SummaryStatus { Idle, Loading, Ready, Generating, Error(String) }   // "low-memory", "empty", or error text
pub enum SummaryEvent { Status(SummaryStatus), States(HashMap<String /*catalog id*/, ModelDownloadState>) }
impl SummaryService {
    pub fn new() -> Self;                                  // init → refresh_states()
    pub fn with_client(cloud: CloudClient) -> Self;       // tests: CloudClient::with_base(mock)
    pub fn set_on_change(&self, cb: Option<Arc<dyn Fn(SummaryEvent) + Send + Sync>>);
    pub fn status(&self) -> SummaryStatus;  pub fn states(&self) -> HashMap<String, ModelDownloadState>;
    pub fn is_ready(&self) -> bool;  pub fn is_downloaded(&self, repo_id) -> bool;  pub fn is_downloading(&self) -> bool;
    pub fn refresh_states(&self);
    pub fn start_download(&self, id, repo_id);             // spawns; progress polled every 500 ms, capped 0.99
    pub fn cancel_download(&self, id, repo_id);            // deletes the model dir
    pub fn cancel_all_downloads(&self);  pub fn delete(&self, id, repo_id);
    pub fn unload(&self);                                  // drop container, Idle, mlx clear_cache — call after EVERY summary
    pub fn request_abort(&self);  pub fn abort_requested(&self) -> bool;   // any thread
    pub fn ensure_loaded(&self, repo_id, cancel: &CancelToken);  // blocking: RAM gate → Error("low-memory"), implicit download (stops on cancel), load
    pub fn load_from_dir(&self, dir: &Path, context_tokens: i64) -> Result<(), String>; // lab/bench only
    pub fn summarize(&self, transcript, language_code, system_override: Option<&str>) -> String;  // blocking; "" on failure/abort
    pub fn summarize_cloud(&self, cred: &CloudCredential, model, transcript, language_code, system_override, cancel: &CancelToken) -> Result<String, ClientError>; // blocking; cancel = drainTask.cancel(); transcript capped at cred.provider.max_transcript_chars()
    pub fn cloud(&self) -> &CloudClient;                  // resolve_model before every cloud summary
}
// free fns: service::{is_downloaded, pinned_revision(repo_id) /*catalog revision pin*/, has_enough_ram(min_gb: i64, physical_gb: f64), physical_gb(),
//   prompt_budget_tokens, split_chunks(text, max_chars) , summary_language_code(AppLanguage),
//   run_pipeline(..) (MLX-free pipeline), summary_parameters(max_tokens) /*suppress_cjk: true*/}
// Cancellation: AppModel keeps one `ember_platform::http::CancelToken` per drain task and cancels it
//   where Swift calls drainTask?.cancel() (AppModel.swift:222), together with request_abort().
// App flow (AppModel.makeSummary): SettingsStore::active_cloud_provider(has_key)? → CloudCredential{provider, key, region}
//   → cloud().resolve_model(cred, SettingsStore::cloud_model_id(p), false) → Some(m) → summarize_cloud;
//   Err → toast toast.deepseekFellBack / toast.glmFellBack → local: ensure_loaded → is_ready? → summarize → unload().

// ---------- cloud (DeepSeekClient.swift, generalised in 2.0: DeepSeek + GLM) ----------
pub use ember_core::{CloudProvider /*DeepSeek, Glm*/, CloudRegion /*Global, China (GLM BigModel)*/};
pub enum ClientError { Http(u16, String), EmptyResponse, OutputTokenLimit, IncompleteResponse(String),
                       Transport(String), Decode(String), Cancelled }   // Display provider-neutral ("HTTP 429: <error.message> (code n)"); is_auth() = 401/403
pub struct CloudEndpoints { pub deepseek, pub glm_global, pub glm_china: String }   // Default = production; all(base) = one mock
pub struct CloudCredential { pub provider, pub key, pub region }   // new(p, key) (global); active() / active_with(key_fn) = the summary engine's provider
impl CloudClient {                                         // Default = production endpoints
    pub fn with_base(url) -> Self; pub fn with_endpoints(CloudEndpoints) -> Self;   // tests / bench
    pub fn list_models(&self, cred, cancel) -> Result<Vec<String>, ClientError>;     // GLM: chat models only, preferred order
    pub fn validate_key(&self, provider, key, cancel) -> Result<(CloudRegion, Vec<String>), ClientError>; // "Verify & save"; GLM: Z.ai, then BigModel on 401/403
    pub fn chat(&self, cred, model, system, user, max_tokens: u32 /*Swift default 8000*/, timeout: Option<Duration>, cancel: &CancelToken) -> Result<String, ClientError>;
    pub fn chat_stream(&self, cred, model, system, user, max_tokens, cancel: &CancelToken, on_text: &mut dyn FnMut(&str /*full text*/)) -> Result<String, ClientError>;
    pub fn resolve_model(&self, cred, stored: Option<&str>, prefer_fast: bool, cancel: &CancelToken) -> Result<Option<String>, ClientError>;
}
// GLM payload: models ≥ 5.3 → reasoning_effort "low" (+GLM_STREAM_REASONING_ALLOWANCE on streams), older → thinking disabled;
//   header Accept-Language: en-US,en; stream finish_reason sensitive/network_error/model_context_window_exceeded → IncompleteResponse.
// cloud::{complete_summary, pick_model, is_thinking, is_fast, stream_event, decode_models, decode_chat,
//   glm_chat_models, glm_thinking_mandatory, GLM_PREFERRED, DEEPSEEK_BASE, GLM_GLOBAL_BASE, GLM_CHINA_BASE}

// ---------- prompts (SummaryPrompts.swift; texts generated by gen/gen_prompts.py) ----------
// prompts::{language_name, system, user, user_plain, chunk_system, facts_system}

// ---------- LiveContext / LiveContextLogic (LiveContext.swift) ----------
pub struct LiveContext { pub topic: String, pub points: Vec<String>, pub question: Option<String>, pub answer: Option<String> }
// live_context::{LOCAL_MODEL_ID, ALLOWED_LOCAL_IDS (re-export of ember_core::live_context_ids), live_sampling,
//   pick_local_model, system(AppLanguage), system_local(AppLanguage), visible_text, parse, is_bare_marker,
//   has_placeholder, near_duplicate_points, export_text(&[(f64 secs, LiveContext)], lang), same_topic, enriched,
//   is_echo, should_generate(in_flight, new_chars, since_last_secs, ThermalState, cloud), reject_foreign_script, contains_cjk}

// ---------- LiveLLM (LiveLLM.swift) ----------
impl LiveLLM { pub fn new(); pub fn is_ready(); pub fn last_error() -> Option<String>; pub fn last_pass_stats() -> Option<String>;
    pub fn request_abort(&self); pub fn load(&self, repo_id) -> bool /*blocking*/; pub fn load_dir(&self, dir, repo_id) -> bool;
    pub fn unload(&self); pub fn prewarm(&self, system); pub fn generate(&self, system, transcript, max_tokens: Option<usize>, on_text: Option<&(dyn Fn(&str)+Send+Sync)>) -> String; }
    // every local live pass (and prewarm) bans CJK tokens (GenerateParameters.suppress_cjk = true)

// ---------- LiveContextEngine (LiveContextEngine.swift) ----------
pub enum Phase { Idle, Waiting, Active, Degraded }
pub struct LiveContextEntry { pub id: u64, pub at: f64 /*secs since start*/, pub context: LiveContext }
pub enum LiveEvent { Entries(Vec<LiveContextEntry>), Phase(Phase), CloudError(CloudProvider, String /*≤160, toast "<provider>: <reason>"*/) }
pub struct LiveSettings { route, cloud: Fn() -> Option<CloudCredential> /*active provider*/, cloud_model: Fn(CloudProvider) -> Option<String>, local_model_id, language }
impl LiveContextEngine {
    pub fn new() -> Self;                                  // real settings + secret store
    pub fn with(cloud: CloudClient, settings: LiveSettings) -> Self;   // cached live model is per provider
    pub fn set_on_event(&self, cb: Option<Arc<dyn Fn(LiveEvent) + Send + Sync>>);
    pub fn entries(&self) -> Vec<LiveContextEntry>; pub fn phase(&self) -> Phase; pub fn llm(&self) -> &LiveLLM;
    pub fn local_repo_id(&self) -> Option<String>; pub fn can_serve(&self) -> bool;
    pub fn start(&self);   // blocking (local load + prewarm) — recording start
    pub fn stop(&self);    // non-blocking (safe on main); recording stop, BEFORE the post-meeting summary (unloads LiveLLM)
    pub fn ingest(&self, text: &str);  // every live tick, speaker-labeled transcript; non-blocking
}
pub mod live_log { pub fn reset(); pub fn append(&str); }  // paths::live_log(), "HH:mm:ss.SSS msg"
pub use ember_llm::think_stripper;  // ThinkStripper.strip
```

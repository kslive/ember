//! Cloud summary client. Port of `Services/Summary/Sources/DeepSeekClient.swift`, generalised in
//! 2.0 to every OpenAI-compatible provider of [`CloudProvider`]: DeepSeek (1.7.1 behaviour
//! unchanged) and GLM (Zhipu AI: Z.ai international / BigModel China; API reference
//! <https://docs.z.ai/api-reference/llm/chat-completion>). Blocking — call from worker threads,
//! never the main thread.

use std::time::Duration;

use ember_core::SettingsStore;
use ember_platform::http::{self, CancelToken, Request};
use serde::Deserialize;
use serde_json::json;

pub use ember_core::{CloudProvider, CloudRegion};

/// `DeepSeekClient.ClientError` (+ transport/parse errors Swift surfaced as `Error`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    Http(u16, String),
    EmptyResponse,
    OutputTokenLimit,
    IncompleteResponse(String),
    /// URLSession / transport failure (Swift `URLError.localizedDescription`).
    Transport(String),
    /// JSONDecoder failure (Swift `DecodingError`).
    Decode(String),
    /// `Task.checkCancellation()` / cancelled request.
    Cancelled,
}

impl ClientError {
    /// The provider rejected the key (HTTP 401/403).
    pub fn is_auth(&self) -> bool {
        matches!(self, ClientError::Http(401 | 403, _))
    }
}

/// Provider-neutral text (toasts prefix the provider name). `Http` shows the API's
/// `error.message` when the body has one (OpenAI / DeepSeek / GLM shape), else the raw body.
impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Http(code, body) => {
                let msg = error_message(body).unwrap_or_else(|| body.clone());
                let p: String = msg.chars().take(200).collect();
                write!(f, "HTTP {code}: {p}")
            }
            ClientError::EmptyResponse => write!(f, "empty response"),
            ClientError::OutputTokenLimit => write!(f, "token limit reached before finishing"),
            ClientError::IncompleteResponse(r) => write!(f, "stopped before finishing ({r})"),
            ClientError::Transport(s) | ClientError::Decode(s) => write!(f, "{s}"),
            ClientError::Cancelled => write!(f, "cancelled"),
        }
    }
}
impl std::error::Error for ClientError {}

/// `{"error":{"message":"…"}}` (GLM adds a business `code`) or `{"error":"…"}`.
fn error_message(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let e = v.get("error")?;
    let msg = e.get("message").and_then(|m| m.as_str()).or_else(|| e.as_str())?;
    let code = e.get("code").and_then(|c| c.as_str().map(str::to_string).or_else(|| c.as_i64().map(|n| n.to_string())));
    Some(match code {
        Some(c) => format!("{msg} (code {c})"),
        None => msg.to_string(),
    })
}

/// DS:24. DeepSeek production base URL.
pub const DEEPSEEK_BASE: &str = "https://api.deepseek.com";
/// GLM general (pay-as-you-go) endpoint, international Z.ai accounts.
pub const GLM_GLOBAL_BASE: &str = "https://api.z.ai/api/paas/v4";
/// GLM endpoint of mainland-China BigModel accounts (separate keys).
pub const GLM_CHINA_BASE: &str = "https://open.bigmodel.cn/api/paas/v4";
/// DS:28-30 — session `timeoutIntervalForRequest/Resource = 300`.
pub const SESSION_TIMEOUT: Duration = Duration::from_secs(300);

/// Base URL per provider/region. `Default` = production; tests point them at mock servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudEndpoints {
    pub deepseek: String,
    pub glm_global: String,
    pub glm_china: String,
}

impl Default for CloudEndpoints {
    fn default() -> Self {
        Self { deepseek: DEEPSEEK_BASE.into(), glm_global: GLM_GLOBAL_BASE.into(), glm_china: GLM_CHINA_BASE.into() }
    }
}

impl CloudEndpoints {
    /// Every provider and region at one base (tests / bench mock server).
    pub fn all(base: impl Into<String>) -> Self {
        let b = base.into().trim_end_matches('/').to_string();
        Self { deepseek: b.clone(), glm_global: b.clone(), glm_china: b }
    }

    pub fn base(&self, provider: CloudProvider, region: CloudRegion) -> &str {
        match (provider, region) {
            (CloudProvider::DeepSeek, _) => &self.deepseek,
            (CloudProvider::Glm, CloudRegion::Global) => &self.glm_global,
            (CloudProvider::Glm, CloudRegion::China) => &self.glm_china,
        }
    }
}

/// Which provider, with which key, against which region.
#[derive(Clone, PartialEq, Eq)]
pub struct CloudCredential {
    pub provider: CloudProvider,
    pub key: String,
    pub region: CloudRegion,
}

impl std::fmt::Debug for CloudCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudCredential")
            .field("provider", &self.provider)
            .field("key", &"<redacted>")
            .field("region", &self.region)
            .finish()
    }
}

impl CloudCredential {
    /// A global-region credential (DeepSeek, or GLM on api.z.ai).
    pub fn new(provider: CloudProvider, key: impl Into<String>) -> Self {
        Self { provider, key: key.into(), region: CloudRegion::Global }
    }

    /// The credential of the provider summaries use right now
    /// ([`SettingsStore::active_cloud_provider`]); `None` = local. `key` reads a stored key.
    pub fn active_with(key: impl Fn(CloudProvider) -> Option<String>) -> Option<Self> {
        let provider = SettingsStore::active_cloud_provider(|p| key(p).is_some())?;
        Some(Self { provider, key: key(provider)?, region: SettingsStore::cloud_region_static(provider) })
    }

    /// [`Self::active_with`] on the app's SecretStore.
    pub fn active() -> Option<Self> {
        Self::active_with(ember_store::secret_store::cloud_key)
    }
}

/// The client: stateless apart from the endpoints; the credential is per call.
#[derive(Clone, Debug, Default)]
pub struct CloudClient {
    endpoints: CloudEndpoints,
}

/// `DeepSeekClient.StreamEvent` (+ `Abort` for GLM's abnormal stream ends).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Delta(String),
    Done,
    Ignore,
    /// `finish_reason` = `sensitive` / `network_error` / `model_context_window_exceeded`: GLM
    /// reports mid-stream failures this way instead of an HTTP error.
    Abort(String),
}

#[derive(Deserialize)]
struct ModelsResponse {
    data: Vec<ModelEntry>,
}
#[derive(Deserialize)]
struct ModelEntry {
    id: String,
}
#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}
#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessageBody,
    finish_reason: String,
}
#[derive(Deserialize)]
struct ChatMessageBody {
    content: Option<String>,
}
#[derive(Deserialize)]
struct StreamChunk {
    choices: Vec<StreamChoice>,
}
#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamDelta>,
    #[serde(default)]
    finish_reason: Option<String>,
}
#[derive(Deserialize)]
struct StreamDelta {
    content: Option<String>,
}

/// Swift surfaces `URLError.localizedDescription` — the system text alone, no code.
fn transport(e: http::HttpError) -> ClientError {
    match e {
        http::HttpError::Cancelled => ClientError::Cancelled,
        http::HttpError::Network { message, .. } => ClientError::Transport(message),
        other => ClientError::Transport(other.to_string()),
    }
}

/// `DecodingError.dataCorrupted…localizedDescription` as Swift shows it.
pub const DECODE_ERROR_TEXT: &str = "The data couldn’t be read because it isn’t in the correct format.";

fn decode_err<E>(_: E) -> ClientError {
    ClientError::Decode(DECODE_ERROR_TEXT.to_string())
}

impl CloudClient {
    pub fn with_endpoints(endpoints: CloudEndpoints) -> Self {
        Self { endpoints }
    }

    /// Test / bench seam: every provider and region at `base` (e.g. `http://127.0.0.1:PORT`).
    pub fn with_base(base: impl Into<String>) -> Self {
        Self { endpoints: CloudEndpoints::all(base) }
    }

    pub fn endpoints(&self) -> &CloudEndpoints {
        &self.endpoints
    }

    fn url(&self, cred: &CloudCredential, path: &str) -> String {
        format!("{}/{}", self.endpoints.base(cred.provider, cred.region), path)
    }

    fn headers(cred: &CloudCredential, json_body: bool) -> Vec<(String, String)> {
        let mut h = vec![("Authorization".to_string(), format!("Bearer {}", cred.key))];
        if json_body {
            h.push(("Content-Type".into(), "application/json".into()));
        }
        if cred.provider == CloudProvider::Glm {
            // Error messages in English (the API defaults to Chinese).
            h.push(("Accept-Language".into(), "en-US,en".into()));
        }
        h
    }

    /// `listModels(key:)` (DS:35-41) — also the key-validation call. GLM: chat models only,
    /// in Ember's preference order (see [`glm_chat_models`]).
    pub fn list_models(&self, cred: &CloudCredential, cancel: &CancelToken) -> Result<Vec<String>, ClientError> {
        let resp = http::send_cancellable(
            Request {
                url: self.url(cred, "models"),
                method: "GET".into(),
                headers: Self::headers(cred, false),
                body: None,
                timeout: Some(SESSION_TIMEOUT),
                ephemeral: true,
                ..Default::default()
            },
            cancel,
        )
        .map_err(transport)?;
        check_http(resp.status, &resp.body)?;
        let ids = decode_models(&resp.body)?;
        Ok(match cred.provider {
            CloudProvider::DeepSeek => ids,
            CloudProvider::Glm => glm_chat_models(ids),
        })
    }

    /// "Verify & save": lists the models with `key`. GLM keys belong to one platform, so a key
    /// rejected by Z.ai (401/403) is retried against BigModel China; the region that accepted
    /// it is returned for storage.
    pub fn validate_key(
        &self,
        provider: CloudProvider,
        key: &str,
        cancel: &CancelToken,
    ) -> Result<(CloudRegion, Vec<String>), ClientError> {
        let global = CloudCredential::new(provider, key);
        let first = match self.list_models(&global, cancel) {
            Ok(models) => return Ok((CloudRegion::Global, models)),
            Err(e) => e,
        };
        if provider != CloudProvider::Glm || !first.is_auth() {
            return Err(first);
        }
        let china = CloudCredential { region: CloudRegion::China, ..global };
        match self.list_models(&china, cancel) {
            Ok(models) => Ok((CloudRegion::China, models)),
            Err(e) if e.is_auth() => Err(first),
            Err(e) => Err(e),
        }
    }

    fn payload(
        provider: CloudProvider,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        stream: bool,
    ) -> serde_json::Value {
        let mut v = json!({
            "model": model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ],
            "max_tokens": max_tokens,
            "temperature": 0.6,
            "stream": stream
        });
        match provider {
            CloudProvider::DeepSeek => {
                if stream {
                    // LIVE path only (DS:103-107): v4 models default into thinking mode.
                    v["thinking"] = json!({"type": "disabled"});
                }
            }
            CloudProvider::Glm => {
                if glm_thinking_mandatory(model) {
                    // GLM-5.3+ always think; keep it short. Reasoning tokens count against
                    // max_tokens, so the live path gets a reasoning allowance on top.
                    v["reasoning_effort"] = json!("low");
                    if stream {
                        v["max_tokens"] = json!(max_tokens + GLM_STREAM_REASONING_ALLOWANCE);
                    }
                } else {
                    v["thinking"] = json!({"type": "disabled"});
                }
            }
        }
        v
    }

    /// `chat(key:model:system:user:maxTokens:timeout:)` (DS:47-68). Default max 8000.
    /// `cancel` replaces Swift task cancellation.
    #[allow(clippy::too_many_arguments)] // Swift signature + cancel token
    pub fn chat(
        &self,
        cred: &CloudCredential,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        timeout: Option<Duration>,
        cancel: &CancelToken,
    ) -> Result<String, ClientError> {
        let body = serde_json::to_vec(&Self::payload(cred.provider, model, system, user, max_tokens, false))
            .map_err(decode_err)?;
        let resp = http::send_cancellable(
            Request {
                url: self.url(cred, "chat/completions"),
                method: "POST".into(),
                headers: Self::headers(cred, true),
                body: Some(body),
                timeout: Some(timeout.unwrap_or(SESSION_TIMEOUT)),
                ephemeral: true,
                ..Default::default()
            },
            cancel,
        )
        .map_err(transport)?;
        check_http(resp.status, &resp.body)?;
        decode_chat(&resp.body)
    }

    /// `chatStream` (DS:88-134). `on_text` receives the FULL accumulated text after every
    /// delta. `cancel` replaces Swift task cancellation (the caller's wall-clock deadline).
    #[allow(clippy::too_many_arguments)] // Swift signature + cancel token
    pub fn chat_stream(
        &self,
        cred: &CloudCredential,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        cancel: &CancelToken,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, ClientError> {
        let body = serde_json::to_vec(&Self::payload(cred.provider, model, system, user, max_tokens, true))
            .map_err(decode_err)?;
        let stream = http::stream_lines(
            Request {
                url: self.url(cred, "chat/completions"),
                method: "POST".into(),
                headers: Self::headers(cred, true),
                body: Some(body),
                timeout: Some(SESSION_TIMEOUT),
                ephemeral: true,
                ..Default::default()
            },
            cancel,
        )
        .map_err(transport)?;
        let status = stream.status;
        if !(200..300).contains(&status) {
            let mut body = String::new();
            for line in stream {
                body += &line.map_err(transport)?;
                if body.chars().count() > 300 {
                    break;
                }
            }
            return Err(ClientError::Http(status, body));
        }
        let mut text = String::new();
        for line in stream {
            if cancel.is_cancelled() {
                return Err(ClientError::Cancelled);
            }
            let line = line.map_err(transport)?;
            match stream_event(&line) {
                StreamEvent::Delta(piece) => {
                    text += &piece;
                    on_text(&text);
                }
                StreamEvent::Done => break,
                StreamEvent::Ignore => continue,
                StreamEvent::Abort(reason) => return Err(ClientError::IncompleteResponse(reason)),
            }
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(ClientError::EmptyResponse);
        }
        Ok(trimmed.to_string())
    }

    /// `resolveModel(key:stored:preferFast:)` (DS:160-162).
    pub fn resolve_model(
        &self,
        cred: &CloudCredential,
        stored: Option<&str>,
        prefer_fast: bool,
        cancel: &CancelToken,
    ) -> Result<Option<String>, ClientError> {
        Ok(pick_model(&self.list_models(cred, cancel)?, stored, prefer_fast))
    }
}

/// Extra `max_tokens` a streamed (live) GLM request gets for its mandatory reasoning.
pub const GLM_STREAM_REASONING_ALLOWANCE: u32 = 1024;

/// GLM ids in Ember's preference order: cheap + 1M-context Flash first (≈$0.15/M input — a
/// one-hour meeting costs well under a cent), then the flagships, then older generations.
pub const GLM_PREFERRED: [&str; 10] = [
    "glm-5.3-flash",
    "glm-5.3-flashx",
    "glm-5.4",
    "glm-5.3",
    "glm-5.2",
    "glm-5.1",
    "glm-5",
    "glm-5-turbo",
    "glm-4.7",
    "glm-4.6",
];

/// `glm-<major>[.<minor>]…` → (major, minor).
fn glm_version(id: &str) -> Option<(u32, u32)> {
    let rest = id.to_ascii_lowercase();
    let rest = rest.strip_prefix("glm-")?;
    let ver: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut it = ver.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

/// GLM-5.3 and newer cannot turn thinking off (only `reasoning_effort`); older models can.
pub fn glm_thinking_mandatory(model: &str) -> bool {
    glm_version(model).is_some_and(|v| v >= (5, 3))
}

/// `GET /models` of GLM → text chat models only (no vision `…v`, OCR, image, audio,
/// embedding or the legal-domain variant), preferred ones first, the rest in API order.
pub fn glm_chat_models(ids: Vec<String>) -> Vec<String> {
    const SKIP: [&str; 9] = ["ocr", "image", "asr", "tts", "embedding", "rerank", "legal", "cogview", "cogvideo"];
    let mut out: Vec<String> = ids
        .into_iter()
        .filter(|id| {
            let l = id.to_ascii_lowercase();
            let Some(rest) = l.strip_prefix("glm-") else { return false };
            let family = rest.split('-').next().unwrap_or("");
            !family.ends_with('v') && !SKIP.iter().any(|s| l.contains(s))
        })
        .collect();
    let rank = |id: &str| GLM_PREFERRED.iter().position(|p| p.eq_ignore_ascii_case(id)).unwrap_or(GLM_PREFERRED.len());
    out.sort_by_key(|id| rank(id));
    out
}

/// `completeSummary(using:)` (DS:72-79): 16 384, then once 65 536 on `.outputTokenLimit`.
pub fn complete_summary(
    is_cancelled: &dyn Fn() -> bool,
    complete: &mut dyn FnMut(u32) -> Result<String, ClientError>,
) -> Result<String, ClientError> {
    match complete(16_384) {
        Err(ClientError::OutputTokenLimit) => {
            if is_cancelled() {
                return Err(ClientError::Cancelled);
            }
            complete(65_536)
        }
        other => other,
    }
}

/// `finish_reason`s GLM uses for a failed stream (the text so far is not a valid answer).
const STREAM_ABORT_REASONS: [&str; 3] = ["sensitive", "network_error", "model_context_window_exceeded"];

/// `streamEvent(_:)` (DS:144-154) + [`StreamEvent::Abort`].
pub fn stream_event(line: &str) -> StreamEvent {
    let t = line.trim_matches(|c: char| c == ' ' || c == '\t');
    let Some(rest) = t.strip_prefix("data:") else { return StreamEvent::Ignore };
    let payload = rest.trim_matches(|c: char| c == ' ' || c == '\t');
    if payload == "[DONE]" {
        return StreamEvent::Done;
    }
    match serde_json::from_str::<StreamChunk>(payload) {
        Ok(chunk) => {
            let Some(choice) = chunk.choices.into_iter().next() else { return StreamEvent::Ignore };
            if let Some(r) = choice.finish_reason.filter(|r| STREAM_ABORT_REASONS.contains(&r.as_str())) {
                return StreamEvent::Abort(r);
            }
            match choice.delta.and_then(|d| d.content) {
                Some(p) if !p.is_empty() => StreamEvent::Delta(p),
                _ => StreamEvent::Ignore,
            }
        }
        Err(_) => StreamEvent::Ignore,
    }
}

/// Swift `localizedCaseInsensitiveContains`.
fn ci_contains(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(&needle.to_lowercase())
}

/// `isThinking` (DS:175-177).
pub fn is_thinking(id: &str) -> bool {
    ci_contains(id, "reasoner") || ci_contains(id, "think")
}

/// `isFast` (DS:179-181).
pub fn is_fast(id: &str) -> bool {
    ci_contains(id, "flash") || ci_contains(id, "lite")
}

/// `pickModel(from:stored:preferFast:)` (DS:165-173).
pub fn pick_model(models: &[String], stored: Option<&str>, prefer_fast: bool) -> Option<String> {
    let listed = |s: &str| models.iter().any(|m| m == s);
    if prefer_fast {
        if let Some(s) = stored
            && listed(s)
            && !is_thinking(s)
            && is_fast(s)
        {
            return Some(s.to_string());
        }
        if let Some(f) = models.iter().find(|m| is_fast(m) && !is_thinking(m)) {
            return Some(f.clone());
        }
        return models.iter().find(|m| !is_thinking(m)).or(models.first()).cloned();
    }
    if let Some(s) = stored
        && listed(s)
    {
        return Some(s.to_string());
    }
    models.iter().find(|m| !is_thinking(m)).or(models.first()).cloned()
}

/// `checkHTTP` (DS:183-188).
fn check_http(status: u16, body: &[u8]) -> Result<(), ClientError> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(ClientError::Http(status, String::from_utf8(body.to_vec()).unwrap_or_default()))
    }
}

/// `decodeModels` (DS:191-193).
pub fn decode_models(data: &[u8]) -> Result<Vec<String>, ClientError> {
    serde_json::from_slice::<ModelsResponse>(data)
        .map(|r| r.data.into_iter().map(|m| m.id).collect())
        .map_err(decode_err)
}

/// `decodeChat` (DS:195-206).
pub fn decode_chat(data: &[u8]) -> Result<String, ClientError> {
    let resp: ChatResponse = serde_json::from_slice(data).map_err(decode_err)?;
    let Some(choice) = resp.choices.into_iter().next() else { return Err(ClientError::EmptyResponse) };
    match choice.finish_reason.as_str() {
        "stop" => {}
        "length" => return Err(ClientError::OutputTokenLimit),
        other => return Err(ClientError::IncompleteResponse(other.to_string())),
    }
    let text = choice.message.content.unwrap_or_default().trim().to_string();
    if text.is_empty() {
        return Err(ClientError::EmptyResponse);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    //! Port of native/Tests/DeepSeekClientTests.swift (decoding/selection parts; the
    //! SecretStore round-trip + keychain migration tests belong to ember-store) + GLM rules.
    use super::*;

    #[test]
    fn decode_models_list() {
        let json = br#"{"object":"list","data":[{"id":"deepseek-v4-flash","object":"model","owned_by":"deepseek"},
                                 {"id":"deepseek-v4-pro","object":"model","owned_by":"deepseek"}]}"#;
        assert_eq!(decode_models(json).unwrap(), vec!["deepseek-v4-flash", "deepseek-v4-pro"]);
    }

    #[test]
    fn decode_chat_content() {
        let json = r#"{"id":"x","choices":[{"index":0,"message":{"role":"assistant","content":"  # Тема\n\nТекст саммари.  "},
        "finish_reason":"stop"}],"usage":{"total_tokens":10}}"#;
        assert_eq!(decode_chat(json.as_bytes()).unwrap(), "# Тема\n\nТекст саммари.");
    }

    #[test]
    fn decode_chat_empty_content_throws() {
        let json = br#"{"choices":[{"message":{"role":"assistant","content":"   "},"finish_reason":"stop"}]}"#;
        assert_eq!(decode_chat(json), Err(ClientError::EmptyResponse));
        assert!(decode_chat(br#"{"choices":[]}"#).is_err());
    }

    #[test]
    fn decode_chat_rejects_truncated_content() {
        let partial = br#"{"choices":[{"message":{"content":"The next step is to"},"finish_reason":"length"}]}"#;
        let reasoning = br#"{"choices":[{"message":{"content":null,"reasoning_content":"Processing"},"finish_reason":"length"}]}"#;
        for j in [&partial[..], &reasoning[..]] {
            assert_eq!(decode_chat(j), Err(ClientError::OutputTokenLimit));
        }
    }

    #[test]
    fn decode_chat_rejects_other_incomplete_responses() {
        let filtered = br#"{"choices":[{"message":{"content":"Some text"},"finish_reason":"content_filter"}]}"#;
        assert_eq!(decode_chat(filtered), Err(ClientError::IncompleteResponse("content_filter".into())));
        let glm = br#"{"choices":[{"message":{"content":"Some text"},"finish_reason":"sensitive"}]}"#;
        assert_eq!(decode_chat(glm), Err(ClientError::IncompleteResponse("sensitive".into())));
        assert!(decode_chat(br#"{"choices":[{"message":{"content":"Some text"}}]}"#).is_err());
    }

    #[test]
    fn complete_summary_retries_with_larger_budget() {
        let mut budgets = vec![];
        let md = complete_summary(&|| false, &mut |b| {
            budgets.push(b);
            let r = if budgets.len() == 1 {
                r#"{"choices":[{"message":{"content":"The next step is to"},"finish_reason":"length"}]}"#
            } else {
                r#"{"choices":[{"message":{"content":"The next step is to review the draft."},"finish_reason":"stop"}]}"#
            };
            decode_chat(r.as_bytes())
        })
        .unwrap();
        assert_eq!(budgets, vec![16_384, 65_536]);
        assert_eq!(md, "The next step is to review the draft.");
    }

    #[test]
    fn complete_summary_stops_after_second_token_limit() {
        let mut attempts = 0;
        let r = complete_summary(&|| false, &mut |_| {
            attempts += 1;
            Err(ClientError::OutputTokenLimit)
        });
        assert_eq!(r, Err(ClientError::OutputTokenLimit));
        assert_eq!(attempts, 2);
    }

    #[test]
    fn complete_summary_does_not_retry_other_failures() {
        let mut attempts = 0;
        let f = ClientError::IncompleteResponse("aborted".into());
        let r = complete_summary(&|| false, &mut |_| {
            attempts += 1;
            Err(f.clone())
        });
        assert_eq!(r, Err(f));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn decode_models_garbage_throws() {
        assert!(decode_models(b"not json").is_err());
    }

    #[test]
    fn stream_event_parsing() {
        assert_eq!(stream_event(r#"data: {"choices":[{"delta":{"content":"Хей"}}]}"#), StreamEvent::Delta("Хей".into()));
        assert_eq!(stream_event("data: [DONE]"), StreamEvent::Done);
        assert_eq!(stream_event(": keep-alive"), StreamEvent::Ignore);
        assert_eq!(stream_event(""), StreamEvent::Ignore);
        assert_eq!(stream_event("event: message"), StreamEvent::Ignore);
        assert_eq!(stream_event(r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#), StreamEvent::Ignore);
        assert_eq!(stream_event("data: not-json"), StreamEvent::Ignore);
        // GLM: reasoning deltas are not answer text; a normal last chunk is not an abort.
        assert_eq!(stream_event(r#"data: {"choices":[{"delta":{"reasoning_content":"hm"}}]}"#), StreamEvent::Ignore);
        assert_eq!(
            stream_event(r#"data: {"choices":[{"index":0,"finish_reason":"stop","delta":{"role":"assistant","content":""}}],"usage":{"prompt_tokens":8}}"#),
            StreamEvent::Ignore
        );
        assert_eq!(
            stream_event(r#"data: {"choices":[{"index":0,"finish_reason":"network_error","delta":{"content":"x"}}]}"#),
            StreamEvent::Abort("network_error".into())
        );
    }

    #[test]
    fn pick_model_cases() {
        let m: Vec<String> = ["deepseek-v4-flash", "deepseek-v4-pro", "deepseek-v4-flash-thinking"]
            .map(String::from)
            .to_vec();
        assert_eq!(pick_model(&m, Some("deepseek-v4-pro"), false).as_deref(), Some("deepseek-v4-pro"));
        assert_eq!(pick_model(&m, Some("deepseek-chat"), false).as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(pick_model(&m, Some("deepseek-v4-pro"), true).as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(pick_model(&m, None, true).as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(pick_model(&["deepseek-reasoner".into()], None, true).as_deref(), Some("deepseek-reasoner"));
        assert_eq!(pick_model(&[], Some("x"), false), None);
    }

    #[test]
    fn error_descriptions() {
        assert_eq!(ClientError::Http(401, "x".repeat(300)).to_string(), format!("HTTP 401: {}", "x".repeat(200)));
        assert_eq!(ClientError::IncompleteResponse("r".into()).to_string(), "stopped before finishing (r)");
        let glm = r#"{"error":{"code":"1113","message":"Insufficient balance or no resource package. Please recharge."}}"#;
        assert_eq!(
            ClientError::Http(429, glm.into()).to_string(),
            "HTTP 429: Insufficient balance or no resource package. Please recharge. (code 1113)"
        );
        assert_eq!(ClientError::Http(401, r#"{"error":"bad key"}"#.into()).to_string(), "HTTP 401: bad key");
        assert!(ClientError::Http(401, String::new()).is_auth());
        assert!(ClientError::Http(403, String::new()).is_auth());
        assert!(!ClientError::Http(429, String::new()).is_auth());
        assert!(!ClientError::Transport("offline".into()).is_auth());
    }

    /// The 13 ids Z.ai's `GET /models` returned on 2026-11-25 (OmniRoute issue #21219) + noise.
    #[test]
    fn glm_models_filtered_and_ordered() {
        let api: Vec<String> = [
            "glm-4.5", "glm-4.5-air", "glm-4.6", "glm-4.7", "glm-5", "glm-5-turbo", "glm-5.1", "glm-5.2", "glm-5.3",
            "glm-5.3-flash", "glm-5.3-flashx", "glm-5.3-flashx-legal", "glm-5.4", "glm-4.6v", "glm-5v-turbo",
            "glm-ocr", "glm-image", "glm-asr-2512", "cogview-4", "embedding-3",
        ]
        .map(String::from)
        .to_vec();
        let got = glm_chat_models(api);
        assert_eq!(
            got,
            [
                "glm-5.3-flash", "glm-5.3-flashx", "glm-5.4", "glm-5.3", "glm-5.2", "glm-5.1", "glm-5", "glm-5-turbo",
                "glm-4.7", "glm-4.6", "glm-4.5", "glm-4.5-air",
            ]
        );
        // Default (no stored choice) = cheap Flash, both for summaries and the live overlay.
        assert_eq!(pick_model(&got, None, false).as_deref(), Some("glm-5.3-flash"));
        assert_eq!(pick_model(&got, None, true).as_deref(), Some("glm-5.3-flash"));
        assert_eq!(pick_model(&got, Some("glm-5.4"), false).as_deref(), Some("glm-5.4"));
    }

    #[test]
    fn glm_thinking_rules() {
        for m in ["glm-5.3-flash", "glm-5.3", "glm-5.4", "GLM-5.3-FlashX", "glm-6"] {
            assert!(glm_thinking_mandatory(m), "{m}");
        }
        for m in ["glm-5.2", "glm-5", "glm-5-turbo", "glm-4.7", "glm-4.5-air", "deepseek-chat", "glm-x"] {
            assert!(!glm_thinking_mandatory(m), "{m}");
        }
        let p = CloudClient::payload(CloudProvider::Glm, "glm-5.3-flash", "s", "u", 144, true);
        assert_eq!(p["reasoning_effort"], "low");
        assert_eq!(p["max_tokens"], 144 + GLM_STREAM_REASONING_ALLOWANCE);
        assert!(p.get("thinking").is_none());
        let p = CloudClient::payload(CloudProvider::Glm, "glm-5.3-flash", "s", "u", 16_384, false);
        assert_eq!(p["max_tokens"], 16_384);
        let p = CloudClient::payload(CloudProvider::Glm, "glm-4.7", "s", "u", 16_384, false);
        assert_eq!(p["thinking"], json!({"type": "disabled"}));
        assert!(p.get("reasoning_effort").is_none());
        // DeepSeek payloads are unchanged from 1.7.1.
        let p = CloudClient::payload(CloudProvider::DeepSeek, "deepseek-chat", "s", "u", 8000, false);
        assert!(p.get("thinking").is_none() && p.get("reasoning_effort").is_none());
    }

    #[test]
    fn credential_debug_redacts_key() {
        let c = CloudCredential::new(CloudProvider::Glm, "secret.key");
        assert!(!format!("{c:?}").contains("secret"));
    }
}

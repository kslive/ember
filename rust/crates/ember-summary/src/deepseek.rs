//! Port of `Services/Summary/Sources/DeepSeekClient.swift` — minimal OpenAI-compatible
//! DeepSeek client. Blocking (call from worker threads, never the main thread).

use std::time::Duration;

use ember_platform::http::{self, CancelToken, Request};
use serde::Deserialize;
use serde_json::json;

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

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Http(code, body) => {
                let p: String = body.chars().take(200).collect();
                write!(f, "DeepSeek HTTP {code}: {p}")
            }
            ClientError::EmptyResponse => write!(f, "DeepSeek returned an empty response"),
            ClientError::OutputTokenLimit => write!(f, "DeepSeek reached its token limit before finishing"),
            ClientError::IncompleteResponse(r) => write!(f, "DeepSeek stopped before finishing ({r})"),
            ClientError::Transport(s) | ClientError::Decode(s) => write!(f, "{s}"),
            ClientError::Cancelled => write!(f, "cancelled"),
        }
    }
}
impl std::error::Error for ClientError {}

/// DS:24. Production base URL.
pub const BASE: &str = "https://api.deepseek.com";
/// DS:28-30 — session `timeoutIntervalForRequest/Resource = 300`.
pub const SESSION_TIMEOUT: Duration = Duration::from_secs(300);

/// The client. Swift is a static enum on a fixed base; the base is a field here only so
/// tests can point it at a local mock server. `DeepSeekClient::default()` == Swift.
#[derive(Clone, Debug)]
pub struct DeepSeekClient {
    base: String,
}

impl Default for DeepSeekClient {
    fn default() -> Self {
        Self { base: BASE.to_string() }
    }
}

/// `DeepSeekClient.StreamEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Delta(String),
    Done,
    Ignore,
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
    delta: StreamDelta,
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

impl DeepSeekClient {
    /// Test seam: a client against another base URL (e.g. `http://127.0.0.1:PORT`).
    pub fn with_base(base: impl Into<String>) -> Self {
        Self { base: base.into().trim_end_matches('/').to_string() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base, path)
    }

    /// `listModels(key:)` (DS:35-41) — also the key-validation call.
    pub fn list_models(&self, key: &str, cancel: &CancelToken) -> Result<Vec<String>, ClientError> {
        let resp = http::send_cancellable(Request {
            url: self.url("models"),
            method: "GET".into(),
            headers: vec![("Authorization".into(), format!("Bearer {key}"))],
            body: None,
            timeout: Some(SESSION_TIMEOUT),
            ephemeral: true,
            ..Default::default()
        }, cancel)
        .map_err(transport)?;
        check_http(resp.status, &resp.body)?;
        decode_models(&resp.body)
    }

    fn payload(model: &str, system: &str, user: &str, max_tokens: u32, stream: bool) -> serde_json::Value {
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
        if stream {
            // LIVE path only (DS:103-107): v4 models default into thinking mode.
            v["thinking"] = json!({"type": "disabled"});
        }
        v
    }

    /// `chat(key:model:system:user:maxTokens:timeout:)` (DS:47-68). Default max 8000.
    /// `cancel` replaces Swift task cancellation.
    #[allow(clippy::too_many_arguments)] // Swift signature + cancel token
    pub fn chat(
        &self,
        key: &str,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        timeout: Option<Duration>,
        cancel: &CancelToken,
    ) -> Result<String, ClientError> {
        let body = serde_json::to_vec(&Self::payload(model, system, user, max_tokens, false)).map_err(decode_err)?;
        let resp = http::send_cancellable(Request {
            url: self.url("chat/completions"),
            method: "POST".into(),
            headers: vec![
                ("Authorization".into(), format!("Bearer {key}")),
                ("Content-Type".into(), "application/json".into()),
            ],
            body: Some(body),
            timeout: Some(timeout.unwrap_or(SESSION_TIMEOUT)),
            ephemeral: true,
            ..Default::default()
        }, cancel)
        .map_err(transport)?;
        check_http(resp.status, &resp.body)?;
        decode_chat(&resp.body)
    }

    /// `chatStream` (DS:88-134). `on_text` receives the FULL accumulated text after every
    /// delta. `cancel` replaces Swift task cancellation (the caller's wall-clock deadline).
    #[allow(clippy::too_many_arguments)] // Swift signature + cancel token
    pub fn chat_stream(
        &self,
        key: &str,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        cancel: &CancelToken,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, ClientError> {
        let body = serde_json::to_vec(&Self::payload(model, system, user, max_tokens, true))
            .map_err(decode_err)?;
        let stream = http::stream_lines(
            Request {
                url: self.url("chat/completions"),
                method: "POST".into(),
                headers: vec![
                    ("Authorization".into(), format!("Bearer {key}")),
                    ("Content-Type".into(), "application/json".into()),
                ],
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
        key: &str,
        stored: Option<&str>,
        prefer_fast: bool,
        cancel: &CancelToken,
    ) -> Result<Option<String>, ClientError> {
        Ok(pick_model(&self.list_models(key, cancel)?, stored, prefer_fast))
    }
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

/// `streamEvent(_:)` (DS:144-154).
pub fn stream_event(line: &str) -> StreamEvent {
    let t = line.trim_matches(|c: char| c == ' ' || c == '\t');
    let Some(rest) = t.strip_prefix("data:") else { return StreamEvent::Ignore };
    let payload = rest.trim_matches(|c: char| c == ' ' || c == '\t');
    if payload == "[DONE]" {
        return StreamEvent::Done;
    }
    match serde_json::from_str::<StreamChunk>(payload) {
        Ok(chunk) => match chunk.choices.into_iter().next().and_then(|c| c.delta.content) {
            Some(p) if !p.is_empty() => StreamEvent::Delta(p),
            _ => StreamEvent::Ignore,
        },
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
    //! SecretStore round-trip + keychain migration tests belong to ember-store).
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
        assert_eq!(ClientError::Http(401, "x".repeat(300)).to_string(), format!("DeepSeek HTTP 401: {}", "x".repeat(200)));
        assert_eq!(ClientError::IncompleteResponse("r".into()).to_string(), "DeepSeek stopped before finishing (r)");
    }
}

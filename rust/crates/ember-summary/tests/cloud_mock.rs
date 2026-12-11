//! Cloud client (DeepSeek + GLM) against LOCAL mock HTTP servers (never the real APIs/keys).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use ember_platform::http::CancelToken;
use ember_summary::{ClientError, CloudClient, CloudCredential, CloudEndpoints, CloudProvider, CloudRegion, SummaryService};

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

/// Serves `responses` in order (one per connection): (status, content-type, body).
fn serve(responses: Vec<(u16, &'static str, String)>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(vec![]));
    let s2 = seen.clone();
    thread::spawn(move || {
        for (status, ctype, body) in responses {
            let (mut sock, _) = l.accept().unwrap();
            let mut r = BufReader::new(sock.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let mut parts = line.split_whitespace();
            let method = parts.next().unwrap().to_string();
            let path = parts.next().unwrap().to_string();
            let mut headers = vec![];
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap();
                if k.eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse().unwrap();
                }
                headers.push((k.to_lowercase(), v.trim().to_string()));
            }
            let mut b = vec![0; len];
            r.read_exact(&mut b).unwrap();
            s2.lock().unwrap().push(Seen { method, path, headers, body: String::from_utf8(b).unwrap() });
            let resp = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).unwrap();
        }
    });
    (base, seen)
}

fn hdr<'a>(s: &'a Seen, k: &str) -> Option<&'a str> {
    s.headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

fn ds(key: &str) -> CloudCredential {
    CloudCredential::new(CloudProvider::DeepSeek, key)
}

fn glm(key: &str) -> CloudCredential {
    CloudCredential::new(CloudProvider::Glm, key)
}

fn json(s: &Seen) -> serde_json::Value {
    serde_json::from_str(&s.body).unwrap()
}

/// A local port nothing listens on (bound, then released).
fn dead_base() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    drop(l);
    base
}

// ---------- DeepSeek (1.7.1 behaviour, unchanged) ----------

#[test]
fn list_models_sends_bearer_and_parses() {
    let (base, seen) = serve(vec![(200, "application/json", r#"{"data":[{"id":"m-flash"},{"id":"m-pro"}]}"#.into())]);
    let c = CloudClient::with_base(base);
    assert_eq!(c.list_models(&ds("sk-test"), &CancelToken::new()).unwrap(), vec!["m-flash", "m-pro"]);
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!((s.method.as_str(), s.path.as_str()), ("GET", "/models"));
    assert_eq!(hdr(&s, "authorization"), Some("Bearer sk-test"));
}

#[test]
fn http_error_carries_status_and_body() {
    let (base, _) = serve(vec![(401, "application/json", r#"{"error":"bad key"}"#.into())]);
    let e = CloudClient::with_base(base).list_models(&ds("k"), &CancelToken::new()).unwrap_err();
    assert_eq!(e, ClientError::Http(401, r#"{"error":"bad key"}"#.into()));
    assert_eq!(e.to_string(), "HTTP 401: bad key");
    assert!(e.is_auth());
}

#[test]
fn chat_payload_matches_swift() {
    let (base, seen) = serve(vec![(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":" ok "},"finish_reason":"stop"}]}"#.into(),
    )]);
    let out = CloudClient::with_base(base).chat(&ds("k"), "m", "sys", "usr", 8000, None, &CancelToken::new()).unwrap();
    assert_eq!(out, "ok");
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!((s.method.as_str(), s.path.as_str()), ("POST", "/chat/completions"));
    assert_eq!(hdr(&s, "content-type"), Some("application/json"));
    assert_eq!(
        json(&s),
        serde_json::json!({"model":"m","messages":[{"role":"system","content":"sys"},{"role":"user","content":"usr"}],
                            "max_tokens":8000,"temperature":0.6,"stream":false})
    );
}

#[test]
fn stream_accumulates_and_disables_thinking() {
    let sse = "event: message\n: keep-alive\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Тема\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"\\n- пункт \"}}]}\n\ndata: [DONE]\n\n";
    let (base, seen) = serve(vec![(200, "text/event-stream", sse.into())]);
    let mut got = vec![];
    let out = CloudClient::with_base(base)
        .chat_stream(&ds("k"), "m", "s", "u", 144, &CancelToken::new(), &mut |t| got.push(t.to_string()))
        .unwrap();
    assert_eq!(out, "Тема\n- пункт");
    assert_eq!(got, vec!["Тема".to_string(), "Тема\n- пункт ".to_string()]);
    let v = json(&seen.lock().unwrap()[0]);
    assert_eq!(v["stream"], true);
    assert_eq!(v["thinking"], serde_json::json!({"type":"disabled"}));
    assert_eq!(v["max_tokens"], 144);
}

#[test]
fn stream_empty_is_error() {
    let (base, _) = serve(vec![(200, "text/event-stream", ": keep-alive\n\ndata: [DONE]\n\n".into())]);
    let e = CloudClient::with_base(base).chat_stream(&ds("k"), "m", "s", "u", 144, &CancelToken::new(), &mut |_| {});
    assert_eq!(e, Err(ClientError::EmptyResponse));
}

#[test]
fn resolve_model_prefers_fast_for_live() {
    let body = r#"{"data":[{"id":"deepseek-v4-pro"},{"id":"deepseek-v4-flash"}]}"#;
    let (base, _) = serve(vec![(200, "application/json", body.into()), (200, "application/json", body.into())]);
    let c = CloudClient::with_base(base);
    assert_eq!(c.resolve_model(&ds("k"), Some("deepseek-chat"), true, &CancelToken::new()).unwrap().as_deref(), Some("deepseek-v4-flash"));
    assert_eq!(c.resolve_model(&ds("k"), Some("deepseek-v4-pro"), false, &CancelToken::new()).unwrap().as_deref(), Some("deepseek-v4-pro"));
}

#[test]
fn summarize_cloud_retries_on_length_with_65536() {
    let (base, seen) = serve(vec![
        (200, "application/json", r#"{"choices":[{"message":{"content":"part"},"finish_reason":"length"}]}"#.into()),
        (
            200,
            "application/json",
            r#"{"choices":[{"message":{"content":"<think>x</think># Бюджет квартала\n\n> [!tip] Итог.\n\n## Детали\n\nТекст."},"finish_reason":"stop"}]}"#
                .into(),
        ),
    ]);
    let svc = SummaryService::with_client(CloudClient::with_base(base));
    let md = svc.summarize_cloud(&ds("k"), "m", "Я: бюджет 10 процентов", "ru", None, &CancelToken::new()).unwrap();
    assert!(md.starts_with("# Бюджет квартала"));
    assert!(!md.contains("think"));
    let seen = seen.lock().unwrap();
    let budgets: Vec<i64> = seen.iter().map(|s| json(s)["max_tokens"].as_i64().unwrap()).collect();
    assert_eq!(budgets, vec![16384, 65536]);
    let user = json(&seen[0])["messages"][1]["content"].as_str().unwrap().to_string();
    assert!(user.starts_with("Транскрипт встречи:\n\nЯ: бюджет 10 процентов"));
    assert!(!user.contains("/no_think"));
    assert_eq!(svc.status(), ember_summary::SummaryStatus::Idle);
}

#[test]
fn cancelled_cloud_summary_stops_without_retry() {
    let (base, seen) = serve(vec![(200, "application/json", r#"{"choices":[{"message":{"content":"x"},"finish_reason":"length"}]}"#.into())]);
    let svc = SummaryService::with_client(CloudClient::with_base(base));
    let cancel = CancelToken::new();
    cancel.cancel();
    let r = svc.summarize_cloud(&ds("k"), "m", "Я: текст", "ru", None, &cancel);
    assert_eq!(r, Err(ClientError::Cancelled));
    assert!(seen.lock().unwrap().len() <= 1);
}

#[test]
fn decode_failure_uses_swift_text() {
    let (base, _) = serve(vec![(200, "application/json", "not json".into())]);
    let e = CloudClient::with_base(base).list_models(&ds("k"), &CancelToken::new()).unwrap_err();
    assert_eq!(e.to_string(), "The data couldn’t be read because it isn’t in the correct format.");
}

/// DeepSeek has one region: a rejected key is not retried anywhere else.
#[test]
fn deepseek_validate_key_has_no_region_fallback() {
    let (base, seen) = serve(vec![(401, "application/json", r#"{"error":{"message":"Authentication Fails"}}"#.into())]);
    let e = CloudClient::with_base(base).validate_key(CloudProvider::DeepSeek, "sk-bad", &CancelToken::new()).unwrap_err();
    assert!(e.is_auth());
    assert_eq!(seen.lock().unwrap().len(), 1);
}

// ---------- GLM ----------

/// Z.ai `GET /models` (OpenAI list shape): chat models only, Ember's order, English errors.
#[test]
fn glm_list_models_filters_orders_and_asks_english() {
    let body = r#"{"object":"list","data":[{"id":"glm-4.5","object":"model","owned_by":"z-ai"},{"id":"glm-5.4","object":"model"},
        {"id":"glm-5.3-flash","object":"model"},{"id":"glm-4.6v","object":"model"},{"id":"glm-ocr","object":"model"}]}"#;
    let (base, seen) = serve(vec![(200, "application/json", body.into())]);
    let models = CloudClient::with_base(base).list_models(&glm("id.secret"), &CancelToken::new()).unwrap();
    assert_eq!(models, vec!["glm-5.3-flash", "glm-5.4", "glm-4.5"]);
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!((s.method.as_str(), s.path.as_str()), ("GET", "/models"));
    assert_eq!(hdr(&s, "authorization"), Some("Bearer id.secret"));
    assert_eq!(hdr(&s, "accept-language"), Some("en-US,en"));
}

/// A Z.ai key validates on the global endpoint; the China endpoint is never touched.
#[test]
fn glm_validate_key_global() {
    let (global, gseen) = serve(vec![(200, "application/json", r#"{"data":[{"id":"glm-5.3-flash"}]}"#.into())]);
    let (china, cseen) = serve(vec![]);
    let c = CloudClient::with_endpoints(CloudEndpoints { deepseek: dead_base(), glm_global: global, glm_china: china });
    let (region, models) = c.validate_key(CloudProvider::Glm, "k", &CancelToken::new()).unwrap();
    assert_eq!((region, models), (CloudRegion::Global, vec!["glm-5.3-flash".to_string()]));
    assert_eq!(gseen.lock().unwrap().len(), 1);
    assert!(cseen.lock().unwrap().is_empty());
}

/// A BigModel (China) key: Z.ai answers 401 code 1000 → retried on open.bigmodel.cn → China.
#[test]
fn glm_validate_key_falls_back_to_china_region() {
    let (global, _) = serve(vec![(401, "application/json", r#"{"error":{"code":"1000","message":"Authentication Failed"}}"#.into())]);
    let (china, cseen) = serve(vec![
        (200, "application/json", r#"{"data":[{"id":"glm-5.4"},{"id":"glm-5.3-flash"}]}"#.into()),
        (200, "application/json", r##"{"choices":[{"message":{"content":"# Итог"},"finish_reason":"stop"}]}"##.into()),
    ]);
    let c = CloudClient::with_endpoints(CloudEndpoints { deepseek: dead_base(), glm_global: global, glm_china: china });
    let (region, models) = c.validate_key(CloudProvider::Glm, "cn-key", &CancelToken::new()).unwrap();
    assert_eq!(region, CloudRegion::China);
    assert_eq!(models, vec!["glm-5.3-flash", "glm-5.4"]);
    // The stored region routes later calls to the China endpoint.
    let cred = CloudCredential { region, ..glm("cn-key") };
    assert_eq!(c.chat(&cred, "glm-5.4", "s", "u", 100, None, &CancelToken::new()).unwrap(), "# Итог");
    assert_eq!(cseen.lock().unwrap().len(), 2);
}

/// Rejected by both regions → the (global) auth error: the UI says "invalid key".
#[test]
fn glm_validate_key_invalid_everywhere() {
    let body = r#"{"error":{"code":"1000","message":"Authentication Failed"}}"#;
    let (global, _) = serve(vec![(401, "application/json", body.into())]);
    let (china, _) = serve(vec![(401, "application/json", body.into())]);
    let c = CloudClient::with_endpoints(CloudEndpoints { deepseek: dead_base(), glm_global: global, glm_china: china });
    let e = c.validate_key(CloudProvider::Glm, "bad", &CancelToken::new()).unwrap_err();
    assert!(e.is_auth());
    assert_eq!(e.to_string(), "HTTP 401: Authentication Failed (code 1000)");
}

/// Network failure is NOT an invalid key (no region retry, transport error).
#[test]
fn glm_validate_key_network_error() {
    let c = CloudClient::with_base(dead_base());
    let e = c.validate_key(CloudProvider::Glm, "k", &CancelToken::new()).unwrap_err();
    assert!(matches!(e, ClientError::Transport(_)), "{e:?}");
    assert!(!e.is_auth());
}

/// Summary request: same pipeline as DeepSeek, GLM thinking kept low, answer parsed.
#[test]
fn glm_summarize_cloud_payload_and_result() {
    let (base, seen) = serve(vec![(
        200,
        "application/json",
        r##"{"id":"x","request_id":"r","created":1,"model":"glm-5.3-flash","choices":[{"index":0,"finish_reason":"stop",
            "message":{"role":"assistant","reasoning_content":"думаю…","content":"# Бюджет квартала\n\n> [!tip] Итог.\n\n## Детали\n\nТекст."}}],
            "usage":{"prompt_tokens":10,"completion_tokens":20,"total_tokens":30}}"##
            .into(),
    )]);
    let svc = SummaryService::with_client(CloudClient::with_base(base));
    let md = svc.summarize_cloud(&glm("k"), "glm-5.3-flash", "Я: бюджет 10 процентов", "ru", None, &CancelToken::new()).unwrap();
    assert!(md.starts_with("# Бюджет квартала"));
    assert!(!md.contains("думаю"));
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!((s.method.as_str(), s.path.as_str()), ("POST", "/chat/completions"));
    assert_eq!(hdr(&s, "accept-language"), Some("en-US,en"));
    let v = json(&s);
    assert_eq!(v["model"], "glm-5.3-flash");
    assert_eq!(v["max_tokens"], 16384);
    assert_eq!(v["reasoning_effort"], "low");
    assert_eq!(v["stream"], false);
    assert!(v.get("thinking").is_none());
}

/// Older GLM models can switch thinking off entirely.
#[test]
fn glm_older_model_disables_thinking() {
    let (base, seen) = serve(vec![(200, "application/json", r#"{"choices":[{"message":{"content":"ok"},"finish_reason":"stop"}]}"#.into())]);
    CloudClient::with_base(base).chat(&glm("k"), "glm-4.7", "s", "u", 100, None, &CancelToken::new()).unwrap();
    let v = json(&seen.lock().unwrap()[0]);
    assert_eq!(v["thinking"], serde_json::json!({"type":"disabled"}));
    assert!(v.get("reasoning_effort").is_none());
}

/// GLM SSE (docs.z.ai streaming example shape): reasoning deltas skipped, usage chunk, [DONE].
#[test]
fn glm_stream_accumulates_content_only() {
    let sse = "data: {\"id\":\"1\",\"created\":1677652288,\"model\":\"glm-5.3-flash\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"hm\"},\"finish_reason\":null}]}\n\n\
data: {\"id\":\"1\",\"created\":1677652288,\"model\":\"glm-5.3-flash\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Spring\"},\"finish_reason\":null}]}\n\n\
data: {\"id\":\"1\",\"created\":1677652288,\"model\":\"glm-5.3-flash\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\" comes\"},\"finish_reason\":null}]}\n\n\
data: {\"id\":\"1\",\"created\":1677652288,\"model\":\"glm-5.3-flash\",\"choices\":[{\"index\":0,\"finish_reason\":\"stop\",\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":262,\"total_tokens\":270,\"prompt_tokens_details\":{\"cached_tokens\":0}}}\n\n\
data: [DONE]\n\n";
    let (base, _) = serve(vec![(200, "text/event-stream", sse.into())]);
    let mut got = vec![];
    let out = CloudClient::with_base(base)
        .chat_stream(&glm("k"), "glm-5.3-flash", "s", "u", 144, &CancelToken::new(), &mut |t| got.push(t.to_string()))
        .unwrap();
    assert_eq!(out, "Spring comes");
    assert_eq!(got, vec!["Spring".to_string(), "Spring comes".to_string()]);
}

/// GLM reports mid-stream failures via `finish_reason` (no HTTP error) → error, not partial text.
#[test]
fn glm_stream_abnormal_finish_is_error() {
    let sse = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Частичный\"},\"finish_reason\":null}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\"},\"finish_reason\":\"network_error\"}]}\n\n\
data: [DONE]\n\n";
    let (base, _) = serve(vec![(200, "text/event-stream", sse.into())]);
    let e = CloudClient::with_base(base).chat_stream(&glm("k"), "glm-5.3-flash", "s", "u", 144, &CancelToken::new(), &mut |_| {});
    assert_eq!(e, Err(ClientError::IncompleteResponse("network_error".into())));
}

/// Streaming HTTP error (balance) keeps status + GLM business code for the toast.
#[test]
fn glm_stream_http_error() {
    let body = r#"{"error":{"code":"1113","message":"Insufficient balance or no resource package. Please recharge."}}"#;
    let (base, _) = serve(vec![(429, "application/json", body.into())]);
    let e = CloudClient::with_base(base)
        .chat_stream(&glm("k"), "glm-5.3-flash", "s", "u", 144, &CancelToken::new(), &mut |_| {})
        .unwrap_err();
    assert!(matches!(e, ClientError::Http(429, _)));
    assert!(e.to_string().contains("code 1113"), "{e}");
}

/// Rate limit (code 1302) on the summary → error (the app falls back to the local model);
/// HTTP 400 "Prompt too long" (code 1261) likewise, without the 65 536 retry.
#[test]
fn glm_summary_errors_do_not_retry() {
    let (base, seen) = serve(vec![(
        400,
        "application/json",
        r#"{"error":{"code":"1261","message":"Prompt too long"}}"#.into(),
    )]);
    let svc = SummaryService::with_client(CloudClient::with_base(base));
    let e = svc.summarize_cloud(&glm("k"), "glm-4.5-air", "Я: текст", "ru", None, &CancelToken::new()).unwrap_err();
    assert_eq!(e.to_string(), "HTTP 400: Prompt too long (code 1261)");
    assert_eq!(seen.lock().unwrap().len(), 1);
    let (base, _) = serve(vec![(429, "application/json", r#"{"error":{"code":"1302","message":"Rate limit reached for requests"}}"#.into())]);
    let e = CloudClient::with_base(base).chat(&glm("k"), "glm-5.4", "s", "u", 10, None, &CancelToken::new()).unwrap_err();
    assert!(!e.is_auth());
    assert!(matches!(e, ClientError::Http(429, _)));
}

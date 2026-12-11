//! DeepSeek client against a LOCAL mock HTTP server (never the real API/key).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use ember_platform::http::CancelToken;
use ember_summary::{ClientError, DeepSeekClient, SummaryService};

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

#[test]
fn list_models_sends_bearer_and_parses() {
    let (base, seen) = serve(vec![(200, "application/json", r#"{"data":[{"id":"m-flash"},{"id":"m-pro"}]}"#.into())]);
    let c = DeepSeekClient::with_base(base);
    assert_eq!(c.list_models("sk-test", &CancelToken::new()).unwrap(), vec!["m-flash", "m-pro"]);
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!((s.method.as_str(), s.path.as_str()), ("GET", "/models"));
    assert_eq!(hdr(&s, "authorization"), Some("Bearer sk-test"));
}

#[test]
fn http_error_carries_status_and_body() {
    let (base, _) = serve(vec![(401, "application/json", r#"{"error":"bad key"}"#.into())]);
    let e = DeepSeekClient::with_base(base).list_models("k", &CancelToken::new()).unwrap_err();
    assert_eq!(e, ClientError::Http(401, r#"{"error":"bad key"}"#.into()));
    assert_eq!(e.to_string(), r#"DeepSeek HTTP 401: {"error":"bad key"}"#);
}

#[test]
fn chat_payload_matches_swift() {
    let (base, seen) = serve(vec![(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":" ok "},"finish_reason":"stop"}]}"#.into(),
    )]);
    let out = DeepSeekClient::with_base(base).chat("k", "m", "sys", "usr", 8000, None, &CancelToken::new()).unwrap();
    assert_eq!(out, "ok");
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!((s.method.as_str(), s.path.as_str()), ("POST", "/chat/completions"));
    assert_eq!(hdr(&s, "content-type"), Some("application/json"));
    let v: serde_json::Value = serde_json::from_str(&s.body).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"model":"m","messages":[{"role":"system","content":"sys"},{"role":"user","content":"usr"}],
                            "max_tokens":8000,"temperature":0.6,"stream":false})
    );
}

#[test]
fn stream_accumulates_and_disables_thinking() {
    let sse = "event: message\n: keep-alive\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Тема\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"\\n- пункт \"}}]}\n\ndata: [DONE]\n\n";
    let (base, seen) = serve(vec![(200, "text/event-stream", sse.into())]);
    let mut got = vec![];
    let out = DeepSeekClient::with_base(base)
        .chat_stream("k", "m", "s", "u", 144, &CancelToken::new(), &mut |t| got.push(t.to_string()))
        .unwrap();
    assert_eq!(out, "Тема\n- пункт");
    assert_eq!(got, vec!["Тема".to_string(), "Тема\n- пункт ".to_string()]);
    let v: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()[0].body).unwrap();
    assert_eq!(v["stream"], true);
    assert_eq!(v["thinking"], serde_json::json!({"type":"disabled"}));
    assert_eq!(v["max_tokens"], 144);
}

#[test]
fn stream_empty_is_error() {
    let (base, _) = serve(vec![(200, "text/event-stream", ": keep-alive\n\ndata: [DONE]\n\n".into())]);
    let e = DeepSeekClient::with_base(base).chat_stream("k", "m", "s", "u", 144, &CancelToken::new(), &mut |_| {});
    assert_eq!(e, Err(ClientError::EmptyResponse));
}

#[test]
fn resolve_model_prefers_fast_for_live() {
    let body = r#"{"data":[{"id":"deepseek-v4-pro"},{"id":"deepseek-v4-flash"}]}"#;
    let (base, _) = serve(vec![(200, "application/json", body.into()), (200, "application/json", body.into())]);
    let c = DeepSeekClient::with_base(base);
    assert_eq!(c.resolve_model("k", Some("deepseek-chat"), true, &CancelToken::new()).unwrap().as_deref(), Some("deepseek-v4-flash"));
    assert_eq!(c.resolve_model("k", Some("deepseek-v4-pro"), false, &CancelToken::new()).unwrap().as_deref(), Some("deepseek-v4-pro"));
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
    let svc = SummaryService::with_client(DeepSeekClient::with_base(base));
    let md = svc.summarize_cloud("k", "m", "Я: бюджет 10 процентов", "ru", None, &CancelToken::new()).unwrap();
    assert!(md.starts_with("# Бюджет квартала"));
    assert!(!md.contains("think"));
    let seen = seen.lock().unwrap();
    let budgets: Vec<i64> = seen
        .iter()
        .map(|s| serde_json::from_str::<serde_json::Value>(&s.body).unwrap()["max_tokens"].as_i64().unwrap())
        .collect();
    assert_eq!(budgets, vec![16384, 65536]);
    let user = serde_json::from_str::<serde_json::Value>(&seen[0].body).unwrap()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(user.starts_with("Транскрипт встречи:\n\nЯ: бюджет 10 процентов"));
    assert!(!user.contains("/no_think"));
    assert_eq!(svc.status(), ember_summary::SummaryStatus::Idle);
}

#[test]
fn cancelled_cloud_summary_stops_without_retry() {
    let (base, seen) = serve(vec![(200, "application/json", r#"{"choices":[{"message":{"content":"x"},"finish_reason":"length"}]}"#.into())]);
    let svc = SummaryService::with_client(DeepSeekClient::with_base(base));
    let cancel = CancelToken::new();
    cancel.cancel();
    let r = svc.summarize_cloud("k", "m", "Я: текст", "ru", None, &cancel);
    assert_eq!(r, Err(ClientError::Cancelled));
    assert!(seen.lock().unwrap().len() <= 1);
}

#[test]
fn decode_failure_uses_swift_text() {
    let (base, _) = serve(vec![(200, "application/json", "not json".into())]);
    let e = DeepSeekClient::with_base(base).list_models("k", &CancelToken::new()).unwrap_err();
    assert_eq!(e.to_string(), "The data couldn’t be read because it isn’t in the correct format.");
}

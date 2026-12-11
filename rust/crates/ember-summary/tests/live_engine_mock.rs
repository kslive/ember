//! LiveContextEngine over the cloud route against a LOCAL mock provider (path-routed):
//! DeepSeek and GLM (never the real APIs/keys).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ember_core::AppLanguage;
use ember_summary::{CloudClient, CloudCredential, CloudProvider, LiveContextEngine, LiveEvent, LiveSettings, Phase};

const DEEPSEEK_MODELS: &str = r#"{"data":[{"id":"deepseek-v4-pro"},{"id":"deepseek-v4-flash"}]}"#;
const GLM_MODELS: &str = r#"{"object":"list","data":[{"id":"glm-4.5"},{"id":"glm-5.4"},{"id":"glm-5.3-flash"},{"id":"glm-4.6v"}]}"#;

/// Every request: (path, body).
type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn serve(models: &'static str, sse: &'static str, chat_status: u16) -> (String, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let seen: Seen = Arc::new(Mutex::new(vec![]));
    let s2 = seen.clone();
    thread::spawn(move || {
        for sock in l.incoming() {
            let mut sock = sock.unwrap();
            let s3 = s2.clone();
            thread::spawn(move || {
                let mut r = BufReader::new(sock.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap().to_string();
                let mut len = 0;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    let h = h.trim_end().to_string();
                    if h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                s3.lock().unwrap().push((path.clone(), String::from_utf8(b).unwrap()));
                let (status, ctype, body) = if path == "/models" {
                    (200, "application/json", models.to_string())
                } else {
                    (chat_status, "text/event-stream", sse.to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes());
            });
        }
    });
    (base, seen)
}

fn settings(provider: CloudProvider) -> LiveSettings {
    LiveSettings {
        route: Arc::new(|| "cloud".into()),
        cloud: Arc::new(move || Some(CloudCredential::new(provider, "sk-mock"))),
        cloud_model: Arc::new(|_| None),
        local_model_id: Arc::new(|| "qwen3:1.7b-dwq".into()),
        language: Arc::new(|| AppLanguage::Ru),
    }
}

const SPEECH: &str = "Я: давайте обсудим бюджет на третий квартал, маркетинг просит два миллиона рублей. \
Собеседник: предлагаю урезать до полутора миллионов, а остаток перенести на найм двух инженеров. \
Я: согласен, тогда решено, найм в приоритете.";

fn engine_with_events(base: String, provider: CloudProvider) -> (LiveContextEngine, mpsc::Receiver<LiveEvent>) {
    let engine = LiveContextEngine::with(CloudClient::with_base(base), settings(provider));
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    engine.set_on_event(Some(Arc::new(move |e| {
        let _ = tx.lock().unwrap().send(e);
    })));
    (engine, rx)
}

fn wait_two_point_entry(rx: &mpsc::Receiver<LiveEvent>) -> Vec<ember_summary::LiveContextEntry> {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if let Ok(LiveEvent::Entries(e)) = rx.recv_timeout(Duration::from_millis(200))
            && e.first().is_some_and(|x| x.context.points.len() == 2)
        {
            return e;
        }
    }
    panic!("no feed entry");
}

#[test]
fn cloud_pass_streams_into_feed() {
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Бюджет третьего квартала\\n\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\"- Маркетинг урезают до 1,5 млн\\n- Остаток идёт на найм двух инженеров\"}}]}\n\ndata: [DONE]\n\n";
    let (base, seen) = serve(DEEPSEEK_MODELS, sse, 200);
    let (engine, rx) = engine_with_events(base, CloudProvider::DeepSeek);
    engine.start();
    assert_eq!(engine.phase(), Phase::Waiting);
    engine.ingest(&SPEECH[..SPEECH.char_indices().nth(150).unwrap().0]); // < 200 new chars → no pass
    thread::sleep(Duration::from_millis(300));
    assert!(!seen.lock().unwrap().iter().any(|(p, _)| p == "/chat/completions"));
    engine.ingest(SPEECH);
    let entries = wait_two_point_entry(&rx);
    assert_eq!(entries[0].context.topic, "Бюджет третьего квартала");
    assert_eq!(entries[0].context.points[1], "Остаток идёт на найм двух инженеров");
    assert_eq!(engine.phase(), Phase::Active);
    engine.stop();
    assert_eq!(engine.phase(), Phase::Idle);
    assert!(engine.entries().is_empty());
}

/// GLM: reasoning deltas are skipped, the cheap Flash model is picked for live, thinking is
/// kept low with a reasoning allowance on top of the 144-token answer budget.
#[test]
fn glm_cloud_pass_streams_into_feed() {
    let sse = "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"Тема — бюджет\"},\"finish_reason\":null}]}\n\n\
data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Бюджет третьего квартала\\n\"},\"finish_reason\":null}]}\n\n\
data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"- Маркетинг урезают до 1,5 млн\\n- Остаток идёт на найм двух инженеров\"},\"finish_reason\":null}]}\n\n\
data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"finish_reason\":\"stop\",\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":30,\"total_tokens\":38}}\n\n\
data: [DONE]\n\n";
    let (base, seen) = serve(GLM_MODELS, sse, 200);
    let (engine, rx) = engine_with_events(base, CloudProvider::Glm);
    engine.start();
    engine.ingest(SPEECH);
    let entries = wait_two_point_entry(&rx);
    assert_eq!(entries[0].context.topic, "Бюджет третьего квартала");
    assert!(!entries[0].context.topic.contains("Тема — бюджет"), "reasoning must not leak");
    engine.stop();
    let seen = seen.lock().unwrap();
    let chat = seen.iter().find(|(p, _)| p == "/chat/completions").expect("chat request");
    let v: serde_json::Value = serde_json::from_str(&chat.1).unwrap();
    assert_eq!(v["model"], "glm-5.3-flash");
    assert_eq!(v["stream"], true);
    assert_eq!(v["reasoning_effort"], "low");
    assert_eq!(v["max_tokens"], 144 + ember_summary::cloud::GLM_STREAM_REASONING_ALLOWANCE);
}

#[test]
fn cloud_failure_reports_once_and_falls_back() {
    let (base, _) = serve(DEEPSEEK_MODELS, "{\"error\":\"Insufficient Balance\"}", 402);
    let (engine, rx) = engine_with_events(base, CloudProvider::DeepSeek);
    engine.start();
    engine.ingest(SPEECH);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut reason = None;
    while std::time::Instant::now() < deadline && reason.is_none() {
        if let Ok(LiveEvent::CloudError(p, r)) = rx.recv_timeout(Duration::from_millis(200)) {
            reason = Some((p, r));
        }
    }
    assert_eq!(reason, Some((CloudProvider::DeepSeek, "HTTP 402: Insufficient Balance".to_string())));
    engine.stop();
}

/// GLM business errors (HTTP 429 + `error.code`) reach the toast with GLM's message.
#[test]
fn glm_failure_reports_provider_and_message() {
    let body = r#"{"error":{"code":"1113","message":"Insufficient balance or no resource package. Please recharge."}}"#;
    let (base, _) = serve(GLM_MODELS, body, 429);
    let (engine, rx) = engine_with_events(base, CloudProvider::Glm);
    engine.start();
    engine.ingest(SPEECH);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut reason = None;
    while std::time::Instant::now() < deadline && reason.is_none() {
        if let Ok(LiveEvent::CloudError(p, r)) = rx.recv_timeout(Duration::from_millis(200)) {
            reason = Some((p, r));
        }
    }
    let (p, r) = reason.expect("cloud error event");
    assert_eq!(p, CloudProvider::Glm);
    assert!(r.starts_with("HTTP 429: Insufficient balance"), "{r}");
    assert!(r.contains("code 1113"), "{r}");
    engine.stop();
}

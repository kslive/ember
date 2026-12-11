//! LiveContextEngine over the cloud route against a LOCAL mock DeepSeek (path-routed).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ember_core::AppLanguage;
use ember_summary::{DeepSeekClient, LiveContextEngine, LiveEvent, LiveSettings, Phase};

fn serve(sse: &'static str, chat_status: u16) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let paths = Arc::new(Mutex::new(vec![]));
    let p2 = paths.clone();
    thread::spawn(move || {
        for sock in l.incoming() {
            let mut sock = sock.unwrap();
            let p3 = p2.clone();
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
                p3.lock().unwrap().push(path.clone());
                let (status, ctype, body) = if path == "/models" {
                    (200, "application/json", r#"{"data":[{"id":"deepseek-v4-pro"},{"id":"deepseek-v4-flash"}]}"#.to_string())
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
    (base, paths)
}

fn settings() -> LiveSettings {
    LiveSettings {
        route: Arc::new(|| "cloud".into()),
        deepseek_key: Arc::new(|| Some("sk-mock".into())),
        deepseek_model: Arc::new(|| None),
        local_model_id: Arc::new(|| "qwen3:1.7b-dwq".into()),
        language: Arc::new(|| AppLanguage::Ru),
    }
}

const SPEECH: &str = "Я: давайте обсудим бюджет на третий квартал, маркетинг просит два миллиона рублей. \
Собеседник: предлагаю урезать до полутора миллионов, а остаток перенести на найм двух инженеров. \
Я: согласен, тогда решено, найм в приоритете.";

#[test]
fn cloud_pass_streams_into_feed() {
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Бюджет третьего квартала\\n\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\"- Маркетинг урезают до 1,5 млн\\n- Остаток идёт на найм двух инженеров\"}}]}\n\ndata: [DONE]\n\n";
    let (base, paths) = serve(sse, 200);
    let engine = LiveContextEngine::with(DeepSeekClient::with_base(base), settings());
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    engine.set_on_event(Some(Arc::new(move |e| {
        let _ = tx.lock().unwrap().send(e);
    })));
    engine.start();
    assert_eq!(engine.phase(), Phase::Waiting);
    engine.ingest(&SPEECH[..SPEECH.char_indices().nth(150).unwrap().0]); // < 200 new chars → no pass
    thread::sleep(Duration::from_millis(300));
    assert!(!paths.lock().unwrap().iter().any(|p| p == "/chat/completions"));
    engine.ingest(SPEECH);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut got = None;
    while std::time::Instant::now() < deadline {
        if let Ok(LiveEvent::Entries(e)) = rx.recv_timeout(Duration::from_millis(200))
            && e.first().is_some_and(|x| x.context.points.len() == 2)
        {
            got = Some(e);
            break;
        }
    }
    let entries = got.expect("feed entry");
    assert_eq!(entries[0].context.topic, "Бюджет третьего квартала");
    assert_eq!(entries[0].context.points[1], "Остаток идёт на найм двух инженеров");
    assert_eq!(engine.phase(), Phase::Active);
    engine.stop();
    assert_eq!(engine.phase(), Phase::Idle);
    assert!(engine.entries().is_empty());
}

#[test]
fn cloud_failure_reports_once_and_falls_back() {
    let (base, _) = serve("{\"error\":\"Insufficient Balance\"}", 402);
    let engine = LiveContextEngine::with(DeepSeekClient::with_base(base), settings());
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    engine.set_on_event(Some(Arc::new(move |e| {
        let _ = tx.lock().unwrap().send(e);
    })));
    engine.start();
    engine.ingest(SPEECH);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut reason = None;
    while std::time::Instant::now() < deadline && reason.is_none() {
        if let Ok(LiveEvent::CloudError(r)) = rx.recv_timeout(Duration::from_millis(200)) {
            reason = Some(r);
        }
    }
    assert_eq!(reason.as_deref(), Some("DeepSeek HTTP 402: {\"error\":\"Insufficient Balance\"}"));
    engine.stop();
}

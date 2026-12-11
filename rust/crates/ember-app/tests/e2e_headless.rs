//! Headless end-to-end run of the real pipeline: AppModel → start → stop on synthetic capture
//! (two WAV fixtures fed as mic/system at 4× real time) → live + final GigaAM transcription
//! (lab model copy) → summary (local mock DeepSeek server by default, or the lab Qwen3 4B with
//! `EMBER_E2E_SUMMARY=local`) → meeting in a temp DB → markdown exported to a temp folder.
//!
//! Everything lives in an isolated home (`CFFIXED_USER_HOME`) and defaults suite; no windows,
//! no microphone, no system services. Missing lab fixtures → prints "skipped" and passes.
//! Outputs: `$EMBER_E2E_OUT` (default `/Users/kslff/ember-rs-lab/AppModel/e2e`).

mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ember_app::model::AppModel;
use ember_app::services::Services;
use ember_asr::{ModelLocations, TranscriptionService, load_samples_16k};
use ember_core::settings::keys;
use ember_core::{AppLanguage, SummaryCatalog};
use ember_store::MeetingStore;
use ember_summary::{DeepSeekClient, LiveContextEngine, SummaryService};
use support::*;

const SPEED: f64 = 4.0;
const GIGAAM: &str = "gigaam-v3-rnnt";
const TINYASR: &str = "tinyasr-en-ru-uk";

fn lab() -> PathBuf {
    std::env::var_os("EMBER_ASR_LAB").map(PathBuf::from).unwrap_or_else(|| "/Users/kslff/ember-rs-lab/Transcription".into())
}

fn out_dir() -> PathBuf {
    std::env::var_os("EMBER_E2E_OUT").map(PathBuf::from).unwrap_or_else(|| "/Users/kslff/ember-rs-lab/AppModel/e2e".into())
}

const MOCK_SUMMARY: &str = "# Обсуждение планов команды\n\n## Кратко\nКоманда обсудила планы и договорилась о следующих шагах.\n\n## Решения\n- Продолжить работу по плану.\n\n## Задачи\n- [ ] Подготовить отчёт";

/// Minimal DeepSeek-compatible server: `GET /models`, `POST /chat/completions` (non-streaming).
/// Records every request (path + JSON body) for the report.
fn mock_deepseek(log: Arc<Mutex<Vec<String>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let mut len = 0usize;
            let mut auth = String::new();
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                    break;
                }
                let lower = h.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                if lower.starts_with("authorization:") {
                    auth = h.trim().to_string();
                }
            }
            let mut body = vec![0u8; len];
            let _ = reader.read_exact(&mut body);
            let path = request_line.split_whitespace().nth(1).unwrap_or("").to_string();
            log.lock().unwrap().push(format!("{} {auth}\n{}", request_line.trim(), String::from_utf8_lossy(&body)));
            let json = if path.ends_with("/models") {
                serde_json::json!({"object": "list", "data": [{"id": "deepseek-chat", "object": "model", "owned_by": "deepseek"}]})
            } else {
                serde_json::json!({"id": "x", "object": "chat.completion", "model": "deepseek-chat",
                    "choices": [{"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": MOCK_SUMMARY}}]})
            };
            let payload = json.to_string();
            let mut s = stream;
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
        }
    });
    format!("http://{addr}")
}

fn main() {
    let home = isolate("e2e");
    let lab = lab();
    let mic_wav = lab.join("audio/ru16.wav");
    let sys_wav = lab.join("audio/long_ru.wav");
    // `EMBER_E2E_ASR=tinyasr` runs the TinyASR engine (streaming live + file-mode final pass).
    let tiny = std::env::var("EMBER_E2E_ASR").as_deref() == Ok("tinyasr");
    let asr_model = if tiny { TINYASR } else { GIGAAM };
    let model_present = if tiny {
        ember_asr::tinyasr::installed(&lab.join("appsupport/models/tinyasr").join(TINYASR))
    } else {
        lab.join("appsupport/models/gigaam").join(GIGAAM).join("tokens.txt").exists()
    };
    if !model_present || !mic_wav.exists() || !sys_wav.exists() {
        println!("test e2e_headless ... skipped (no lab {asr_model} model / audio fixtures under {})", lab.display());
        return;
    }
    let local = std::env::var("EMBER_E2E_SUMMARY").as_deref() == Ok("local");
    let out = out_dir().join(format!("{}{}", if local { "local-4b" } else { "mock-deepseek" }, if tiny { "-tinyasr" } else { "" }));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();

    let p = ember_core::prefs::standard();
    p.set_string(keys::LANGUAGE, "ru");
    p.set_string(keys::WHISPER_MODEL, asr_model);
    p.set_string(keys::EXPORT_FOLDER, &home.join("export").to_string_lossy());

    let journal = Journal::default();
    let mic = load_samples_16k(&mic_wav);
    let sys = load_samples_16k(&sys_wav);
    let capture_secs = mic.len().max(sys.len()) as f64 / 16000.0 / SPEED + 0.6;
    let rec = SyntheticRecorder::new(journal.clone(), ember_platform::paths::rec_dir(), mic, sys, SPEED);
    let platform = FakePlatform::new(journal.clone());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let summary = if local {
        let repo = SummaryCatalog::spec(SummaryCatalog::DEFAULT_ID).unwrap().repo_id;
        let lab_model = PathBuf::from("/Users/kslff/ember-rs-lab/EvalMLStack/models").join(repo.rsplit('/').next().unwrap());
        let dest = ember_platform::paths::mlx_model_dir(repo);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&lab_model, &dest).unwrap();
        SummaryService::new()
    } else {
        let base = mock_deepseek(requests.clone());
        *platform.key.lock().unwrap() = Some("sk-e2e-mock".into());
        SummaryService::with_client(DeepSeekClient::with_base(base))
    };
    let services = Services {
        store: MeetingStore::new(), // <isolated home>/Library/Application Support/Ember RS/ember.sqlite
        recorder: rec.clone(),
        asr: Arc::new(TranscriptionService::with_locations(ModelLocations::rooted(lab.join("appsupport")))),
        summary: Arc::new(summary),
        call_detect: FakeCallDetect::new(journal.clone()),
        live_context: Arc::new(LiveContextEngine::new()),
        platform: platform.clone(),
    };
    let model = AppModel::new(services);
    let t0 = Instant::now();
    let mut timeline = Vec::new();
    let mut mark = |what: String| {
        println!("[{:6.2}s] {what}", t0.elapsed().as_secs_f64());
        timeline.push(format!("{:6.2}s  {what}", t0.elapsed().as_secs_f64()));
    };

    model.start_recording(false);
    assert!(pump_until(Duration::from_secs(10), || model.is_recording_active()), "recording did not start");
    mark(format!("recording started (toast: {:?})", model.toast.get().map(|t| t.text)));
    let mut live_peak = 0;
    let rec_until = Instant::now() + Duration::from_secs_f64(capture_secs);
    while Instant::now() < rec_until {
        pump_for(Duration::from_millis(200));
        let n = model.live_segments.get().len();
        if n != live_peak {
            live_peak = n;
            mark(format!("live transcript: {n} segment(s)"));
        }
    }
    let live_text: Vec<String> = model.live_segments.get().into_iter().map(|s| format!("[{:?}] {}", s.source, s.text)).collect();
    model.stop_recording(AppLanguage::Ru, false);
    let id = model.meetings()[0].id.clone();
    mark(format!("stopped; meeting {id} saved as {:?}", model.meetings()[0].title));
    let mut last_stage = None;
    let done = pump_until(Duration::from_secs(if local { 600 } else { 240 }), || {
        let st = model.processing_stage(&id);
        if st != last_stage {
            last_stage = st;
            println!("[{:6.2}s] stage {st:?}", t0.elapsed().as_secs_f64());
        }
        !model.is_processing(&id)
    });
    assert!(done, "pipeline did not finish");
    pump_for(Duration::from_millis(300));
    mark("pipeline finished".into());

    let meeting = model.meeting(&id).expect("meeting saved");
    let transcript = model.transcript(&id);
    let summary = model.summary(&id);
    let export = model.exported_summary_url(&meeting);
    let exported = export.as_deref().and_then(|p| std::fs::read_to_string(p).ok());
    let db = ember_platform::paths::db_path();

    let mut report = String::new();
    report += &format!("# ember-app headless e2e ({})\n\n", if local { "local Qwen3 4B" } else { "mock DeepSeek" });
    report += &format!("isolated home: {}\nDB: {} ({} bytes)\n", home.display(), db.display(), std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0));
    report += &format!("capture: mic={} system={} at {SPEED}× ({capture_secs:.1}s)\n\n## Timeline\n{}\n\n", mic_wav.display(), sys_wav.display(), timeline.join("\n"));
    report += &format!("## Live transcript at stop ({} rows)\n{}\n\n", live_text.len(), live_text.join("\n"));
    report += &format!("## Meeting\nid={}\ntitle={:?}\nduration={:?}\ntemplate={:?}\n\n", meeting.id, meeting.title, meeting.duration_seconds, meeting.template_id);
    report += &format!("## Final transcript ({} segments)\n", transcript.len());
    for s in &transcript {
        report += &format!("[{:7.2}-{:7.2}] {:?}: {}\n", s.start_seconds, s.end_seconds, s.source, s.text);
    }
    report += &format!("\n## Summary\n{}\n\n", summary.as_ref().map(|s| s.markdown.as_str()).unwrap_or("<none>"));
    report += &format!("## Export\n{}\n```\n{}\n```\n\n", export.as_ref().map(|p| p.display().to_string()).unwrap_or_default(), exported.clone().unwrap_or_default());
    report += &format!("## ASR\nengine={asr_model} status={:?}\n\n", model.transcription_status());
    report += &format!("## Notifications\n{}\n\n## DeepSeek requests\n{}\n", platform.notifications().join("\n"), requests.lock().unwrap().len());
    std::fs::write(out.join("report.md"), &report).unwrap();
    for (i, r) in requests.lock().unwrap().iter().enumerate() {
        std::fs::write(out.join(format!("deepseek-request-{i}.txt")), r).unwrap();
    }
    if let Some(e) = &exported {
        std::fs::write(out.join("exported.md"), e).unwrap();
    }
    let _ = std::fs::copy(&db, out.join("ember.sqlite"));

    assert!(!transcript.is_empty(), "final transcript empty");
    assert!(transcript.iter().any(|s| s.text.chars().any(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap()))), "no Russian text");
    let summary = summary.expect("summary saved");
    assert!(!summary.markdown.is_empty());
    let exported = exported.expect("markdown exported");
    assert!(exported.starts_with("---\ndate: ") && exported.contains(summary.markdown.trim()));
    if !local {
        assert_eq!(meeting.title, "Обсуждение планов команды", "AI rename from the summary title");
        assert!(requests.lock().unwrap().iter().any(|r| r.starts_with("GET /models")));
    }
    assert!(Path::new(&out.join("report.md")).exists());
    println!("\ntest e2e_headless ... ok (report: {})", out.join("report.md").display());
    let _ = std::fs::remove_dir_all(&home);
}
